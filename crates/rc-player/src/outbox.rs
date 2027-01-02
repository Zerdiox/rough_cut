use crate::coordinator::ViewUpdate;
use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

pub trait Update {
    fn takes_the_place_of(&self, waiting: &Self) -> bool;
}

impl Update for ViewUpdate {
    fn takes_the_place_of(&self, waiting: &Self) -> bool {
        matches!(
            (waiting, self),
            (Self::Position { .. }, Self::Position { .. })
        )
    }
}

#[derive(Debug)]
pub struct Outbox<U> {
    waiting: Mutex<Waiting<U>>,
}

#[derive(Debug)]
struct Waiting<U> {
    updates: VecDeque<U>,
    the_window_was_asked_to_take_them: bool,
}

impl<U> Default for Outbox<U> {
    fn default() -> Self {
        Self {
            waiting: Mutex::new(Waiting {
                updates: VecDeque::new(),
                the_window_was_asked_to_take_them: false,
            }),
        }
    }
}

impl<U: Update> Outbox<U> {
    pub fn put<E>(
        &self,
        update: U,
        ask_the_window_to_take_them: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        let mut waiting = self.waiting();
        match waiting.updates.back_mut() {
            Some(newest) if update.takes_the_place_of(newest) => *newest = update,
            _ => waiting.updates.push_back(update),
        }
        if waiting.the_window_was_asked_to_take_them {
            return Ok(());
        }
        waiting.the_window_was_asked_to_take_them = true;
        drop(waiting);
        ask_the_window_to_take_them()
            .inspect_err(|_unasked| self.waiting().the_window_was_asked_to_take_them = false)
    }

    pub fn take_all(&self) -> Vec<U> {
        let mut waiting = self.waiting();
        waiting.the_window_was_asked_to_take_them = false;
        waiting.updates.drain(..).collect()
    }

    fn waiting(&self) -> MutexGuard<'_, Waiting<U>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::Outbox;
    use crate::coordinator::ViewUpdate;
    use std::cell::Cell;
    use std::convert::Infallible;
    use std::time::Duration;

    fn position(milliseconds: u64) -> ViewUpdate {
        ViewUpdate::Position {
            time: Duration::from_millis(milliseconds),
            a_newer_one_is_wanted: false,
        }
    }

    fn put_counting_the_asks(outbox: &Outbox<ViewUpdate>, update: ViewUpdate, asks: &Cell<u32>) {
        outbox
            .put(update, || {
                asks.set(asks.get() + 1);
                Ok::<(), Infallible>(())
            })
            .unwrap();
    }

    #[test]
    fn positions_put_before_the_window_took_any_arrive_as_the_newest_one_only() {
        let outbox = Outbox::default();
        let asks = Cell::new(0);

        for milliseconds in [33, 67, 100] {
            put_counting_the_asks(&outbox, position(milliseconds), &asks);
        }

        assert_eq!(outbox.take_all(), [position(100)]);
    }

    #[test]
    fn the_window_is_asked_once_until_it_has_taken_what_waits() {
        let outbox = Outbox::default();
        let asks = Cell::new(0);

        put_counting_the_asks(&outbox, position(33), &asks);
        put_counting_the_asks(&outbox, ViewUpdate::SeekTaken, &asks);
        put_counting_the_asks(&outbox, position(67), &asks);
        assert_eq!(asks.get(), 1);

        outbox.take_all();
        put_counting_the_asks(&outbox, position(100), &asks);
        assert_eq!(asks.get(), 2);
    }

    #[test]
    fn a_position_never_overtakes_another_update_put_before_it() {
        let outbox = Outbox::default();
        let asks = Cell::new(0);

        put_counting_the_asks(&outbox, position(33), &asks);
        put_counting_the_asks(&outbox, position(67), &asks);
        put_counting_the_asks(&outbox, ViewUpdate::SeekTaken, &asks);
        put_counting_the_asks(&outbox, ViewUpdate::Transport { playing: true }, &asks);
        put_counting_the_asks(&outbox, position(100), &asks);
        put_counting_the_asks(&outbox, position(133), &asks);

        assert_eq!(
            outbox.take_all(),
            [
                position(67),
                ViewUpdate::SeekTaken,
                ViewUpdate::Transport { playing: true },
                position(133),
            ]
        );
    }

    #[test]
    fn what_was_taken_is_not_given_twice() {
        let outbox = Outbox::default();
        let asks = Cell::new(0);
        put_counting_the_asks(&outbox, position(33), &asks);

        outbox.take_all();

        assert_eq!(outbox.take_all(), []);
    }

    #[test]
    fn a_window_that_could_not_be_asked_is_asked_again_with_the_next_update() {
        let outbox = Outbox::default();
        let asks = Cell::new(0);

        let unasked = outbox.put(position(33), || Err("the window is gone"));
        put_counting_the_asks(&outbox, position(67), &asks);

        assert_eq!(unasked, Err("the window is gone"));
        assert_eq!(asks.get(), 1);
        assert_eq!(outbox.take_all(), [position(67)]);
    }
}

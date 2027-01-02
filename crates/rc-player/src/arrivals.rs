use crate::coordinator::Arrived;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};

pub const WAITING_AT_MOST: usize = 64;

pub fn queue() -> (SyncSender<Arrived>, Close, Arrivals) {
    let (queue, arrivals) = mpsc::sync_channel(WAITING_AT_MOST);
    let was_told = Arc::new(AtomicBool::new(false));
    let close = Close {
        was_told: Arc::clone(&was_told),
        queue: queue.clone(),
    };
    let arrivals = Arrivals {
        the_close_was_told: was_told,
        queue: arrivals,
    };
    (queue, close, arrivals)
}

#[derive(Clone)]
pub struct Close {
    was_told: Arc<AtomicBool>,
    queue: SyncSender<Arrived>,
}

impl Close {
    pub fn tell(&self) {
        self.was_told.store(true, Ordering::SeqCst);
        match self.queue.try_send(Arrived::TheWindowCloses) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
            Err(TrySendError::Full(_what_waits_there_wakes_the_reader)) => {}
        }
    }
}

pub struct Arrivals {
    the_close_was_told: Arc<AtomicBool>,
    queue: Receiver<Arrived>,
}

impl Arrivals {
    pub fn wait_for_the_next(&self) -> Arrived {
        if self.the_close_was_told() {
            return Arrived::TheWindowCloses;
        }
        match self.queue.recv() {
            Ok(arrived) if !self.the_close_was_told() => arrived,
            Ok(_) | Err(_) => Arrived::TheWindowCloses,
        }
    }

    fn the_close_was_told(&self) -> bool {
        self.the_close_was_told.load(Ordering::SeqCst)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn queue_for_tests(&self) -> &Receiver<Arrived> {
        &self.queue
    }
}

#[cfg(test)]
mod tests {
    use super::{Arrivals, WAITING_AT_MOST, queue};
    use crate::asked::Command;
    use crate::coordinator::Arrived;
    use std::sync::mpsc::{self, SyncSender};
    use std::thread;
    use std::time::Duration;

    const LONGEST_WAIT_FOR_WHAT_SHOULD_NOT_WAIT: Duration = Duration::from_secs(5);

    fn without_waiting<T: Send + 'static>(
        what: &str,
        done: impl FnOnce() -> T + Send + 'static,
    ) -> T {
        let (tell, told) = mpsc::sync_channel(1);
        thread::spawn(move || tell.send(done()));
        told.recv_timeout(LONGEST_WAIT_FOR_WHAT_SHOULD_NOT_WAIT)
            .unwrap_or_else(|unended| panic!("{what} waited: {unended}"))
    }

    fn fill(queue: &SyncSender<Arrived>) {
        for _place in 0..WAITING_AT_MOST {
            queue.try_send(Arrived::Asked(Command::Play)).unwrap();
        }
        assert!(queue.try_send(Arrived::Asked(Command::Play)).is_err());
    }

    fn the_next_two(arrivals: Arrivals) -> [Arrived; 2] {
        without_waiting("reading after the close was told", move || {
            [arrivals.wait_for_the_next(), arrivals.wait_for_the_next()]
        })
    }

    #[test]
    fn what_arrives_before_the_close_is_told_is_read_in_the_order_it_arrived() {
        let (queue, _close, arrivals) = queue();
        queue.send(Arrived::Open).unwrap();
        queue.send(Arrived::Asked(Command::Play)).unwrap();

        assert_eq!(arrivals.wait_for_the_next(), Arrived::Open);
        assert_eq!(arrivals.wait_for_the_next(), Arrived::Asked(Command::Play));
    }

    #[test]
    fn once_the_close_was_told_the_next_arrival_read_is_the_close_whatever_waited_before_it() {
        let (queue, close, arrivals) = queue();
        queue.send(Arrived::Asked(Command::Play)).unwrap();

        close.tell();

        assert_eq!(arrivals.wait_for_the_next(), Arrived::TheWindowCloses);
    }

    #[test]
    fn telling_of_the_close_never_waits_for_room_in_a_full_queue_and_is_still_read_next() {
        let (queue, close, arrivals) = queue();
        fill(&queue);

        without_waiting("telling of the close", move || close.tell());

        assert_eq!(arrivals.wait_for_the_next(), Arrived::TheWindowCloses);
    }

    #[test]
    fn a_close_told_twice_is_read_as_one_told_once() {
        for times_told in [1, 2] {
            let (_the_listener_still_has_its_queue, close, arrivals) = queue();

            for _time in 0..times_told {
                close.tell();
            }

            assert_eq!(
                the_next_two(arrivals),
                [Arrived::TheWindowCloses, Arrived::TheWindowCloses]
            );
        }
    }

    #[test]
    fn whoever_waits_for_an_arrival_is_woken_by_the_close() {
        let (_queue, close, arrivals) = queue();
        let (tell, read) = mpsc::sync_channel(1);
        let reader = thread::spawn(move || tell.send(arrivals.wait_for_the_next()));

        close.tell();

        assert_eq!(
            read.recv_timeout(LONGEST_WAIT_FOR_WHAT_SHOULD_NOT_WAIT),
            Ok(Arrived::TheWindowCloses)
        );
        reader.join().unwrap().unwrap();
    }

    #[test]
    fn when_nobody_is_left_who_could_tell_anything_the_next_arrival_read_is_the_close() {
        let (queue, close, arrivals) = queue();
        drop((queue, close));

        assert_eq!(arrivals.wait_for_the_next(), Arrived::TheWindowCloses);
    }

    #[test]
    fn a_close_told_after_nobody_reads_any_more_is_told_to_nobody() {
        let (_queue, close, arrivals) = queue();
        drop(arrivals);

        close.tell();
    }
}

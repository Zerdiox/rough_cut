use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Default)]
pub struct RedrawRequests {
    one_is_on_its_way: AtomicBool,
    libmpv_called_back_since_the_last_render: AtomicBool,
}

impl RedrawRequests {
    pub fn libmpv_called_back<E>(&self, ask: impl FnOnce() -> Result<(), E>) -> Result<(), E> {
        self.libmpv_called_back_since_the_last_render
            .store(true, Ordering::SeqCst);
        self.ask_unless_one_is_on_its_way(ask)
    }

    pub fn libmpv_called_back_since_the_last_render(&self) -> bool {
        self.libmpv_called_back_since_the_last_render
            .load(Ordering::SeqCst)
    }

    pub fn a_render_begins(&self) {
        self.libmpv_called_back_since_the_last_render
            .store(false, Ordering::SeqCst);
    }

    fn ask_unless_one_is_on_its_way<E>(
        &self,
        ask: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        if self.one_is_on_its_way.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        ask().inspect_err(|_unsent| self.the_one_on_its_way_arrived())
    }

    pub fn the_one_on_its_way_arrived(&self) {
        self.one_is_on_its_way.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::RedrawRequests;
    use std::cell::Cell;
    use std::convert::Infallible;
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::thread;

    const THREADS_WITH_NEWS: usize = 8;
    const NEWS_FROM_EACH_THREAD: usize = 1_000;

    fn counted(asked: &Cell<u32>) -> impl FnOnce() -> Result<(), Infallible> {
        || {
            asked.set(asked.get() + 1);
            Ok(())
        }
    }

    #[test]
    fn the_first_new_frame_asks_for_a_redraw() {
        let requests = RedrawRequests::default();
        let asked = Cell::new(0);

        let done = requests.ask_unless_one_is_on_its_way(counted(&asked));

        assert_eq!(done, Ok(()));
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn new_frames_while_a_request_is_on_its_way_ask_for_no_other() {
        let requests = RedrawRequests::default();
        let asked = Cell::new(0);

        for _new_frame in 0..5 {
            assert_eq!(
                requests.ask_unless_one_is_on_its_way(counted(&asked)),
                Ok(())
            );
        }

        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn once_the_request_arrived_the_next_new_frame_asks_again() {
        let requests = RedrawRequests::default();
        let asked = Cell::new(0);
        assert_eq!(
            requests.ask_unless_one_is_on_its_way(counted(&asked)),
            Ok(())
        );

        requests.the_one_on_its_way_arrived();
        for _new_frame in 0..3 {
            assert_eq!(
                requests.ask_unless_one_is_on_its_way(counted(&asked)),
                Ok(())
            );
        }

        assert_eq!(asked.get(), 2);
    }

    #[test]
    fn a_request_that_could_not_be_sent_is_reported_and_does_not_hold_back_the_next() {
        let requests = RedrawRequests::default();
        let asked = Cell::new(0);

        let unsent = requests.ask_unless_one_is_on_its_way(|| Err("the window is gone"));
        let sent = requests.ask_unless_one_is_on_its_way(counted(&asked));

        assert_eq!(unsent, Err("the window is gone"));
        assert_eq!(sent, Ok(()));
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn new_frames_from_many_threads_at_once_ask_for_one_redraw() {
        let requests = RedrawRequests::default();
        let asked = AtomicU32::new(0);
        let all_at_once = Barrier::new(THREADS_WITH_NEWS);

        thread::scope(|scope| {
            for _thread in 0..THREADS_WITH_NEWS {
                scope.spawn(|| {
                    all_at_once.wait();
                    for _new_frame in 0..NEWS_FROM_EACH_THREAD {
                        let done = requests.ask_unless_one_is_on_its_way(|| {
                            asked.fetch_add(1, Ordering::SeqCst);
                            Ok::<(), Infallible>(())
                        });
                        assert_eq!(done, Ok(()));
                    }
                });
            }
        });

        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn before_libmpv_called_back_nothing_waits_for_a_render() {
        let requests = RedrawRequests::default();

        assert!(!requests.libmpv_called_back_since_the_last_render());
    }

    #[test]
    fn what_libmpv_called_back_for_waits_for_a_render_after_its_redraw_request_arrived() {
        let requests = RedrawRequests::default();
        let asked = Cell::new(0);

        assert_eq!(requests.libmpv_called_back(counted(&asked)), Ok(()));
        requests.the_one_on_its_way_arrived();

        assert!(requests.libmpv_called_back_since_the_last_render());
        assert!(requests.libmpv_called_back_since_the_last_render());
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn a_render_takes_what_libmpv_called_back_for_until_then() {
        let requests = RedrawRequests::default();
        let asked = Cell::new(0);
        assert_eq!(requests.libmpv_called_back(counted(&asked)), Ok(()));
        requests.the_one_on_its_way_arrived();

        requests.a_render_begins();

        assert!(!requests.libmpv_called_back_since_the_last_render());
    }

    #[test]
    fn libmpv_calling_back_while_a_request_is_on_its_way_asks_for_no_other_and_waits_for_a_render()
    {
        let requests = RedrawRequests::default();
        let asked = Cell::new(0);
        assert_eq!(requests.libmpv_called_back(counted(&asked)), Ok(()));
        requests.a_render_begins();

        assert_eq!(requests.libmpv_called_back(counted(&asked)), Ok(()));

        assert_eq!(asked.get(), 1);
        assert!(requests.libmpv_called_back_since_the_last_render());
    }

    #[test]
    fn a_call_of_libmpv_whose_redraw_request_could_not_be_sent_still_waits_for_a_render() {
        let requests = RedrawRequests::default();

        let unsent = requests.libmpv_called_back(|| Err("the window is gone"));

        assert_eq!(unsent, Err("the window is gone"));
        assert!(requests.libmpv_called_back_since_the_last_render());
    }

    #[test]
    fn libmpv_calling_back_from_its_own_thread_is_seen_where_the_picture_is_rendered() {
        let requests = RedrawRequests::default();

        thread::scope(|scope| {
            scope.spawn(|| {
                let done = requests.libmpv_called_back(|| Ok::<(), Infallible>(()));
                assert_eq!(done, Ok(()));
            });
        });

        assert!(requests.libmpv_called_back_since_the_last_render());
    }
}

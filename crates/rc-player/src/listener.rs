use crate::coordinator::Arrived;
use crate::news::{self, News, Trouble};
use rc_platform::mpv::{self, Commands, Event, Events};
use std::convert::Infallible;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const THREAD_NAME: &str = "listener to libmpv";
const LONGEST_WAIT_FOR_THE_LISTENER: Duration = Duration::from_secs(1);

pub trait Waits {
    fn wait_until_an_event_comes_or_the_wait_is_ended(
        &mut self,
    ) -> Option<Result<Event, mpv::Error>>;
}

impl Waits for Events {
    fn wait_until_an_event_comes_or_the_wait_is_ended(
        &mut self,
    ) -> Option<Result<Event, mpv::Error>> {
        self.wait_until_one_comes_or_the_wait_is_ended()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct NobodyListens;

pub fn tell_what_libmpv_says_until_told_to_stop(
    mut libmpv: impl Waits,
    told_to_stop: &AtomicBool,
    mut tell: impl FnMut(Arrived) -> Result<(), NobodyListens>,
) {
    while !told_to_stop.load(Ordering::SeqCst) {
        let told = match news::told_by(libmpv.wait_until_an_event_comes_or_the_wait_is_ended()) {
            Ok(None | Some(News::Other)) => continue,
            Ok(Some(news)) => tell(Arrived::Heard(news)),
            Err(Trouble::ShutDown) => {
                if tell(Arrived::Troubled(Trouble::ShutDown)).is_err() {
                    eprintln!("libmpv shut down after everyone stopped listening to it");
                }
                return;
            }
            Err(trouble) => tell(Arrived::Troubled(trouble)),
        };
        if told == Err(NobodyListens) {
            return;
        }
    }
}

pub struct Unheard {
    events: Events,
    ends_the_wait: Commands,
}

impl Unheard {
    pub fn of(events: Events, ends_the_wait: Commands) -> Self {
        Self {
            events,
            ends_the_wait,
        }
    }

    pub fn tell(self, queue: SyncSender<Arrived>) -> io::Result<Listening> {
        let Self {
            events,
            ends_the_wait,
        } = self;
        Listening::on_a_thread(
            LONGEST_WAIT_FOR_THE_LISTENER,
            move || ends_the_wait.end_the_wait_for_events(),
            move |told_to_stop| {
                tell_what_libmpv_says_until_told_to_stop(events, told_to_stop, |arrived| {
                    queue.send(arrived).map_err(|_| NobodyListens)
                });
            },
        )
    }
}

pub struct Listening {
    told_to_stop: Arc<AtomicBool>,
    ends_the_wait: Box<dyn Fn() + Send>,
    longest_wait: Duration,
    listener: Option<Listener>,
}

struct Listener {
    thread: JoinHandle<()>,
    told_nothing_until_it_ended: Receiver<Infallible>,
}

impl Listener {
    fn wait_for_its_end(self, longest_wait: Duration) {
        match self.told_nothing_until_it_ended.recv_timeout(longest_wait) {
            Err(RecvTimeoutError::Disconnected) => {
                if let Err(_panic) = self.thread.join() {
                    eprintln!("the {THREAD_NAME} panicked");
                }
            }
            Err(RecvTimeoutError::Timeout) => eprintln!(
                "the {THREAD_NAME} did not end within {longest_wait:?}, so it is left behind"
            ),
        }
    }
}

impl Listening {
    fn on_a_thread(
        longest_wait: Duration,
        ends_the_wait: impl Fn() + Send + 'static,
        listens_until_told_to_stop: impl FnOnce(&AtomicBool) + Send + 'static,
    ) -> io::Result<Self> {
        let told_to_stop = Arc::new(AtomicBool::new(false));
        let stops = Arc::clone(&told_to_stop);
        let (let_go_when_it_ends, told_nothing_until_it_ended) = mpsc::channel();
        let thread = thread::Builder::new()
            .name(THREAD_NAME.into())
            .spawn(move || {
                let _let_go_when_it_ends = let_go_when_it_ends;
                listens_until_told_to_stop(&stops);
            })?;
        Ok(Self {
            told_to_stop,
            ends_the_wait: Box::new(ends_the_wait),
            longest_wait,
            listener: Some(Listener {
                thread,
                told_nothing_until_it_ended,
            }),
        })
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.told_to_stop.store(true, Ordering::SeqCst);
        (self.ends_the_wait)();
        if let Some(listener) = self.listener.take() {
            listener.wait_for_its_end(self.longest_wait);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Listening, NobodyListens, Waits, tell_what_libmpv_says_until_told_to_stop};
    use crate::coordinator::Arrived;
    use crate::news::{News, Trouble};
    use rc_platform::mpv::{self, EndOfFile, Event, PlaylistEntry, PropertyData, code};
    use std::collections::VecDeque;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    const AN_ENTRY: PlaylistEntry = PlaylistEntry(3);
    const A_SHORT_WAIT: Duration = Duration::from_millis(20);
    const LONGER_THAN_ANY_TEST_WAITS: Duration = Duration::from_secs(5);

    struct Scripted<'a> {
        events: VecDeque<Option<Result<Event, mpv::Error>>>,
        told_to_stop_once_nothing_is_left: &'a AtomicBool,
        waits: u32,
    }

    impl<'a> Scripted<'a> {
        fn saying(
            events: impl IntoIterator<Item = Option<Result<Event, mpv::Error>>>,
            told_to_stop_once_nothing_is_left: &'a AtomicBool,
        ) -> Self {
            Self {
                events: events.into_iter().collect(),
                told_to_stop_once_nothing_is_left,
                waits: 0,
            }
        }
    }

    impl Waits for &mut Scripted<'_> {
        fn wait_until_an_event_comes_or_the_wait_is_ended(
            &mut self,
        ) -> Option<Result<Event, mpv::Error>> {
            self.waits += 1;
            let said = self.events.pop_front();
            if self.events.is_empty() {
                self.told_to_stop_once_nothing_is_left
                    .store(true, Ordering::SeqCst);
            }
            said.flatten()
        }
    }

    fn position(seconds: f64) -> Event {
        Event::PropertyChange {
            name: "time-pos".to_owned(),
            change: PropertyData::Double(seconds),
        }
    }

    fn told_by(libmpv: &mut Scripted<'_>, told_to_stop: &AtomicBool) -> Vec<Arrived> {
        let mut told = Vec::new();
        tell_what_libmpv_says_until_told_to_stop(libmpv, told_to_stop, |arrived| {
            told.push(arrived);
            Ok(())
        });
        told
    }

    #[test]
    fn what_libmpv_says_is_told_in_the_order_it_was_said() {
        let told_to_stop = AtomicBool::new(false);
        let mut libmpv = Scripted::saying(
            [
                Some(Ok(Event::StartFile(AN_ENTRY))),
                Some(Ok(position(1.0))),
                Some(Ok(Event::PlaybackRestart)),
                Some(Ok(position(2.0))),
            ],
            &told_to_stop,
        );

        let told = told_by(&mut libmpv, &told_to_stop);

        assert_eq!(
            told,
            [
                Arrived::Heard(News::Started(AN_ENTRY)),
                Arrived::Heard(News::Position(Duration::from_secs(1))),
                Arrived::Heard(News::PlaybackRestarted),
                Arrived::Heard(News::Position(Duration::from_secs(2))),
            ]
        );
    }

    #[test]
    fn what_means_nothing_to_the_coordinator_is_not_told() {
        let told_to_stop = AtomicBool::new(false);
        let mut libmpv = Scripted::saying(
            [
                Some(Ok(Event::FileLoaded)),
                Some(Ok(Event::Seek)),
                Some(Ok(position(1.0))),
            ],
            &told_to_stop,
        );

        let told = told_by(&mut libmpv, &told_to_stop);

        assert_eq!(
            told,
            [Arrived::Heard(News::Position(Duration::from_secs(1)))]
        );
    }

    #[test]
    fn a_wait_that_was_ended_without_an_event_tells_nothing_and_stops_once_told_to() {
        let told_to_stop = AtomicBool::new(false);
        let mut libmpv = Scripted::saying([None, None, None], &told_to_stop);

        let told = told_by(&mut libmpv, &told_to_stop);

        assert_eq!(told, []);
        assert_eq!(libmpv.waits, 3);
    }

    #[test]
    fn once_told_to_stop_libmpv_is_not_waited_for_again() {
        let told_to_stop = AtomicBool::new(true);
        let mut libmpv = Scripted::saying([Some(Ok(position(1.0)))], &told_to_stop);

        let told = told_by(&mut libmpv, &told_to_stop);

        assert_eq!(told, []);
        assert_eq!(libmpv.waits, 0);
    }

    #[test]
    fn a_failure_is_told_and_listening_goes_on() {
        let told_to_stop = AtomicBool::new(false);
        let unknown_format = mpv::Error::Code(code::UNKNOWN_FORMAT);
        let mut libmpv = Scripted::saying(
            [
                Some(Ok(Event::EndFile(
                    AN_ENTRY,
                    EndOfFile::Failed(unknown_format.clone()),
                ))),
                Some(Ok(position(1.0))),
            ],
            &told_to_stop,
        );

        let told = told_by(&mut libmpv, &told_to_stop);

        assert_eq!(
            told,
            [
                Arrived::Troubled(Trouble::TheFileFailed(AN_ENTRY, unknown_format)),
                Arrived::Heard(News::Position(Duration::from_secs(1))),
            ]
        );
    }

    #[test]
    fn after_libmpv_shut_down_it_is_not_waited_for_again() {
        let told_to_stop = AtomicBool::new(false);
        let mut libmpv = Scripted::saying(
            [Some(Ok(Event::Shutdown)), Some(Ok(position(1.0)))],
            &told_to_stop,
        );

        let told = told_by(&mut libmpv, &told_to_stop);

        assert_eq!(told, [Arrived::Troubled(Trouble::ShutDown)]);
        assert_eq!(libmpv.waits, 1);
    }

    #[test]
    fn when_nobody_listens_any_more_libmpv_is_not_waited_for_again() {
        let told_to_stop = AtomicBool::new(false);
        let mut libmpv = Scripted::saying(
            [Some(Ok(position(1.0))), Some(Ok(position(2.0)))],
            &told_to_stop,
        );

        tell_what_libmpv_says_until_told_to_stop(&mut libmpv, &told_to_stop, |_arrived| {
            Err(NobodyListens)
        });

        assert_eq!(libmpv.waits, 1);
    }

    #[test]
    fn a_listener_that_never_ends_is_let_go_of_once_it_was_waited_for_long_enough() {
        let (ends_the_listener_after_the_test, never_told_during_it) = mpsc::channel::<()>();
        let listening = Listening::on_a_thread(
            A_SHORT_WAIT,
            || {},
            move |_told_to_stop| assert!(never_told_during_it.recv().is_err()),
        )
        .unwrap();

        let (tell, told) = mpsc::sync_channel(1);
        thread::spawn(move || {
            drop(listening);
            tell.send("let go of")
        });

        assert_eq!(
            told.recv_timeout(LONGER_THAN_ANY_TEST_WAITS),
            Ok("let go of")
        );
        drop(ends_the_listener_after_the_test);
    }

    #[test]
    fn a_listener_is_told_to_stop_before_its_wait_is_ended_and_has_ended_when_it_is_let_go_of() {
        let (end_the_wait, the_wait_is_ended) = mpsc::channel();
        let has_ended = Arc::new(AtomicBool::new(false));
        let ends = Arc::clone(&has_ended);
        let listening = Listening::on_a_thread(
            LONGER_THAN_ANY_TEST_WAITS,
            move || end_the_wait.send(()).unwrap(),
            move |told_to_stop| {
                the_wait_is_ended.recv().unwrap();
                ends.store(told_to_stop.load(Ordering::SeqCst), Ordering::SeqCst);
            },
        )
        .unwrap();

        drop(listening);

        assert!(has_ended.load(Ordering::SeqCst));
    }

    #[test]
    fn a_listener_that_panicked_is_not_waited_for() {
        let listening = Listening::on_a_thread(
            LONGER_THAN_ANY_TEST_WAITS,
            || {},
            |_told_to_stop| panic!("the listener panics as this test asks"),
        )
        .unwrap();
        let started = Instant::now();

        drop(listening);

        assert!(started.elapsed() < LONGER_THAN_ANY_TEST_WAITS);
    }
}

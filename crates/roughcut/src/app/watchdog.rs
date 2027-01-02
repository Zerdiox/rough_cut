use rc_player::arrivals::Close;
use std::convert::Infallible;
use std::io;
use std::sync::mpsc::{self, RecvTimeoutError, SendError, Sender};
use std::thread;
use std::time::Duration;

#[derive(Clone)]
pub struct TellsTheWatchdog {
    the_window_closes: Sender<()>,
}

impl TellsTheWatchdog {
    fn that_the_window_closes(&self) {
        match self.the_window_closes.send(()) {
            Ok(()) | Err(SendError(())) => {}
        }
    }
}

pub fn tells_the_watchdog_and_the_coordinator(
    watchdog: TellsTheWatchdog,
    close: Close,
) -> impl Fn() + Clone {
    move || {
        watchdog.that_the_window_closes();
        close.tell();
    }
}

#[must_use = "the watchdog stops watching when this is dropped"]
pub struct Watched {
    _let_go_when_it_ended: Sender<Infallible>,
}

pub fn end_when_still_running_after_the_close(
    longest_wait: Duration,
    end: impl FnOnce() + Send + 'static,
) -> io::Result<(Watched, TellsTheWatchdog)> {
    let (the_window_closes, told_of_the_close) = mpsc::channel();
    let (let_go_when_it_ended, still_running) = mpsc::channel();
    thread::Builder::new()
        .name("watchdog".into())
        .spawn(move || {
            if told_of_the_close.recv().is_ok()
                && still_running.recv_timeout(longest_wait) == Err(RecvTimeoutError::Timeout)
            {
                end();
            }
        })?;
    Ok((
        Watched {
            _let_go_when_it_ended: let_go_when_it_ended,
        },
        TellsTheWatchdog { the_window_closes },
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        TellsTheWatchdog, Watched, end_when_still_running_after_the_close,
        tells_the_watchdog_and_the_coordinator,
    };
    use rc_player::arrivals;
    use rc_player::coordinator::Arrived;
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
    use std::thread;
    use std::time::{Duration, Instant};

    const A_SHORT_WAIT: Duration = Duration::from_millis(20);
    const LONGER_THAN_ANY_TEST_WAITS: Duration = Duration::from_secs(5);

    #[derive(Debug, PartialEq, Eq)]
    struct Ended;

    fn watched_for(longest_wait: Duration) -> (Watched, TellsTheWatchdog, Receiver<Ended>) {
        let (end, ended) = mpsc::channel();
        let (watched, tells) =
            end_when_still_running_after_the_close(longest_wait, move || end.send(Ended).unwrap())
                .unwrap();
        (watched, tells, ended)
    }

    #[test]
    fn what_still_runs_when_the_wait_after_the_close_is_over_is_ended_once() {
        let (_still_running, tells, ended) = watched_for(A_SHORT_WAIT);
        let told_at = Instant::now();

        tells.that_the_window_closes();

        assert_eq!(ended.recv_timeout(LONGER_THAN_ANY_TEST_WAITS), Ok(Ended));
        assert!(told_at.elapsed() >= A_SHORT_WAIT);
        assert_eq!(
            ended.recv_timeout(LONGER_THAN_ANY_TEST_WAITS),
            Err(RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_close_told_again_and_again_is_counted_from_the_first_time() {
        let (_still_running, tells, ended) = watched_for(A_SHORT_WAIT);
        let first_told_at = Instant::now();

        let ended = loop {
            tells.that_the_window_closes();
            let ended = ended.recv_timeout(A_SHORT_WAIT / 10);
            if ended != Err(RecvTimeoutError::Timeout)
                || first_told_at.elapsed() > LONGER_THAN_ANY_TEST_WAITS
            {
                break ended;
            }
        };

        assert_eq!(ended, Ok(Ended));
    }

    #[test]
    fn telling_both_by_it_or_by_a_clone_starts_the_count_and_is_read_as_the_close() {
        for by_a_clone in [false, true] {
            let (_still_running, watchdog, ended) = watched_for(A_SHORT_WAIT);
            let (_the_listener_still_has_its_queue, close, arrivals) = arrivals::queue();
            let (tell, read) = mpsc::sync_channel(1);
            thread::spawn(move || tell.send(arrivals.wait_for_the_next()));
            let tells_both = tells_the_watchdog_and_the_coordinator(watchdog, close);

            if by_a_clone {
                tells_both.clone()();
            } else {
                tells_both();
            }

            assert_eq!(ended.recv_timeout(LONGER_THAN_ANY_TEST_WAITS), Ok(Ended));
            assert_eq!(
                read.recv_timeout(LONGER_THAN_ANY_TEST_WAITS),
                Ok(Arrived::TheWindowCloses)
            );
        }
    }

    #[test]
    fn what_ended_in_time_after_the_close_is_not_ended_again() {
        let (watched, tells, ended) = watched_for(LONGER_THAN_ANY_TEST_WAITS);

        tells.that_the_window_closes();
        drop(watched);

        assert_eq!(
            ended.recv_timeout(LONGER_THAN_ANY_TEST_WAITS / 2),
            Err(RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn what_was_never_told_of_the_close_is_not_ended() {
        let (_still_running, tells, ended) = watched_for(A_SHORT_WAIT);

        assert_eq!(
            ended.recv_timeout(A_SHORT_WAIT * 5),
            Err(RecvTimeoutError::Timeout)
        );
        drop(tells);
        assert_eq!(
            ended.recv_timeout(LONGER_THAN_ANY_TEST_WAITS),
            Err(RecvTimeoutError::Disconnected)
        );
    }
}

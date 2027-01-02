use std::convert::Infallible;
use std::io::{self, Write};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const LONGEST_WAIT_FOR_THE_LAST_WORDS: Duration = Duration::from_millis(100);
const EXIT_CODE_WHEN_NOT_ENDED_IN_TIME: u32 = 1;

pub fn tell_and_end_roughcut_at_once(last_words: String) -> ! {
    let tell = move || {
        let _it_ends_also_when_nobody_can_be_told = writeln!(io::stderr(), "{last_words}");
    };
    wait_no_longer_than(LONGEST_WAIT_FOR_THE_LAST_WORDS, tell);
    rc_platform::process::end_this_one_at_once(EXIT_CODE_WHEN_NOT_ENDED_IN_TIME)
}

fn wait_no_longer_than(longest_wait: Duration, tell: impl FnOnce() + Send + 'static) {
    let (let_go_when_told, told) = mpsc::channel::<Infallible>();
    let telling = thread::Builder::new()
        .name("last words".into())
        .spawn(move || {
            let _let_go_when_told = let_go_when_told;
            tell();
        });
    if telling.is_ok() {
        let Err(_told_or_waited_for_long_enough) = told.recv_timeout(longest_wait);
    }
}

#[cfg(test)]
mod tests {
    use super::wait_no_longer_than;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    const A_SHORT_WAIT: Duration = Duration::from_millis(20);
    const LONGER_THAN_ANY_TEST_WAITS: Duration = Duration::from_secs(5);

    #[test]
    fn a_telling_that_never_returns_is_not_waited_for_past_its_limit() {
        let (ends_the_telling_after_the_test, never_told_during_it) = mpsc::channel::<()>();
        let (tell, told) = mpsc::sync_channel(1);

        thread::spawn(move || {
            wait_no_longer_than(A_SHORT_WAIT, move || {
                assert!(never_told_during_it.recv().is_err());
            });
            tell.send("went on")
        });

        assert_eq!(told.recv_timeout(LONGER_THAN_ANY_TEST_WAITS), Ok("went on"));
        drop(ends_the_telling_after_the_test);
    }

    #[test]
    fn a_telling_that_returns_in_time_is_waited_for_and_no_longer_than_it_takes() {
        let was_told = Arc::new(AtomicBool::new(false));
        let tells = Arc::clone(&was_told);
        let started = Instant::now();

        wait_no_longer_than(LONGER_THAN_ANY_TEST_WAITS, move || {
            thread::sleep(A_SHORT_WAIT);
            tells.store(true, Ordering::SeqCst);
        });

        assert!(was_told.load(Ordering::SeqCst));
        assert!(started.elapsed() < LONGER_THAN_ANY_TEST_WAITS);
    }
}

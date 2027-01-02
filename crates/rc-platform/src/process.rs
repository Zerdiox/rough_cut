use std::process;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

pub fn end_this_one_at_once(exit_code: u32) -> ! {
    unsafe { TerminateProcess(GetCurrentProcess(), exit_code) };
    process::abort()
}

#[cfg(test)]
mod tests {
    use super::end_this_one_at_once;
    use std::env;
    use std::process::{self, Command, Output, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};

    const HOW_THE_CHILD_ENDS: &str = "ROUGHCUT_TEST_HOW_THE_CHILD_ENDS";
    const AT_ONCE: &str = "at once";
    const AS_USUAL: &str = "as usual";
    const EXIT_CODE: u8 = 23;
    const LONGEST_WAIT_FOR_THE_CHILD: Duration = Duration::from_secs(10);
    const BETWEEN_LOOKS_AT_THE_CHILD: Duration = Duration::from_millis(5);
    const RUN_BY_AN_ORDINARY_EXIT: &str = "an ordinary exit ran this";

    struct TellsWhenAnOrdinaryExitRunsIt;

    impl Drop for TellsWhenAnOrdinaryExitRunsIt {
        fn drop(&mut self) {
            eprintln!("{RUN_BY_AN_ORDINARY_EXIT}");
        }
    }

    thread_local! {
        static LEFT_TO_THE_EXIT: TellsWhenAnOrdinaryExitRunsIt =
            const { TellsWhenAnOrdinaryExitRunsIt };
    }

    fn child_that_ends(how: &str) -> Output {
        let mut child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "process::tests::the_child_ends_the_way_its_parent_asked",
                "--ignored",
                "--nocapture",
            ])
            .env(HOW_THE_CHILD_ENDS, how)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let waited_until = Instant::now() + LONGEST_WAIT_FOR_THE_CHILD;
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= waited_until {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!(
                    "the child asked to end {how} still ran after {LONGEST_WAIT_FOR_THE_CHILD:?}"
                );
            }
            thread::sleep(BETWEEN_LOOKS_AT_THE_CHILD);
        }
        child.wait_with_output().unwrap()
    }

    fn told_by(child: &Output) -> String {
        String::from_utf8_lossy(&child.stderr).into_owned()
    }

    #[test]
    #[ignore = "it runs only as the child that the test beside it starts"]
    fn the_child_ends_the_way_its_parent_asked() {
        let Ok(how) = env::var(HOW_THE_CHILD_ENDS) else {
            return;
        };
        LEFT_TO_THE_EXIT.with(|_left_to_the_exit| {});
        if how == AT_ONCE {
            end_this_one_at_once(EXIT_CODE.into());
        }
        process::exit(EXIT_CODE.into());
    }

    #[test]
    fn a_process_ended_at_once_has_the_exit_code_it_was_given_and_runs_nothing_of_an_ordinary_exit()
    {
        let ended_as_usual = child_that_ends(AS_USUAL);
        let ended_at_once = child_that_ends(AT_ONCE);

        assert_eq!(ended_as_usual.status.code(), Some(EXIT_CODE.into()));
        assert!(told_by(&ended_as_usual).contains(RUN_BY_AN_ORDINARY_EXIT));
        assert_eq!(ended_at_once.status.code(), Some(EXIT_CODE.into()));
        assert!(
            !told_by(&ended_at_once).contains(RUN_BY_AN_ORDINARY_EXIT),
            "{ended_at_once:?}"
        );
    }
}

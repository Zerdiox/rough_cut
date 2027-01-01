use std::io;
use std::thread::{self, JoinHandle};

#[derive(Debug)]
pub struct Worker {
    name: &'static str,
    thread: Option<JoinHandle<io::Result<()>>>,
}

impl Worker {
    pub fn spawn(
        name: &'static str,
        work: impl FnOnce() -> io::Result<()> + Send + 'static,
    ) -> io::Result<Self> {
        let thread = thread::Builder::new().name(name.into()).spawn(work)?;
        Ok(Self {
            name,
            thread: Some(thread),
        })
    }

    pub fn has_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        match self.thread.take().map(JoinHandle::join) {
            None | Some(Ok(Ok(()))) => {}
            Some(Ok(Err(failure))) => eprintln!("{} failed: {failure}", self.name),
            Some(Err(_panic)) => eprintln!("{} panicked", self.name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Worker;
    use std::io;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn a_worker_has_not_finished_while_it_works() {
        let (finish, may_finish) = mpsc::sync_channel::<()>(0);
        let worker = Worker::spawn("waiting worker", move || {
            may_finish.recv().map_err(io::Error::other)
        })
        .unwrap();

        let finished_while_working = worker.has_finished();
        finish.send(()).unwrap();

        assert!(!finished_while_working);
    }

    #[test]
    fn dropping_a_worker_waits_for_its_work() {
        let (leave, left) = mpsc::sync_channel(1);
        let worker = Worker::spawn("slow worker", move || {
            thread::sleep(Duration::from_millis(50));
            leave.send("worked").map_err(io::Error::other)
        })
        .unwrap();

        drop(worker);

        assert_eq!(left.try_recv(), Ok("worked"));
    }
}

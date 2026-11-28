use super::{normalize_gain, Decoder};
use std::{
    collections::VecDeque,
    sync::{mpsc, Arc, Condvar, Mutex},
    thread,
};

pub(super) struct Job {
    pub epoch: u64,
    pub id: u64,
    pub final_result: bool,
    pub samples: Vec<f32>,
}

pub(super) struct Decoded {
    pub epoch: u64,
    pub id: u64,
    pub final_result: bool,
    pub text: String,
}

#[derive(Default)]
struct Mailbox {
    finals: VecDeque<Job>,
    partial: Option<Job>,
    stopped: bool,
}

impl Mailbox {
    fn next(&mut self) -> Option<Job> {
        self.finals.pop_front().or_else(|| self.partial.take())
    }
}

pub(super) struct Worker {
    mailbox: Arc<(Mutex<Mailbox>, Condvar)>,
    pub results: mpsc::Receiver<Decoded>,
}

impl Worker {
    pub fn new(paths: super::models::Paths, language: String) -> Result<Self, String> {
        let mailbox = Arc::new((Mutex::new(Mailbox::default()), Condvar::new()));
        let shared = mailbox.clone();
        let (send, results) = mpsc::channel();
        let (ready, loaded) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let decoder = match Decoder::new(&paths, &language) {
                Ok(decoder) => {
                    let _ = ready.send(Ok(()));
                    decoder
                }
                Err(error) => {
                    let _ = ready.send(Err(error.to_string()));
                    return;
                }
            };
            loop {
                let mut job = {
                    let (lock, wake) = &*shared;
                    let mut queue = lock.lock().unwrap_or_else(|error| error.into_inner());
                    loop {
                        if queue.stopped {
                            return;
                        }
                        if let Some(job) = queue.next() {
                            break job;
                        }
                        queue = wake.wait(queue).unwrap_or_else(|error| error.into_inner());
                    }
                };
                normalize_gain(&mut job.samples);
                let text = decoder.transcribe(&job.samples);
                if send
                    .send(Decoded {
                        epoch: job.epoch,
                        id: job.id,
                        final_result: job.final_result,
                        text,
                    })
                    .is_err()
                {
                    return;
                }
            }
        });
        loaded.recv().map_err(|_| "识别线程未能启动".to_owned())??;
        Ok(Self { mailbox, results })
    }

    pub fn submit(&self, job: Job) -> Result<(), String> {
        let (lock, wake) = &*self.mailbox;
        let mut queue = lock.lock().unwrap_or_else(|error| error.into_inner());
        if job.final_result {
            if queue.finals.len() >= 8 {
                return Err("识别处理过慢，语音队列已满，请停止后重试".into());
            }
            if queue
                .partial
                .as_ref()
                .is_some_and(|partial| partial.id == job.id && partial.epoch == job.epoch)
            {
                queue.partial = None;
            }
            queue.finals.push_back(job);
        } else {
            queue.partial = Some(job);
        }
        wake.notify_one();
        Ok(())
    }

    pub fn clear(&self) {
        let mut queue = self
            .mailbox
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        queue.finals.clear();
        queue.partial = None;
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let (lock, wake) = &*self.mailbox;
        let mut queue = lock.lock().unwrap_or_else(|error| error.into_inner());
        queue.stopped = true;
        queue.finals.clear();
        queue.partial = None;
        wake.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_partial_replaces_old_work_and_final_results_take_priority() {
        let worker = Worker {
            mailbox: Arc::new((Mutex::new(Mailbox::default()), Condvar::new())),
            results: mpsc::channel().1,
        };
        let job = |id, final_result| Job {
            epoch: 0,
            id,
            final_result,
            samples: Vec::new(),
        };
        worker.submit(job(1, false)).unwrap();
        worker.submit(job(2, false)).unwrap();
        worker.submit(job(1, true)).unwrap();
        {
            let mut queue = worker.mailbox.0.lock().unwrap();
            let first = queue.next().unwrap();
            assert!(first.final_result);
            assert_eq!(first.id, 1);
            let second = queue.next().unwrap();
            assert!(!second.final_result);
            assert_eq!(second.id, 2);
            assert!(queue.next().is_none());
        }
        worker.submit(job(3, false)).unwrap();
        worker.submit(job(3, true)).unwrap();
        assert!(worker.mailbox.0.lock().unwrap().partial.is_none());
        worker.clear();
        assert!(worker.mailbox.0.lock().unwrap().next().is_none());
    }
}

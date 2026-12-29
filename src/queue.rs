//! Commands waiting for the one worker that sends them, in order. A finger's position is only worth
//! sending if nothing newer is waiting, so a `Move` replaces a `Move` just before it: however slow
//! the app is, at most one is on its way and one behind it.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Logged, whatever the answer.
    Command,
    /// Input: logged only if it fails.
    Input,
    /// A finger going down: the same, and nothing to refresh yet, for the gesture goes on.
    Down,
    /// A finger moving. Its answer is not reported.
    Move,
}

pub struct Job { pub port: u16, pub cmd: String, pub kind: Kind }

#[derive(Default)]
struct Shared { jobs: Mutex<(VecDeque<Job>, bool)>, more: Condvar }

/// The sending end. Dropping it ends the worker once the queue is empty.
#[derive(Default)]
pub struct Queue(Arc<Shared>);

pub struct Jobs(Arc<Shared>);

impl Queue {
    pub fn jobs(&self) -> Jobs { Jobs(self.0.clone()) }
    pub fn push(&self, job: Job) {
        let mut q = self.0.jobs.lock().unwrap();
        match q.0.back_mut() {
            Some(last) if job.kind == Kind::Move && last.kind == Kind::Move && last.port == job.port => *last = job,
            _ => q.0.push_back(job),
        }
        drop(q);
        self.0.more.notify_one();
    }
    /// Forgets the input still waiting: an app that was stuck must not get all of it at once later. True when a finger
    /// was to be lifted by it: that one is down still.
    pub fn drop_input(&self) -> bool {
        let mut lifted = false;
        self.0.jobs.lock().unwrap().0.retain(|j| { lifted |= j.cmd.starts_with("touch up ") || j.cmd.starts_with("touch cancel "); j.kind == Kind::Command });
        lifted
    }
}

impl Drop for Queue {
    fn drop(&mut self) { self.0.jobs.lock().unwrap().1 = true; self.0.more.notify_one(); }
}

impl Iterator for Jobs {
    type Item = Job;
    fn next(&mut self) -> Option<Job> {
        let mut q = self.0.more.wait_while(self.0.jobs.lock().unwrap(), |q| q.0.is_empty() && !q.1).unwrap();
        q.0.pop_front()
    }
}

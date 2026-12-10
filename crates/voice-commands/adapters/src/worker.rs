//! Runs jobs one after another on its own thread, so the voice input never waits for the network.

use std::io::Write as _;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::thread;

use voice_commands::{Commander, Job};

/// A thread that runs the jobs of a [`Commander`] in order.
#[derive(Debug)]
pub struct Worker {
    jobs: Sender<Job>,
}

impl Worker {
    /// Start the thread. It ends when the worker drops.
    #[must_use]
    pub fn start(commander: Arc<Commander>) -> Self {
        let (jobs, inbox) = channel::<Job>();
        let spawned = thread::Builder::new()
            .name("voice-commands".to_owned())
            .spawn(move || {
                for job in inbox {
                    commander.run(&job);
                }
            });
        if let Err(error) = spawned {
            // Nothing more can be done if stderr is closed.
            let _ignored = writeln!(
                std::io::stderr(),
                "voice-commands: no worker thread: {error}"
            );
        }
        Self { jobs }
    }

    /// Queue a job.
    pub fn submit(&self, job: Job) {
        // The send fails only if the thread did not start, and then nothing can run the job.
        let _ignored = self.jobs.send(job);
    }
}

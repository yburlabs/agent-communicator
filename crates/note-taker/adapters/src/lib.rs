//! The I/O of the `note-taker` module: the Claude Code program as a subprocess.
//!
//! The app starts one long run of `claude -p` in stream-json mode. The app
//! sends a message for each batch of turns. The agent answers with the tool
//! `report_batch`, and the app reads that call from the event stream.

mod runner;
mod store;
mod stream;
mod workspace;

pub use runner::{ClaudeCode, RunnerConfig};
pub use store::{load_switch, save_switch};
pub use workspace::{Workspace, prepare};

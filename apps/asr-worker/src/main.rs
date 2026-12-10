//! The speech engine process. All logic lives in the library.

fn main() -> std::process::ExitCode {
    asr_worker::run()
}

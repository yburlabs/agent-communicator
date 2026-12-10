//! The speech synthesis process. All logic lives in the library.

fn main() -> std::process::ExitCode {
    tts_worker::run()
}

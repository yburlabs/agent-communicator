# Read aloud

The play button of the notes feed reads a note aloud with an offline voice.
The module is `speech-out`. The feed and the commands see only the `Speaker`
trait in `speech-out-contract`.

- `ProcessSpeaker` in `speech-out-adapters` runs the `tts-worker` process
  and plays its sound with `cpal`. The worker starts at the first speech and
  ends after 60 seconds of silence, so a silent app holds no speech memory.
  The app sends a voice when its language is first spoken, so a voice that
  nobody hears is never in memory.
- `tts-worker` is sandboxed like `asr-worker`: no network and no user files.
  It gets the voice files on stdin and writes sentence events and PCM on
  stdout. The bytes name no engine (`speech_out_adapters::framing`).
- The engine is Piper on ONNX Runtime. `espeak-ng`, a GPL-3.0-or-later Rust
  port, makes the phonemes in the worker only. It unpacks its data to the
  temporary folder of the sandbox container at start.
- `models.toml` lists the voices: one `voice` entry and one `voice-config`
  entry for each, with the language. The first voice of a language wins. The
  app reads the table from `Contents/Resources/models/models.toml`. To swap
  a voice, change its entries. To swap the engine, write a new worker.
- A voice file has no license of its own. Walk the fine-tune chain of its
  training data (`docs/LICENSING.md` of Piper) before you add one. Put each
  attribution in `CREDITS.md`, which the bundle copies to `Resources`.
- `libonnxruntime` is the pinned Microsoft archive from `models.toml`. The
  worker loads it with `load-dynamic` from `Contents/Frameworks`. `app:bundle`
  signs it with the identity of the app, before the workers. The hardened
  runtime keeps library validation on.
- Without the worker, the library or a voice, the feed shows no play button.
- `check:asr` also runs the real voices through the real worker.

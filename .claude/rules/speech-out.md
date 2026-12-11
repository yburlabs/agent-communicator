# Read aloud

The play button of the notes feed reads a note aloud with an offline voice.
The module is `speech-out`. The feed and the commands see only the `Speaker`
trait in `speech-out-contract`.

- `EngineSwitch` is the speaker that the app gives to the feed and the
  commands. At each speech it reads `tts-voice` in the data folder and picks
  the engine: a voice of macOS (`AppleSpeaker`) or a downloaded voice. The
  rules are `decide` in `speech-out` core. A voice that is gone, or a language
  with no voice, gives way to the best voice, so a speech never fails over the menu.
- `tts-voice` holds 3 lines: `language: auto|ru|en`, `ru: <choice>` and
  `en: <choice>`. A choice is `auto` (the best installed voice of macOS for
  the language), `system:<identifier>` or `<engine>:<voice>`, such as
  `vosk:female_0` or `piper:ru_RU-dmitri-medium`. An old `piper` line means
  the Piper voice that the app downloaded. `auto` language reads the
  language of the text. `ru` or `en` reads every text in that language.
- The menu «Голос озвучки ▸» sets the file. It lists the language, then the
  voices of each language (premium and enhanced first), the voices that the
  app downloaded and «Скачать голоса…», which opens Spoken Content in System
  Settings. The list is made again each time the menu opens. A pick speaks a
  short sample at once.
- `AppleSpeaker` runs in the app, not in `tts-worker`: the speech service of
  macOS is not for a sandboxed worker. `AVSpeechSynthesizer` writes buffers
  and our own playback plays them, so the echo guard and stop work as for Piper.
  The system calls back on the main queue, so no test of a plain thread can
  hear it: test it on the dev app.
- The dev app with the file `dev-silent` in the data folder plays the system
  voices into a counter, not the speaker, and logs each speech in `voice.log`.
- `ProcessSpeaker` in `speech-out-adapters` runs the `tts-worker` process
  and plays its sound with `cpal`. The worker starts at the first speech and
  ends after 60 seconds of silence, so a silent app holds no speech memory.
  The app sends a voice when its language is first spoken, so a voice that
  nobody hears is never in memory.
- A downloaded voice has a warm state: cold, warming or ready. A worker sends
  `Ready` once at its start and once after each load, so the app knows when a
  voice can speak. The menu line of a voice that loads is gray and says
  «готовится…». The open menu changes the line in place. A click on a cold
  voice loads only that voice and speaks the sample when it is ready. A
  worker that ends after 60 s makes its voices cold again.
- No public API downloads an Apple voice. Apple says the user installs
  Enhanced and Premium voices in Settings, and `AssetInventory` of macOS 26
  serves speech recognition only. So `auto` uses the best voice that is
  installed (Premium first), and the app never sends the user to Settings.
- After the first launch, `onboarding` asks once if the user wants the model
  that the catalog marks `offer = true` (Silero Ксения). «Скачать» downloads
  it in the background, with the progress in the menu. When it is ready, it
  becomes the voice of its language, unless the user picked another. «Не
  сейчас» says that the menu «Голос озвучки» has the choice. The answer is in
  `voice-offer` in the data folder, so the question never comes back. A test
  copy never asks.
- `tts-worker` is sandboxed like `asr-worker`: no network and no user files.
  It gets the voice files on stdin and writes sentence events and PCM on
  stdout. The bytes name no engine (`speech_out_adapters::framing`).
- Nothing is bundled but the speech recognizer. The default voice is the one
  that the catalog marks `default = true`: the Apple voice, which needs no
  download. The first run uses it until the user picks another. Piper is a
  download entry (126 MB) that `tts-worker` runs, like Vosk.
- Piper runs on ONNX Runtime. `espeak-ng`, a GPL-3.0-or-later Rust
  port, makes the phonemes in the worker only. It unpacks its data to the
  temporary folder of the sandbox container at start.
- `models.toml` is the catalog of the `model-registry` module (see
  `model-registry.md`). The Piper entry lists its voices as `[[model.voice]]`
  and its files with `variant` and `role` (`model` or `config`). The first
  voice of a language wins. The app builds the catalog in. To swap a voice,
  change its entries. To swap the engine, write a new worker.
- A voice file has no license of its own. Walk the fine-tune chain of its
  training data (`docs/LICENSING.md` of Piper) before you add one. Put each
  attribution in `CREDITS.md`, which the bundle copies to `Resources`.
- `libonnxruntime` is the pinned Microsoft archive from `models.toml`. The
  worker loads it with `load-dynamic` from `Contents/Frameworks`. `app:bundle`
  signs it with the identity of the app, before the workers. The hardened
  runtime keeps library validation on.
- Without the worker, the library or a voice, the feed shows no play button.
- When the user starts to listen, `EngineSwitch::warm` starts the worker of the
  downloaded voice that the choice names and loads it, so the first speech does
  not wait 15 s for Qwen. It warms one engine, never at app start. The worker
  still ends after 60 s without speech.
- `check:asr` also runs the real voices through the real worker.

## Downloaded voices

- Vosk-TTS (783 MB) and Qwen3-TTS (4.5 GB) are voices that the app downloads
  on request, because they are too big to ship. The menu line «Скачать голоса
  …» asks first and states the size and the license. Then the app downloads the
  files into `voices/<pack id>` in the data folder. The same menu cancels the
  download and deletes the files. Each engine is an entry in
  `models.toml`, and a `Runner` in `apps/app/src/speech.rs` says which
  worker speaks it.
- A pack is pinned: a ZIP file with one SHA-256 (Vosk), or single files at one
  revision of a Hugging Face repository, each with its own SHA-256 (Qwen).
  The registry downloads with `/usr/bin/curl` and checks each file. A
  `.ready` file marks a folder that is whole. A partial file stays after a
  failure, and the next try goes on from it.
- `PackSpeaker` runs a worker on the files of a pack. The worker starts at the
  first speech and ends after 60 seconds of silence, as for Piper. A new
  downloaded engine is a new entry in `models.toml`, a `Runner` and a worker.
- Vosk runs in `tts-worker <runtime> vosk`. The app streams the files to the
  worker (`write_load_from_files`), so the app never holds them. The Vosk front
  end is in `speech_out::vosk`, with no I/O: it ports `vosk-tts`. A test
  compares it with the numbers that the Python package gives for the real model.
- Qwen runs in `qwen-worker`, a Swift program in `swift/qwen-worker`. MLX has
  no Rust binding for Qwen3-TTS. The program speaks the same bytes as
  `tts-worker`. The app sends the path of the model folder, not the files,
  because MLX reads the 4.5 GB from the disk (`by_path`). The sandbox of the
  worker allows read access to the `voices` folder of the app and nothing else.
- `mise run app:bundle` and `check:swift` build `qwen-worker` with SwiftPM.
  `check:swift` skips where Xcode has no Metal Toolchain, such as the CI
  runner, so only a Mac with the toolchain checks the Swift code. Xcode needs
  its Metal Toolchain: run
  `xcodebuild -downloadComponent MetalToolchain` once. The release workflow
  does it. `mlx-audio-swift` is pinned to one revision in `Package.swift`.
- macOS ties the sandbox container of a worker to the signer of its first run.
  If you sign `qwen-worker` ad hoc in a test, its start hangs later with a real
  identity, and you cannot remove the container. Test only the bundle that
  `app:bundle` signs.

## Silero (non-commercial)

- Silero v5 Russian (`v5_ru.pt`) has the license CC BY-NC-SA 4.0: no
  commercial use. The app never ships, hosts or converts it. It downloads
  the file from `models.silero.ai` after an alert that names the license,
  the author and the size. The menu line says «только некоммерческое
  использование».
- Silero has no Rust runtime, and the model is a `torch.package` with Python
  code. The entry has the backend `python`: the bundled `uv` installs the
  pinned CPython 3.12 into `python/` of the data folder, then the pinned
  wheels into `voices/silero-v5-ru/venv`. It is 0.4 GB to download and
  about 1.1 GB on disk. Delete removes the venv, not the shared Python.
- `finish` of an entry can still run a last step on the pack folder.
- The worker is `apps/app/silero/worker.py`. `/bin/sh` runs
  `Resources/silero/launch.sh`, a resource that the bundle seal covers.
  It speaks the same bytes as `tts-worker`. It runs under
  `sandbox-exec` (`profile.sb`): no network, read-only pack folder, no home
  folder. `sandbox-exec` is deprecated but works, and no signing is needed for
  a Python that the app downloads. A test showed that network, DNS, home,
  writes and `exec` fail.
- macOS checks each new library at its first run: the first `import torch`
  took 17 s. The entry has a `finish` step that imports torch at the end of
  the install, so the first voice load takes 3 s, not 18 s.
- The worker holds about 0.85 GB and ends after 60 s of silence. The first
  speech after a start takes about 1.5 s.

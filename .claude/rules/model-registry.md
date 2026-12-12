# Model registry

The module `model-registry` knows every model of the app: voices, the
speech recognizer, the speech detector and the libraries they need. The
catalog is `models.toml`, and the app builds it in.

- An entry has an id (the folder name), an engine, a kind, a title, the
  languages, a license, an optional notice for the confirm alert, a backend,
  and files with a SHA-256 each. A new model is a new entry.
- `default = true` marks the model that a new install uses, one for each
  kind. No `tts` entry has it, so a new install reads nothing aloud.
- A speech recognizer is an entry of the kind `asr`. A new one needs an
  entry, a `Runner` in `apps/app/src/asr.rs` that names its worker, and the
  worker. Its speech detector is the entry that the `Runner` names.
- The backend is `system` (macOS has it, no files), `bundled`
  (`models:fetch` downloads it and `app:bundle` copies it) or `download` (the
  app downloads it after the user agrees, from an `https` address).
- The backend `python` is `download` plus a Python environment. The entry
  has `[model.python]`: a CPython version and a `requirements` text with one
  `name==version` line and a `--hash=sha256:` for each wheel. The bundled
  `uv` (`Contents/MacOS/uv`) runs `python install`, `venv` and `pip install
  --require-hashes --only-binary :all: --no-deps` with its own environment.
  A wheel with another hash fails the install. CPython (`python/`) is
  shared by all python entries. After an install, `uv cache clean` empties
  the wheel cache (`uv-cache/`), so a second model downloads its wheels
  again. `uv` runs only during an install, outside the sandbox of the
  workers.
- `ModelStore` in `model-registry-contract` is the API for other modules:
  `entries`, `state`, `install`, `cancel`, `remove` and `folder`. A module
  that needs a model asks the store, and never downloads by itself.
- The state of an entry is absent, downloading with progress, unpacking,
  ready or failed. The menus read it.
- `Catalog::new` rejects a repeated id, a download that is not `https`, a
  SHA-256 that is not 64 hex digits and a path that leaves the folder.
- There is no Background Assets backend. Its managed asset packs need packs
  that we build with Apple's packaging tool and host over HTTPS. That
  means we host and
  repackage third-party models, and the Silero license forbids it. Apple's
  docs also do not say that a Developer ID app can use self-hosted packs. No
  public API downloads an Apple voice, so the menu opens Spoken Content in
  System Settings.
- To update a pin, change `sha256` and `size` of the file in one pull request.
  The `Downloader` checks each file again before it marks an entry ready.

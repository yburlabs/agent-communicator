# Computer control

The menu «Управление компьютером ▸» turns on Dexter, a small model that
decides where to click in a browser window. Nothing runs it now, so the
menu only installs, loads and removes it. The module is `dexter`, and the
menu is in `apps/app/src/computer.rs`. The feature `ComputerControl` of the
`features` module holds the switch, and it is off until the user turns it on.

## The menu

- «Claude Code» is gray, with the reason «Claude Code не умеет работать в
  фоне и только с одной вкладкой». `claude -p` has no computer use, and
  Claude in Chrome has no way to bind one tab.
- «Dexter» installs on the first click, after an alert that names the size,
  the license and the Accessibility permission. It shows the progress of the
  download. After the install it is checked when the switch is on.
- «Выключено» turns the switch off. «Удалить Dexter» stops the worker, turns
  the switch off and deletes the files.

## The model

- The entry `dexter-1-0-8b` of `models.toml` is a `python` model: the bundled
  `uv` installs CPython 3.13 and 86 hashed wheels (about 1.1 GB), and the
  registry downloads the weights (4.4 GB) and the authors' sources. Every file
  is pinned: the Hugging Face revision `96ffac4` and the GitHub commit
  `cd246cd` of `Steelman-Labs/dexter`.
- The wheels are the import trace of the worker. The authors also list
  packages for their screen, logs and keyboard: they are left out.
- The worker is `apps/app/dexter/worker.py`, started by `launch.sh` under
  `sandbox-exec` (`profile.sb`). It gets a picture from a file and answers
  with a point or `done`. It posts no event and types nothing.
- The sandbox has no internet, DNS or home folder. It allows only the
  loopback, because the authors' server and client talk there. A test in
  `computer.rs` runs `nc` in the real profile: the loopback connects and the
  internet does not. `mach-lookup` allows only `com.apple.MTLCompilerService`.
  MLX needs the Metal cache folders of the user cache.
- The worker loads in 7 to 17 s and decides in 2 to 5 s. It ends after 60 s
  of silence. `Dexter::warm` loads it when the user starts to listen, only if
  the switch is on and the model is ready.

## The click helper

The helper is `screen-helper` (see `screen-helper.md`). It clicks inside a
window rectangle and refuses any other point. The app does not start it now.

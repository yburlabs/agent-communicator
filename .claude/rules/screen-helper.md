# Click helper

The helper `screen-helper` (`apps/screen-helper`) is the only program that
posts mouse events for the voice commands. It is a separate binary, so only
it needs the Accessibility permission, not the app.

- It reads one command per line and answers with one line: `click X Y in
  WX WY WW WH`, `scroll X Y DY in WX WY WW WH`, `release` and `status`. The
  lines come on stdin, or over a socket with `screen-helper serve <socket>`.
- It refuses a point outside the window rectangle of the command, a window
  that is empty or larger than 16384 points, and a scroll over 20 lines.
  It has no key command, so it never types.
- It never asks for a permission. `status` uses only the preflight calls,
  which show no prompt. A click without the permission gives an error.
- Tests use a fake `Sink`. No test posts a real event.
- `app:bundle` builds it as the app
  `Contents/Helpers/AgentCommunicator Screen.app`, with its own bundle id,
  and signs it with no sandbox: a sandboxed program cannot post mouse events.

## Who holds the permission

macOS gives a permission to the responsible process. A child that a terminal
starts runs under the terminal: `status` from a terminal said `access=yes`
because of the terminal. So the app starts the helper app with
`/usr/bin/open -g -n -a <app> --args serve <socket>`. Launch Services then
makes the helper its own responsible process.

- The socket is in the temporary folder of the user: a socket path holds 103
  bytes at most, and the data folder is longer. Its mode is 0600.
- The helper serves one connection and ends. It also ends if the app does
  not connect in 30 s. The app starts it at the first action of a run.
- Screen capture is not in the helper yet. The app has no `Screen`, so
  `computer.rs` reports `Unavailable::Off` and the app clicks nothing.

## Steps for the user

1. Run `mise run app:install`.
2. Click the button with the right mouse button. Choose «Управление
   компьютером», then «Dexter». Agree, and wait for the download.
3. Open System Settings, Privacy & Security, Accessibility. Press the plus
   button and add `~/Applications/AgentCommunicator Dev.app/Contents/Helpers/
   AgentCommunicator Screen.app`. Turn it on.
4. Do the same in Screen Recording when the screen capture ships.

# Click helper

The helper `screen-helper` (`apps/screen-helper`) is the only program that
posts mouse events for the voice commands. It is a separate binary, so only
it needs the Accessibility permission, not the app.

- It reads one command per line on stdin and answers on stdout: `click X Y in
  WX WY WW WH`, `scroll X Y DY in WX WY WW WH`, `release` and `status`.
- It refuses a point outside the window rectangle of the command, a window
  that is empty or larger than 16384 points, and a scroll over 20 lines.
  It has no key command, so it never types.
- It never asks for a permission. `status` uses only the preflight calls,
  which show no prompt. A click without the permission gives an error.
- Tests use a fake `Sink`. No test posts a real event.
- `app:bundle` builds it with its own bundle id and signs it with no sandbox:
  a sandboxed program cannot post mouse events.

## Who holds the permission

macOS gives a permission to the responsible process. A child that the app
starts can run under the permission of the app, and a child that a terminal
starts runs under the terminal: `status` from a terminal said `access=yes`
because of the terminal. To make the helper hold its own permission, start
it through Launch Services (`open`) and talk over a socket. The app does not
start it yet.

## Steps for the user

1. Run `mise run app:install`.
2. Open System Settings, Privacy & Security, Accessibility. Add
   `~/Applications/AgentCommunicator Dev.app/Contents/MacOS/screen-helper`
   with the plus button, and turn it on.
3. Do the same in Screen Recording when the screen capture ships.

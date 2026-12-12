# Click helper

The helper `screen-helper` (`apps/screen-helper`) is the only program that
posts mouse events. It is a separate binary, so only it needs the
Accessibility permission, not the app. No code of the app starts it now:
no voice command clicks.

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
because of the terminal. So a caller must start the helper app with
`/usr/bin/open -g -n -a <app> --args serve <socket>`. Launch Services then
makes the helper its own responsible process.

- The socket is in the temporary folder of the user: a socket path holds 103
  bytes at most, and the data folder is longer. Its mode is 0600.
- The helper serves one connection and ends. It also ends if the caller does
  not connect in 30 s.
- The helper never takes a picture and has no Screen Recording permission.

## Add the permission for a test

1. Run `mise run app:install`.
2. Open System Settings, Privacy & Security, Accessibility. Press the plus
   button and add `~/Applications/AgentCommunicator Dev.app/Contents/Helpers/
   AgentCommunicator Screen.app`. Turn it on.

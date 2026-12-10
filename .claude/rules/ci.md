# CI runner

The `check` job in `.github/workflows/ci.yml` runs on a self-hosted
runner on the owner's MacBook, not on GitHub's machines. The `release`
and `harness` workflows still run on GitHub's machines.

## Where it runs

- The runner runs as the macOS user `ci-runner`, a standard user with no
  admin rights. Its files are in `/Users/ci-runner/actions-runner`.
- It is registered to this repo as `ci-runner-arm64`, with the label
  `agent-communicator-mac`.
- It starts as a launch agent when `ci-runner` logs in. The tests open
  windows, so the runner needs a logged-in session. The session runs in
  the background while the owner works in their own session.
- The background session has no screen. Core Animation completes every
  animation there at once. Write tests that pass in such a session.

## Rules

- Never put signing secrets or release jobs on this runner.
- Never run the runner in the owner's own macOS user.
- Never change these repo settings: pull requests from collaborators
  only, approval of workflows for all outside contributors, issues off.
  They keep strangers' code off the owner's Mac.
- You cannot log in as `ci-runner` or use `sudo`. Ask the owner for
  these steps.

## If `check` waits in the queue

1. Check the runner status with
   `gh api repos/yburlabs/agent-communicator/actions/runners`.
2. If it is `offline`, the owner has to log in. Ask the owner to do these
   steps:
   1. Log in as CI Runner, from the user menu in the menu bar or the
      login screen.
   2. Press Control-Command-Q to lock the screen.
   3. Log back in to their own account. Do not log out of CI Runner.
3. If the runner stays offline, it needs a new install. Write a script
   for the owner to run in Terminal. The script runs the steps below as
   `ci-runner` through `sudo -u ci-runner -H`:
   1. Download `actions-runner-osx-arm64` from the latest release of
      `actions/runner`, and check its SHA-256.
   2. Run `config.sh --unattended --replace --name ci-runner-arm64
      --labels agent-communicator-mac` with a token from
      `gh api -X POST repos/yburlabs/agent-communicator/actions/runners/registration-token`.
   3. Run `./svc.sh install`.

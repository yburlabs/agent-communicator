# agent-communicator

## Setup

Run `./bin/mise install`. Toolchain work (install, update mise, add a tool)
follows the `toolchain` skill.

## Apps and the template

`rust-bootstrap` is the template for app repos. Each app is its own repo,
made and updated with Copier.

- In `rust-bootstrap` (no `.copier-answers.yml`), create a new app repo
  only with the `app-repo` skill.
- In an app repo (it has `.copier-answers.yml`), update the harness with
  the `app-repo` skill before you start each task.

## Architecture

The product is a Cargo workspace of business modules. Each module has a
public contract crate. Before you add or change a crate, read
`.claude/rules/architecture.md`.

Create a module only with the `new-module` skill, never by hand.

## Build and release the app

- The user runs the release app `/Applications/AgentCommunicator.app`.
  Never install, quit or change it. Never touch its data in
  `~/Library/Application Support/com.yburlabs.agent-communicator/`.
- To test the app on this Mac, run `mise run app:install`. It builds the
  dev app `AgentCommunicator Dev` and installs it in `~/Applications`. It
  restarts only that copy.
- The dev app is signed with the first unrevoked "Developer ID Application"
  identity in the keychain, else "Apple Development" (`DEV_IDENTITY`
  overrides it), so macOS keeps its microphone and audio grants across
  builds. `app:bundle` checks each certificate with OCSP, because macOS does
  not start an app that a revoked certificate signed. With no identity, it
  signs ad hoc, and macOS asks again after each build.
- The dev app has the bundle id `com.yburlabs.agent-communicator.dev`.
  It keeps its own ledger and never updates itself.
- `app:bundle` builds the release app only if `DEVELOPER_ID_IDENTITY` is
  set. Only the release workflow sets it.
- Tests show no window to the user: each test panel has alpha 0.
- If the user asks to release the app, read
  `.claude/skills/release/SKILL.md` and follow it. The user can also type
  `/release`. Release only when the user asks: a tag push publishes the app.
- The release tag `v<version>` is the app version. The workspace version
  in the root `Cargo.toml` is only the version of local builds.

## CI

The `check` job runs on a self-hosted runner on the owner's MacBook.
Before you change CI or debug a CI job that waits or fails, read
`.claude/rules/ci.md`.

## Done means checked

- Work is done only when `mise run check` passes.
- If it fails, run `mise run fix`, then `mise run check` again.
- Fix what remains by hand from the tool's message. After each fix, run
  only the failing `mise run check:<name>` again.
- If a check can pass only by disabling a rule, adding an ignore or
  suppression, or skipping it, stop and ask the user to decide.
- Edit check configs (`mise.toml` and tool config files) only with the
  `Edit` tool, never with shell commands.

## Pull requests

- Make every change on a branch, and open a pull request to `main`.
- Fill in every section of `.github/pull_request_template.md` in the pull
  request body.
- Never merge a pull request. The user merges.
- The harness is the set of files that `mise run ci:harness` lists: rules,
  skills, checks, tool configs and CI. If a pull request changes the
  harness, the `harness` check fails until it has the `harness-approved`
  label.
- Add the `harness-approved` label only when the user tells you to in chat.

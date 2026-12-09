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

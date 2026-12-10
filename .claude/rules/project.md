# Project conventions

## Ownership

- Claude is the only developer. The user does not review code.
- Verify every change yourself with `mise run check`. Do not ask the user to
  read a diff.
- Use only safe automatic fixes. Do not turn on unsafe fixes in any tool.

## Tools and docs

- Install and run tools only with `mise`. Do not write install scripts.
- Use ready-made, maintained tools and their configs. Do not write your
  own check scripts, scaffolds or code generators.
- A `mise` task can join tool commands with a few lines of shell. Keep the
  logic of each check in the tool.
- Before you decide that only your own code can close a gap, search
  primary sources for a tool that closes it.
- If no tool closes a gap, tell the user the gap, the options and the
  effect of each. The user decides whether to accept the gap.
- Choose the fastest and lightest tool. If one is written in Rust, choose
  it.
- Do not add hooks: no Claude Code hooks and no git hooks.
- `CLAUDE.md` and `.claude/` hold all the docs for Claude.
- The root `README.md` of `rust-bootstrap` tells people how to create an
  app with Claude. Copier does not copy it to app repos.
- Do not add any other README.
- Do not add `AGENTS.md`. Claude is the only agent in this project.

## Boy Scout rule

Leave every file that you touch better than you found it. This applies to
code, docs, rules, skills, configs and the harness.

- When you change a file, also fix what is wrong in it: stale facts, dead
  config, outdated comments and code that breaks a current rule.
- When you change code or a tool, update the docs, rules, skills and
  configs that describe it in the same pull request.
- Keep each fix small and in the same pull request. List it in "What
  changes".
- If a fix changes behavior or is large, put it in a separate pull request.

## Current tools and practices

- When a task touches a tool, a check or a config, find the tool's latest
  version with `./bin/mise latest <tool>`. Read its release notes.
- If a newer version exists, upgrade it as the `toolchain` skill says.
- When a task touches the build, the tests, CI or the app's runtime, search
  for newer tools, settings and practices.
- Search for those that make the build or the app faster, or keep the app
  running without failures.
- Read primary sources: official docs, release notes and the tool's
  repository.
- Adopt a new tool or practice only if it is faster, more reliable or
  better maintained than the current one. A newer release alone is not a
  reason.
- Record each choice as `.claude/rules/decisions.md` says.

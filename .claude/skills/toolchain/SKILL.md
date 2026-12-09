---
name: toolchain
description: Install, update or change this project's toolchain with mise. Use when asked to set up or install the project, update or upgrade mise, add, upgrade or remove a tool (rust, rumdl, agnix, tombi, typos, biome, zizmor, kingfisher, cargo-deny, cargo-nextest, cargo-shear, cargo-llvm-cov, cargo-generate, cargo-strata, uv, copier), or when check:mise fails.
---

# Toolchain

mise is the only installer. `bin/mise` is a generated launcher pinned to one
mise version. `min_version` in `mise.toml` must equal that pin.

Change `mise.toml` only with the `Edit` tool.

## Install

Run `./bin/mise install`. It downloads the pinned mise on first run, then every
tool in `mise.toml`. Never write a custom install script.

## Update mise

1. Run `mise run mise:update`. It updates the global mise, generates `bin/mise`
   for that version and sets `min_version` to it.
2. Run `mise run check`.
3. Commit `bin/mise` and `mise.toml` together.

Never edit `bin/mise` by hand. Never run `./bin/mise self-update`.

## Add, upgrade or remove a tool

1. Find the exact version with `./bin/mise latest <tool>`.
2. To add or upgrade a tool, set `<tool> = "<exact version>"` in the `[tools]`
   table of `mise.toml` with the `Edit` tool. Never use `latest` or a range.
3. To remove a tool, delete its line from `[tools]` with the `Edit` tool.
4. Run `./bin/mise install`.
5. Run `mise run check`.

## check:mise fails

- If the message is `min_version != bin/mise pin` or `bin/mise differs`, the
  two values drifted or someone edited `bin/mise`. Run `mise run mise:update`.

---
name: new-module
description: Create the crates of a new business module with `mise run new:module`. Use when the product needs a new business capability, or when asked to add a module, a bounded context or a new crate under crates/. Never create a module crate by hand.
---

# New module

The template in `templates/module` creates the module crates. Do not write
their `Cargo.toml`, `src/lib.rs` or `clippy.toml` by hand.

## When to use it

- Use it for a new business capability that has its own data and rules.
- Do not use it to add code to a module that exists. Add files to that
  module's crates.
- If a module that exists starts to do I/O, give it an adapters crate:
  copy `templates/module/adapters` to `crates/<module>/adapters` and
  replace `{{project-name}}` with the module name.

## Create the module

1. Choose the name: the business term in lowercase kebab-case, such as
   `order-book`.
2. If `members` in the root `Cargo.toml` has no `"crates/*/*"`, add it.
3. If the module does I/O, run `mise run new:module <name>`.
4. If the module does no I/O, run `mise run new:module <name> --no-io`.
5. If this is the first module with an adapters crate, set
   `allow_unknown_names = false` in `strata.toml`.
6. Run `mise run check`.

The command writes `crates/<name>/contract`, `crates/<name>/core` and
`crates/<name>/adapters`. It fails before it writes anything if `members`
has no `"crates/*/*"` or if a package with one of the names exists.

## Add dependencies

- Add a dependency when the code first uses it. The check fails on an
  unused dependency.
- Add a workspace crate with
  `cargo add --package <crate> --path crates/<module>/<kind>`, such as
  `cargo add --package billing --path crates/order-book/contract`.
- Add an external crate with `cargo add --package <crate> <dependency>`.
- If an external crate does I/O, add its `deny.toml` entry, as
  `.claude/rules/architecture.md` says.

## What the checks prove

- Cargo fails on a crate without `[lints] workspace = true`.
- clippy fails on I/O in a pure crate.
- `cargo-strata` fails on a dependency that the module rules do not allow,
  for every module, with no edit to `strata.toml`.
- `cargo-strata` fails on a crate outside the `contract`, `core` and
  `adapters` folders.
- No check proves that the template made a crate. The checks prove that
  the crate follows the rules.

# Module architecture

The product is a Cargo workspace. Native tools check most rules: Cargo,
rustc and clippy lints, and `cargo-deny`. `cargo-strata` checks only which
crates may depend on which (`strata.toml`). If you change a rule, change
its config and this file together.

## Modules

- A module is one business capability. Name it with the business term, in
  lowercase kebab-case, such as `order-book`.
- A module is a folder, `crates/<module>/`. Each crate folder in it names
  the crate kind: `contract`, `core` or `adapters`, such as
  `crates/order-book/contract` for the crate `order-book-contract`.
- The folder, not the crate name, sets the kind. `cargo-strata` rejects a
  crate in any other folder.
- Put each app in `apps/<name>`. An app is a composition root: it builds
  the adapters, gives them to the use cases and runs them.

## Crates of a module

| Folder | Crate | What it holds | It can use |
| --- | --- | --- | --- |
| `contract` | `<module>-contract` | Data types and traits that other modules use | Other contracts |
| `core` | `<module>` | Domain and use cases, with no I/O | Its own contract, other contracts |
| `adapters` | `<module>-adapters` | Trait implementations, with all I/O | Its own module and contract, other contracts |

- Give every module a contract crate and a `<module>` crate.
- If a module has I/O, add an adapters crate.
- A module has only these 3 crates.
- Only an app can use an adapters crate.
- Only the module's own adapters crate and the apps can use `<module>`.
- No crate can use an app.
- `cargo-strata` checks this table for every crate in `crates/` and
  `apps/`, tests included. A new module needs no edit in `strata.toml`.

## Boundaries

- A crate can use only the crates in its `Cargo.toml`.
- Make items `pub(crate)` unless another crate uses them. The
  `unreachable_pub` lint finds a `pub` item that no other crate can reach.
- Put a trait at a crate boundary as `dyn Trait`, not as a generic. Generic
  code compiles again in every crate that uses it.
- Write each mapping between two crates' types as a function. The orphan
  rule rejects a `From` impl between two types from other crates.
- Keep `serde` derives and wire types in adapters crates.

## Pure crates

A contract crate and a `<module>` crate are pure: they have no I/O.

- The root `clippy.toml` bans file, network, process, environment, thread
  and clock calls. Get these through a trait that an adapter implements.
- An adapters crate and an app do I/O. Give each one its own `clippy.toml`:
  a copy of `apps/app/clippy.toml`.
- Do not add a `build.rs`.

## Unsafe code

The workspace denies `unsafe_code`. A pure crate forbids it in its
`lib.rs`, so no attribute can let it in.

- Write unsafe code only in an adapters crate or an app, and only for a
  binding with no safe API, such as an AppKit subclass.
- Put `#![expect(unsafe_code, reason = "...")]` on each module that needs
  it, not on the whole crate.
- Start each `unsafe` block with a `// SAFETY:` comment. The
  `undocumented_unsafe_blocks` lint finds a block without one.

## Add a module

Create a module only with the `new-module` skill. It runs the
`templates/module` template.

## Generated and hand-written code

- The template writes the crate skeletons: `Cargo.toml`, the crate docs in
  `src/lib.rs` and the adapters `clippy.toml`.
- You write the domain, the use cases, the contract types and traits, the
  adapters and the tests.
- If you change `apps/app/clippy.toml`, change its copy in the template too.

## External crates

- If an external crate does I/O, such as `tokio` or `reqwest`, add a
  `[bans] deny` entry for it in `deny.toml`. List the adapters crates and
  apps that use it as its `wrappers`. `cargo-deny` fails if a crate in
  `wrappers` does not use it, so keep the list equal to the real users.
- The `deny.toml` policy applies to every crate: licenses, advisories, one
  version of each crate, and crates.io as the only source.

## Tests

- Put unit tests in a `#[cfg(test)] mod tests` in the same file.
- Put the integration tests of a crate in one binary,
  `tests/it/main.rs`, with one module for each topic. Each file directly in
  `tests/` is its own binary and links on its own.
- Keep `main.rs` of an app to one call into its library, such as
  `app::run()`. The coverage gate does not measure `main.rs`.

## Rules that no tool checks

When you add a crate, check these rules yourself:

- The template made the crate.
- The crate name starts with the name of its module folder.
- An adapters crate or app has its own `clippy.toml`.
- An external I/O crate has a `deny.toml` entry.
- A contract or `<module>` crate keeps `#![forbid(unsafe_code)]` in its
  `lib.rs`.

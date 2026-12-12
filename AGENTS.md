# codesrc

CLI that fetches package source code for coding agents. Rust binary in `cli/`,
Node shim in `bin/codesrc.js`, npm packaging scripts in `scripts/`.

## Build & verify

```bash
cargo build --manifest-path cli/Cargo.toml
cargo test --manifest-path cli/Cargo.toml        # unit tests inside src/
cargo clippy --manifest-path cli/Cargo.toml -- -D warnings
cargo fmt --manifest-path cli/Cargo.toml -- --check
```

There is no workspace root Cargo.toml in the repo. `cli/Cargo.toml` contains an
empty `[workspace]` table — required because `~/Development/Cargo.toml` is an
unrelated Warp workspace that would otherwise claim `cli/` as a member.
`cli/clippy.toml` (empty) prevents clippy from inheriting `~/Development/.clippy.toml`,
which bans `std::process::Command` (legitimately used by `core/git.rs`).

## Layout

- `cli/src/main.rs` — clap CLI: `fetch`, `path`, `list`, `remove`, `clean`; global `--local` flag
- `cli/src/commands/` — thin per-subcommand layer
- `cli/src/core/` — `cache.rs` (sources.json index), `fetcher.rs` (cache-miss orchestration),
  `git.rs` (shallow clone at tag/ref, `.git` removal unless `--keep-git`),
  `version.rs` + `version/{pnpm,yarn}.rs` (installed-version detection from lockfiles),
  `registries/` — one module per source: `npm`, `pypi`, `crates`, `rubygems`, `golang`, `nuget`, `repo`
- `cli/tests/fixtures/` — lockfile samples

## Conventions

- Adding a registry means: module in `core/registries/`, `Registry` variant +
  `registry_prefixes`/`detect_registry`/`parse_package_spec`/`resolve_package` arms
  in `mod.rs`, plus updates to `commands/list.rs`, `commands/remove.rs`
  (`ALL_REGISTRIES`), `main.rs` (`clean --<name>` flag), and README tables.
- Cache lives at `$CODESRC_HOME` or `~/.codesrc`; `--local` points it at
  `./.codesrc` (with its own `.gitignore` containing `*`) before dispatch.
- `sources.json` supports multiple versions per package: entries are keyed by
  (name, registry, version); on-disk layout is `repos/<host>/<owner>/<repo>/<version>/`.
- Smoke test pattern: `cd /private/tmp/codesrc-local-test && codesrc --local path <spec>`
  keeps the real cache untouched.

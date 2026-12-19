# codesrc

Give coding agents access to any package's source code. Resolves packages from registry APIs, shallow-clones at the correct version tag, and caches globally at `~/.codesrc/`.

## Install

```bash
npm install -g codesrc
```

Installing globally gives you the native Rust binary directly — no Node.js overhead on each run.

## Usage

`codesrc path` prints the absolute path to a package's source, fetching on cache miss. Compose it with any tool:

```bash
rg "parse" $(codesrc path zod)
cat $(codesrc path zod)/src/types.ts
find $(codesrc path pypi:requests) -name "*.py"
ls $(codesrc path crates:serde)/src/
grep -r "Router" $(codesrc path nrelab/next.js)/packages/next/src/
```

Multiple packages at once:

```bash
rg "parse" $(codesrc path zod react next)
```

Machine-readable output:

```bash
codesrc path zod react --json
codesrc fetch zod react --json
```

Specific versions:

```bash
rg "ZodError" $(codesrc path zod@3.22.0)
cat $(codesrc path pypi:flask@3.0.0)/src/flask/app.py
```

Options:
- `--cwd <path>` — working directory for lockfile version resolution
- `--verbose` — show progress during fetch
- `--keep-git` — keep `.git` directories in fetched sources (default: removed after cloning)
- `--local` — use `./.codesrc` in the current project instead of the global `~/.codesrc` cache (for `path`/`fetch`, the project directory is `--cwd` when given). The local cache writes its own `.gitignore` so fetched sources stay out of git status. `CODESRC_HOME` still applies when `--local` is not used.

### Fetch source code

Pre-fetch one or more packages or repos into the cache without printing paths:

```bash
codesrc fetch zod
codesrc fetch pypi:requests crates:serde nrelab/next.js
```

Options:
- `--cwd <path>` — working directory for lockfile version resolution
- `--quiet` / `-q` — suppress progress output
- `--keep-git` — keep `.git` directories in fetched sources

### List cached sources

```bash
codesrc list                         # human-readable
codesrc list --json                  # JSON output
codesrc list --registry npm          # only npm packages
codesrc list --filter "react"        # filter by name, version, or path
```

### Show cache status

```bash
codesrc status
codesrc status --json
```

### Remove cached sources

```bash
codesrc remove zod
codesrc remove nrelab/next.js
codesrc rm pypi:requests
```

### Clean cache

```bash
codesrc clean            # remove everything
codesrc clean --packages # only packages
codesrc clean --repos    # only repos
codesrc clean --npm      # only npm packages
codesrc clean --pypi     # only PyPI packages
codesrc clean --crates   # only crates.io packages
codesrc clean --rubygems # only RubyGems packages
codesrc clean --go       # only Go modules
codesrc clean --nuget    # only NuGet packages
```

## Supported Registries

| Registry | Prefix | Example |
|----------|--------|---------|
| npm | _(default)_ or `npm:` | `codesrc path zod` |
| PyPI | `pypi:`, `pip:`, `python:` | `codesrc path pypi:requests` |
| crates.io | `crates:`, `cargo:`, `rust:` | `codesrc path crates:serde` |
| RubyGems | `gem:`, `ruby:`, `rubygems:` | `codesrc path gem:rails` |
| Go modules | `go:`, `golang:`, `gomod:` | `codesrc path go:github.com/spf13/cobra` |
| NuGet | `nuget:`, `dotnet:` | `codesrc path nuget:Newtonsoft.Json` |
| GitHub | `owner/repo` or URL | `codesrc path nrelab/next.js` |
| GitLab | `gitlab:` or URL | `codesrc path gitlab:owner/repo` |
| Bitbucket | `bitbucket:` or URL | `codesrc path bitbucket:owner/repo` |

## How It Works

1. Resolves the package to a git repository URL via registry APIs
2. Detects the installed version from lockfiles (npm only) or uses latest
3. Shallow-clones the repo at the matching version tag
4. Caches in `~/.codesrc/repos/<host>/<owner>/<repo>/<version>/`
5. Tracks metadata in `~/.codesrc/sources.json`

The `CODESRC_HOME` environment variable overrides the default cache location.

## Development

Requires [Rust](https://rustup.rs) and [Node.js](https://nodejs.org) 24+.

```bash
# Build
cargo build --manifest-path cli/Cargo.toml

# Run tests
cargo test --manifest-path cli/Cargo.toml

# Build release + copy to bin/
npm run build:native

# Format
cargo fmt --manifest-path cli/Cargo.toml

# Lint
cargo clippy --manifest-path cli/Cargo.toml -- -D warnings
```

## License

Apache-2.0

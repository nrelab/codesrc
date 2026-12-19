---
name: codesrc
description: Fetch source code of npm, PyPI, crates.io, RubyGems, Go modules, NuGet, and git-hosted packages into a local cache so you can read and grep real dependency source instead of guessing from types or docs. Use when you need to understand how a library actually works, debug a dependency's behavior, or inspect implementation details of a package in the project.
requires:
  bins: ["codesrc"]
---

# codesrc — dependency source for agents

`codesrc` resolves a package spec to its real source repository, shallow-clones
the right version, caches it under `~/.codesrc` (or `./.codesrc` with `--local`),
and prints an absolute filesystem path you can `rg`/`cat`/`fd` directly.

## Core rule for agents: run `codesrc path`, then read the path

```bash
codesrc path zod                 # npm (default registry)
codesrc path pypi:requests       # PyPI
codesrc path crates:serde        # crates.io
codesrc path gem:rails           # RubyGems
codesrc path go:github.com/spf13/cobra   # Go module (go: prefix required)
codesrc path nuget:Newtonsoft.Json       # NuGet
codesrc path owner/repo          # git repo spec (GitHub shorthand)
codesrc path gitlab:owner/repo   # GitLab
codesrc path bitbucket:owner/repo
codesrc path owner/repo@canary   # repo at a branch/tag ref
```

`path` prints one absolute path per spec and fetches on cache miss — it is the
command you almost always want. `codesrc fetch` pre-warms the cache without
printing paths; `codesrc list` / `codesrc remove` / `codesrc clean` manage it.
Use `codesrc status` for cache location, counts, and disk usage.
Append `--json` to `path`, `fetch`, `list`, or `status` for structured output.

## Spec syntax

- `name` → latest version (npm also detects the version installed in `--cwd`'s
  lockfiles/node_modules automatically)
- `name@x.y.z` → pinned version
- Registry prefixes: `npm:`, `pypi:`/`pip:`/`python:`, `crates:`/`cargo:`/`rust:`,
  `gem:`/`ruby:`/`rubygems:`, `go:`/`golang:`/`gomod:`, `nuget:`/`dotnet:`
- Repo specs: `owner/repo` (GitHub), `gitlab:owner/repo`, `bitbucket:owner/repo`,
  full URLs, or `@ref` for a non-default branch/tag

## Workflow

```bash
# 1. Get the path (fetches if needed)
DIR=$(codesrc path lodash@4.17.21)

# 2. Read/grep the actual source
rg "debounce" "$DIR"
cat "$DIR/package.json"
```

- Multiple versions of the same package coexist in the cache — pin with
  `name@version` when the project's installed version matters.
- Repeat calls are instant cache hits.
- `--cwd <dir>` resolves npm versions from that project's lockfiles instead of
  the process cwd.
- `--local` uses `./.codesrc` in the project (self-ignoring via its own
  `.gitignore`) instead of the global cache — prefer it when working inside a
  git repo you don't want polluted, or when `CODESRC_HOME` is set.
- `--keep-git` (on `fetch`/`path`) preserves `.git` dirs — useful if you need
  `git log`/`git blame` inside the fetched source; default strips them.
- `--quiet`/`-q` on `fetch`, `--verbose` on `path` control output.

## When to use it

- "How does X actually implement Y?" — read the source, don't guess.
- Debugging a dependency bug: clone the exact installed version and trace it.
- Verifying API behavior, edge cases, or internals that docs/types don't show.
- Comparing implementations across package versions (`pkg@1.x` vs `pkg@2.x`).

If `codesrc` isn't installed, suggest `npm i -g codesrc` (or the project's
package manager equivalent).

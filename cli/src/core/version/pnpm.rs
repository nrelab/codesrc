use std::collections::{HashMap, HashSet, VecDeque};

use super::{clean_value, is_registry_version, split_pkg_spec, strip_peer_suffix, trim_quotes};

/// Dependency-graph node built up during pnpm parsing. Keys in the containing
/// map are the full snapshot id (`<name>@<version>[<peer-suffix>]`).
#[derive(Debug)]
struct PnpmNode {
    name: String,
    /// Version with peer suffix stripped — what we'd return to the caller.
    version: String,
    /// Snapshot ids of this node's direct dependencies.
    deps: Vec<String>,
}

#[derive(Debug, Default)]
struct PnpmGraph {
    nodes: HashMap<String, PnpmNode>,
    /// Snapshot ids that are direct deps of any importer (or top-level
    /// `dependencies:` in v5/v6 non-workspace lockfiles).
    roots: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Origin {
    /// Top-level `dependencies:` / `devDependencies:` etc. (v5/v6).
    Root,
    /// Inside an `importers.<name>.<group>:` block.
    Importer,
}

/// A frame on the indent-aware parse stack. The `usize` is the indent of the
/// line that opened the frame; children must be at indent strictly greater
/// than that value. `Frame::Root` has no header line and is never popped.
#[derive(Clone, Debug)]
enum Frame {
    Root,
    Importers(usize),
    Importer(usize),
    DepGroup(usize, Origin),
    /// Block-form dep entry awaiting a nested `version:` line.
    DepBlock {
        base: usize,
        origin: Origin,
        pkg_name: String,
    },
    Packages(usize),
    Snapshots(usize),
    /// Inside a `packages:` or `snapshots:` entry, collecting its subkeys.
    PkgEntry {
        base: usize,
        key: String,
    },
    /// Inside a pkg entry's `dependencies:` / `optionalDependencies:` block,
    /// collecting dep edges for `owner`.
    PkgDeps {
        base: usize,
        owner: String,
    },
}

impl Frame {
    fn base(&self) -> Option<usize> {
        match self {
            Frame::Root => None,
            Frame::Importers(b) | Frame::Importer(b) | Frame::Packages(b) | Frame::Snapshots(b) => {
                Some(*b)
            }
            Frame::DepGroup(b, _) => Some(*b),
            Frame::DepBlock { base, .. }
            | Frame::PkgEntry { base, .. }
            | Frame::PkgDeps { base, .. } => Some(*base),
        }
    }
}

/// Parse a `pnpm-lock.yaml` text and return the installed version of
/// `package_name`, if found.
///
/// Search priority:
/// 1. Direct match in `importers.<any>.{dependencies,devDependencies,optionalDependencies}`
/// 2. Direct match in top-level `{dependencies,devDependencies,optionalDependencies}` (v5/v6)
/// 3. Transitive resolution via BFS from root-importer deps through the
///    `snapshots:` (v9) or `packages:` (v6–v8) dep graph
/// 4. Fallback: first matching `packages:` or `snapshots:` key
pub(super) fn parse_pnpm_lock(text: &str, pkg: &str) -> Option<String> {
    let mut stack: Vec<Frame> = vec![Frame::Root];
    let mut graph = PnpmGraph::default();

    let mut importer_match: Option<String> = None;
    let mut top_match: Option<String> = None;
    let mut packages_fallback: Option<String> = None;

    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        if line.trim_start().starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let content = &line[indent..];

        // Pop frames whose scope has ended. Root (base == None) never pops.
        while let Some(top) = stack.last() {
            if let Some(base) = top.base() {
                if indent <= base {
                    stack.pop();
                    continue;
                }
            }
            break;
        }

        // Clone the top frame so we can mutate the stack inside the match.
        let top = stack.last().expect("stack never empty").clone();
        match top {
            Frame::Root => {
                if indent == 0 {
                    if let Some(key) = content.strip_suffix(':') {
                        match key.trim() {
                            "importers" => stack.push(Frame::Importers(indent)),
                            "dependencies" | "devDependencies" | "optionalDependencies" => {
                                stack.push(Frame::DepGroup(indent, Origin::Root));
                            }
                            "packages" => stack.push(Frame::Packages(indent)),
                            "snapshots" => stack.push(Frame::Snapshots(indent)),
                            _ => {}
                        }
                    }
                }
            }
            Frame::Importers(_) => {
                if content.ends_with(':') {
                    stack.push(Frame::Importer(indent));
                }
            }
            Frame::Importer(_) => {
                if let Some(key) = content.strip_suffix(':') {
                    if matches!(
                        key.trim(),
                        "dependencies" | "devDependencies" | "optionalDependencies"
                    ) {
                        stack.push(Frame::DepGroup(indent, Origin::Importer));
                    }
                }
            }
            Frame::DepGroup(_, origin) => {
                if let Some((k, v)) = content.split_once(':') {
                    let dep_name = trim_quotes(k.trim()).to_string();
                    let raw_value = v.trim();

                    if raw_value.is_empty() {
                        // Block form: version comes on a nested line.
                        stack.push(Frame::DepBlock {
                            base: indent,
                            origin,
                            pkg_name: dep_name,
                        });
                    } else {
                        let cleaned = clean_value(raw_value);
                        let stripped = strip_peer_suffix(cleaned);
                        // Add to graph roots using the raw (peer-including)
                        // value so the key matches `snapshots:` entries.
                        graph.roots.push(format!("{dep_name}@{cleaned}"));

                        // Filter at capture so workspace/link/file versions
                        // in one importer don't block a real version in a
                        // later importer.
                        if dep_name == pkg && is_registry_version(stripped) {
                            let captured = Some(stripped.to_string());
                            match origin {
                                Origin::Importer if importer_match.is_none() => {
                                    importer_match = captured;
                                }
                                Origin::Root if top_match.is_none() => {
                                    top_match = captured;
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            Frame::DepBlock {
                origin, pkg_name, ..
            } => {
                if let Some(rest) = content.strip_prefix("version:") {
                    let cleaned = clean_value(rest);
                    let stripped = strip_peer_suffix(cleaned);
                    graph.roots.push(format!("{pkg_name}@{cleaned}"));

                    if pkg_name == pkg && is_registry_version(stripped) {
                        let captured = Some(stripped.to_string());
                        match origin {
                            Origin::Importer if importer_match.is_none() => {
                                importer_match = captured;
                            }
                            Origin::Root if top_match.is_none() => {
                                top_match = captured;
                            }
                            _ => {}
                        }
                    }
                    stack.pop();
                }
            }
            Frame::Packages(_) | Frame::Snapshots(_) => {
                if let Some((key_part, value_part)) = content.split_once(':') {
                    let key = trim_quotes(key_part.trim());
                    let key = key.strip_prefix('/').unwrap_or(key);

                    if let Some((name, version_with_peer)) = split_pkg_spec(key) {
                        let version = strip_peer_suffix(version_with_peer).to_string();

                        graph
                            .nodes
                            .entry(key.to_string())
                            .or_insert_with(|| PnpmNode {
                                name: name.to_string(),
                                version: version.clone(),
                                deps: Vec::new(),
                            });

                        if name == pkg
                            && packages_fallback.is_none()
                            && is_registry_version(&version)
                        {
                            packages_fallback = Some(version);
                        }

                        if value_part.trim().is_empty() {
                            stack.push(Frame::PkgEntry {
                                base: indent,
                                key: key.to_string(),
                            });
                        }
                        // Else: inline value like `{}` — no children to parse.
                    }
                }
            }
            Frame::PkgEntry { key, .. } => {
                if let Some(sub_key) = content.strip_suffix(':') {
                    if matches!(sub_key.trim(), "dependencies" | "optionalDependencies") {
                        stack.push(Frame::PkgDeps {
                            base: indent,
                            owner: key,
                        });
                    }
                    // Ignore resolution/engines/peerDependencies/transitivePeerDependencies/etc.
                }
            }
            Frame::PkgDeps { owner, .. } => {
                if let Some((k, v)) = content.split_once(':') {
                    let dep_name = trim_quotes(k.trim());
                    let dep_value = clean_value(v);
                    if !dep_value.is_empty() {
                        let dep_key = format!("{dep_name}@{dep_value}");
                        if let Some(node) = graph.nodes.get_mut(&owner) {
                            node.deps.push(dep_key);
                        }
                    }
                }
            }
        }
    }

    importer_match
        .or(top_match)
        .or_else(|| resolve_transitive(&graph, pkg))
        .or(packages_fallback)
}

/// Breadth-first search from `graph.roots` through the snapshot dep graph,
/// returning the version of the first reached node whose name matches
/// `pkg`. Depth-first would pick a less-predictable version; BFS picks the
/// version at the shallowest transitive depth, which is closer to what's
/// actually hoisted in `node_modules`.
fn resolve_transitive(graph: &PnpmGraph, pkg: &str) -> Option<String> {
    if graph.nodes.is_empty() || graph.roots.is_empty() {
        return None;
    }
    let mut visited: HashSet<&str> = HashSet::new();
    let mut queue: VecDeque<&str> = graph.roots.iter().map(|s| s.as_str()).collect();
    while let Some(key) = queue.pop_front() {
        if !visited.insert(key) {
            continue;
        }
        let Some(node) = graph.nodes.get(key) else {
            continue;
        };
        if node.name == pkg && is_registry_version(&node.version) {
            return Some(node.version.clone());
        }
        for dep in &node.deps {
            if !visited.contains(dep.as_str()) {
                queue.push_back(dep.as_str());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::parse_pnpm_lock;

    // ---- pnpm: direct-lookup behaviour (preserved from previous rewrite) ----

    #[test]
    fn pnpm_v5_top_level_string_form() {
        let text = r#"lockfileVersion: '5.4'

specifiers:
  zod: ^3.22.0

dependencies:
  zod: 3.22.0

packages:
  /zod/3.22.0:
    resolution: {}
"#;
        assert_eq!(parse_pnpm_lock(text, "zod"), Some("3.22.0".into()));
    }

    #[test]
    fn pnpm_v6_top_level_object_form() {
        let text = r#"lockfileVersion: '6.0'

dependencies:
  zod:
    specifier: ^3.22.0
    version: 3.22.0

packages:
  /zod@3.22.0:
    resolution: {}
"#;
        assert_eq!(parse_pnpm_lock(text, "zod"), Some("3.22.0".into()));
    }

    #[test]
    fn pnpm_v9_importer_with_peer_suffix() {
        let text = r#"lockfileVersion: '9.0'

importers:
  .:
    dependencies:
      react-dom:
        specifier: ^18.0.0
        version: 18.2.0(react@18.0.0)

packages:
  react-dom@18.2.0:
    resolution: {}
"#;
        assert_eq!(parse_pnpm_lock(text, "react-dom"), Some("18.2.0".into()));
    }

    #[test]
    fn pnpm_scoped_package_importer() {
        let text = r#"lockfileVersion: '9.0'

importers:
  .:
    dependencies:
      '@scope/pkg':
        specifier: ^1.0.0
        version: 1.2.3
"#;
        assert_eq!(parse_pnpm_lock(text, "@scope/pkg"), Some("1.2.3".into()));
    }

    #[test]
    fn pnpm_fallback_to_packages_key() {
        let text = r#"lockfileVersion: '9.0'

packages:
  zod@3.22.0:
    resolution: {}
"#;
        assert_eq!(parse_pnpm_lock(text, "zod"), Some("3.22.0".into()));
    }

    #[test]
    fn pnpm_scoped_fallback_to_packages_key() {
        let text = r#"lockfileVersion: '9.0'

packages:
  '@scope/pkg@1.2.3':
    resolution: {}
"#;
        assert_eq!(parse_pnpm_lock(text, "@scope/pkg"), Some("1.2.3".into()));
    }

    #[test]
    fn pnpm_returns_none_when_absent() {
        let text = r#"lockfileVersion: '9.0'

importers:
  .:
    dependencies:
      react:
        specifier: ^18.0.0
        version: 18.0.0
"#;
        assert_eq!(parse_pnpm_lock(text, "zod"), None);
    }

    #[test]
    fn pnpm_ignores_peer_suffix_false_match() {
        let text = r#"lockfileVersion: '9.0'

importers:
  .:
    dependencies:
      react-dom:
        specifier: ^18.0.0
        version: 18.2.0(react@17.0.0)
"#;
        assert_eq!(parse_pnpm_lock(text, "react"), None);
    }

    #[test]
    fn pnpm_multiple_importers_first_wins() {
        let text = r#"lockfileVersion: '9.0'

importers:
  .:
    dependencies:
      zod:
        specifier: ^3.22.0
        version: 3.22.0
  apps/docs:
    dependencies:
      zod:
        specifier: ^3.23.0
        version: 3.23.0
"#;
        assert_eq!(parse_pnpm_lock(text, "zod"), Some("3.22.0".into()));
    }

    #[test]
    fn pnpm_devdependencies_in_importer() {
        let text = r#"lockfileVersion: '9.0'

importers:
  .:
    devDependencies:
      typescript:
        specifier: ^5.0.0
        version: 5.4.5
"#;
        assert_eq!(parse_pnpm_lock(text, "typescript"), Some("5.4.5".into()));
    }

    // ---- pnpm: new coverage ----

    #[test]
    fn pnpm_optional_dependencies_in_importer() {
        let text = r#"lockfileVersion: '9.0'

importers:
  .:
    optionalDependencies:
      fsevents:
        specifier: ^2.3.0
        version: 2.3.3
"#;
        assert_eq!(parse_pnpm_lock(text, "fsevents"), Some("2.3.3".into()));
    }

    #[test]
    fn pnpm_crlf_line_endings() {
        let text = "lockfileVersion: '9.0'\r\n\r\nimporters:\r\n  .:\r\n    dependencies:\r\n      zod:\r\n        specifier: ^3.22.0\r\n        version: 3.22.0\r\n";
        assert_eq!(parse_pnpm_lock(text, "zod"), Some("3.22.0".into()));
    }

    #[test]
    fn pnpm_empty_file() {
        assert_eq!(parse_pnpm_lock("", "zod"), None);
    }

    #[test]
    fn pnpm_only_comments() {
        let text = "# just a comment\n# another one\n";
        assert_eq!(parse_pnpm_lock(text, "zod"), None);
    }

    #[test]
    fn pnpm_inline_comment_stripped() {
        // pnpm doesn't actually emit inline comments, but hand-edited or
        // future-format files shouldn't leak comment text into versions.
        let text = r#"lockfileVersion: '9.0'

dependencies:
  zod: 3.22.0 # pinned
"#;
        assert_eq!(parse_pnpm_lock(text, "zod"), Some("3.22.0".into()));
    }

    #[test]
    fn pnpm_skips_link_version_in_importer() {
        // pnpm workspace dep pinned via `link:` must not be returned as a
        // version — it would be passed verbatim to npm and fail.
        let text = r#"lockfileVersion: '9.0'

importers:
  apps/web:
    dependencies:
      my-ui-lib:
        specifier: workspace:^
        version: link:../../packages/ui
"#;
        assert_eq!(parse_pnpm_lock(text, "my-ui-lib"), None);
    }

    #[test]
    fn pnpm_workspace_link_in_first_importer_does_not_block_later_real_version() {
        // First importer has a `link:` version; second has a real one. The
        // first-wins policy should skip the workspace link and capture the
        // real version.
        let text = r#"lockfileVersion: '9.0'

importers:
  apps/web:
    dependencies:
      shared:
        specifier: workspace:^
        version: link:../../packages/shared
  apps/docs:
    dependencies:
      shared:
        specifier: ^1.2.3
        version: 1.2.3
"#;
        assert_eq!(parse_pnpm_lock(text, "shared"), Some("1.2.3".into()));
    }

    #[test]
    fn pnpm_skips_link_version_in_top_level_deps() {
        let text = r#"lockfileVersion: '6.0'

dependencies:
  my-lib: link:../my-lib
"#;
        assert_eq!(parse_pnpm_lock(text, "my-lib"), None);
    }

    #[test]
    fn pnpm_skips_file_protocol_in_importer() {
        let text = r#"lockfileVersion: '9.0'

importers:
  .:
    dependencies:
      tarball-pkg:
        specifier: file:./pkg.tgz
        version: file:pkg.tgz
"#;
        assert_eq!(parse_pnpm_lock(text, "tarball-pkg"), None);
    }

    #[test]
    fn pnpm_indent_relative_parses_4_space_indent() {
        // Not how pnpm emits, but the stack-based parser shouldn't care.
        let text = r#"lockfileVersion: '9.0'

importers:
    .:
        dependencies:
            zod:
                specifier: ^3.22.0
                version: 3.22.0
"#;
        assert_eq!(parse_pnpm_lock(text, "zod"), Some("3.22.0".into()));
    }

    // ---- pnpm: transitive resolution ----

    #[test]
    fn pnpm_transitive_via_snapshots() {
        // foo is transitively reachable from root dep next via snapshots graph.
        let text = r#"lockfileVersion: '9.0'

importers:
  .:
    dependencies:
      next:
        specifier: ^14
        version: 14.0.0(react@18.2.0)

packages:

  foo@1.0.0:
    resolution: {}

  next@14.0.0:
    resolution: {}

  react@18.2.0:
    resolution: {}

snapshots:

  foo@1.0.0: {}

  next@14.0.0(react@18.2.0):
    dependencies:
      foo: 1.0.0
      react: 18.2.0

  react@18.2.0: {}
"#;
        assert_eq!(parse_pnpm_lock(text, "foo"), Some("1.0.0".into()));
    }

    #[test]
    fn pnpm_transitive_picks_reachable_version_among_multiple() {
        // Two react versions exist in snapshots; only 18.2.0 is reachable
        // from the root. BFS must pick 18.2.0, not the lexicographically-
        // first one (17.0.0).
        let text = r#"lockfileVersion: '9.0'

importers:
  .:
    dependencies:
      next:
        specifier: ^14
        version: 14.0.0(react@18.2.0)

snapshots:

  next@14.0.0(react@18.2.0):
    dependencies:
      react: 18.2.0

  react@17.0.0: {}

  react@18.2.0: {}
"#;
        assert_eq!(parse_pnpm_lock(text, "react"), Some("18.2.0".into()));
    }

    #[test]
    fn pnpm_transitive_falls_back_to_packages_when_unreachable() {
        // `unused` isn't reachable from any root; should fall back to the
        // first matching `packages:` key.
        let text = r#"lockfileVersion: '9.0'

importers:
  .:
    dependencies:
      zod:
        specifier: ^3
        version: 3.22.0

packages:

  unused@9.9.9:
    resolution: {}

  zod@3.22.0:
    resolution: {}

snapshots:

  zod@3.22.0: {}
"#;
        assert_eq!(parse_pnpm_lock(text, "unused"), Some("9.9.9".into()));
    }

    #[test]
    fn pnpm_transitive_handles_cycles() {
        // a → b → a cycle; looking up a non-cyclic pkg should still work.
        let text = r#"lockfileVersion: '9.0'

importers:
  .:
    dependencies:
      a:
        specifier: ^1
        version: 1.0.0

snapshots:

  a@1.0.0:
    dependencies:
      b: 1.0.0

  b@1.0.0:
    dependencies:
      a: 1.0.0
      target: 2.0.0

  target@2.0.0: {}
"#;
        assert_eq!(parse_pnpm_lock(text, "target"), Some("2.0.0".into()));
    }

    // ---- Fixture-backed tests ----

    const PNPM_V9_FIXTURE: &str = include_str!("../../../tests/fixtures/pnpm-v9-workspace.yaml");

    #[test]
    fn pnpm_fixture_direct_importer_dep() {
        assert_eq!(
            parse_pnpm_lock(PNPM_V9_FIXTURE, "next"),
            Some("14.0.0".into())
        );
    }

    #[test]
    fn pnpm_fixture_scoped_direct_dep() {
        assert_eq!(
            parse_pnpm_lock(PNPM_V9_FIXTURE, "@types/react"),
            Some("18.2.45".into())
        );
    }

    #[test]
    fn pnpm_fixture_multi_importer_first_wins() {
        // apps/web (react@18.2.0) is listed before apps/legacy (react@17.0.2).
        assert_eq!(
            parse_pnpm_lock(PNPM_V9_FIXTURE, "react"),
            Some("18.2.0".into())
        );
    }

    #[test]
    fn pnpm_fixture_transitive_via_bfs() {
        // js-tokens is only reachable via loose-envify; not a direct dep.
        assert_eq!(
            parse_pnpm_lock(PNPM_V9_FIXTURE, "js-tokens"),
            Some("4.0.0".into())
        );
    }

    #[test]
    fn pnpm_fixture_transitive_scheduler_prefers_reachable_from_web() {
        // Both scheduler@0.20.2 (via legacy) and scheduler@0.23.0 (via web)
        // exist. BFS from roots in file order reaches 0.23.0 first (web is
        // declared before legacy).
        assert_eq!(
            parse_pnpm_lock(PNPM_V9_FIXTURE, "scheduler"),
            Some("0.23.0".into())
        );
    }

    #[test]
    fn pnpm_fixture_absent() {
        assert_eq!(
            parse_pnpm_lock(PNPM_V9_FIXTURE, "definitely-not-here"),
            None
        );
    }

    #[test]
    fn pnpm_fixture_top_level_typescript_dev_dep() {
        assert_eq!(
            parse_pnpm_lock(PNPM_V9_FIXTURE, "typescript"),
            Some("5.3.3".into())
        );
    }
}

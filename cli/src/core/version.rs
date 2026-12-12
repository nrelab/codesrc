mod pnpm;
mod yarn;

use std::fs;
use std::path::Path;

fn strip_version_prefix(version: &str) -> String {
    version
        .trim_start_matches(|c: char| "^~>=<".contains(c))
        .to_string()
}

fn version_from_node_modules(package_name: &str, cwd: &Path) -> Option<String> {
    let path = cwd
        .join("node_modules")
        .join(package_name)
        .join("package.json");
    let content = fs::read_to_string(path).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&content).ok()?;
    parsed.get("version")?.as_str().map(|s| s.to_string())
}

fn version_from_package_lock(package_name: &str, cwd: &Path) -> Option<String> {
    let path = cwd.join("package-lock.json");
    let content = fs::read_to_string(path).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&content).ok()?;

    // npm v7+ format
    if let Some(packages) = parsed.get("packages") {
        let key = format!("node_modules/{package_name}");
        if let Some(pkg) = packages.get(&key) {
            if let Some(v) = pkg.get("version").and_then(|v| v.as_str()) {
                return Some(v.to_string());
            }
        }
    }

    // npm v6 format
    if let Some(deps) = parsed.get("dependencies") {
        if let Some(dep) = deps.get(package_name) {
            if let Some(v) = dep.get("version").and_then(|v| v.as_str()) {
                return Some(v.to_string());
            }
        }
    }

    None
}

fn version_from_pnpm_lock(package_name: &str, cwd: &Path) -> Option<String> {
    let path = cwd.join("pnpm-lock.yaml");
    let content = fs::read_to_string(path).ok()?;
    pnpm::parse_pnpm_lock(&content, package_name)
}

fn version_from_yarn_lock(package_name: &str, cwd: &Path) -> Option<String> {
    let path = cwd.join("yarn.lock");
    let content = fs::read_to_string(path).ok()?;
    yarn::parse_yarn_lock(&content, package_name)
}

/// Best-guess fallback: strips range prefixes (^, ~, >=) from package.json
/// dependency specs. The result may not match an actual published version
/// (e.g. ^1.0.0 → 1.0.0 when 1.5.3 is installed), but higher-priority
/// sources (node_modules, lockfiles) are checked first.
fn version_from_package_json(package_name: &str, cwd: &Path) -> Option<String> {
    let path = cwd.join("package.json");
    let content = fs::read_to_string(path).ok()?;
    parse_package_json_version(&content, package_name)
}

/// Extract `package_name`'s version from a parsed package.json.
///
/// Skips entries that aren't real registry versions (e.g. `workspace:*`,
/// `link:../pkg`, `file:./tarball.tgz`, `git+https://...`) so the caller
/// isn't handed a string that can't be resolved against npm.
fn parse_package_json_version(content: &str, package_name: &str) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(content).ok()?;

    for field in &["dependencies", "devDependencies", "peerDependencies"] {
        if let Some(deps) = parsed.get(field) {
            if let Some(v) = deps.get(package_name).and_then(|v| v.as_str()) {
                let stripped = strip_version_prefix(v);
                if is_registry_version(&stripped) {
                    return Some(stripped);
                }
            }
        }
    }

    None
}

/// Detect the installed version of an npm package from lockfiles and node_modules.
/// Priority: node_modules > package-lock.json > pnpm-lock.yaml > yarn.lock > package.json
pub fn detect_installed_version(package_name: &str, cwd: &Path) -> Option<String> {
    version_from_node_modules(package_name, cwd)
        .or_else(|| version_from_package_lock(package_name, cwd))
        .or_else(|| version_from_pnpm_lock(package_name, cwd))
        .or_else(|| version_from_yarn_lock(package_name, cwd))
        .or_else(|| version_from_package_json(package_name, cwd))
}

// ---------------------------------------------------------------------------
// Shared lockfile helpers
// ---------------------------------------------------------------------------

/// Strip a pnpm peer-dependency suffix like `(react@18.0.0)` from a version
/// string, so `18.2.0(react@17.0.0)` becomes `18.2.0`. Cuts at the first `(`
/// so nested peer suffixes like `18.2.0(a@1)(b@2(c@3))` also collapse
/// cleanly.
fn strip_peer_suffix(v: &str) -> &str {
    match v.find('(') {
        Some(i) => v[..i].trim_end(),
        None => v.trim_end(),
    }
}

/// Strip a YAML-style inline comment. Only strips when `#` is preceded by
/// whitespace, so URL fragments like `github:foo/bar#branch` pass through
/// intact.
fn strip_inline_comment(s: &str) -> &str {
    match s.find(" #") {
        Some(i) => s[..i].trim_end(),
        None => s,
    }
}

/// Strip any mix of surrounding single/double quotes from a trimmed string.
fn trim_quotes(s: &str) -> &str {
    s.trim_matches(|c: char| c == '"' || c == '\'')
}

/// Normalise a raw YAML value: trim whitespace, strip an inline comment, and
/// strip surrounding quotes. Does NOT strip peer-dep suffixes — callers do
/// that when appropriate.
fn clean_value(s: &str) -> &str {
    let s = s.trim();
    let s = strip_inline_comment(s);
    trim_quotes(s)
}

/// Split a `<pkg>@<rest>` spec into `(name, rest)`, treating scoped names
/// (`@scope/pkg`) correctly. Returns `None` if there's no `@` separator.
fn split_pkg_spec(spec: &str) -> Option<(&str, &str)> {
    let at_pos = if let Some(rest) = spec.strip_prefix('@') {
        rest.find('@').map(|i| i + 1)?
    } else {
        spec.find('@')?
    };
    Some((&spec[..at_pos], &spec[at_pos + 1..]))
}

/// Return `true` if `v` looks like a version we can resolve against a public
/// registry. Lockfiles (and package.json) can legitimately contain
/// workspace/link/file/git/URL protocol strings — for example a pnpm importer
/// may pin a sibling workspace package with `version: link:../pkg`, and a
/// yarn Berry workspace root has `version: 0.0.0-use.local`. Returning any
/// of those from `detect_installed_version` would make the caller try to
/// fetch `<pkg>@link:../pkg` from npm, which fails with a confusing error.
///
/// Real npm versions never contain `:`, so treating a colon as disqualifying
/// catches every known protocol prefix (`link:`, `file:`, `workspace:`,
/// `portal:`, `git:`, `git+ssh://`, `github:`, `http:`, `https:`, `npm:`,
/// etc.) without having to enumerate them.
fn is_registry_version(v: &str) -> bool {
    !v.is_empty() && v != "0.0.0-use.local" && !v.contains(':')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strip_version_prefix() {
        assert_eq!(strip_version_prefix("^1.0.0"), "1.0.0");
        assert_eq!(strip_version_prefix("~2.3.4"), "2.3.4");
        assert_eq!(strip_version_prefix(">=3.0.0"), "3.0.0");
        assert_eq!(strip_version_prefix("1.0.0"), "1.0.0");
    }

    #[test]
    fn test_split_pkg_spec_plain() {
        assert_eq!(split_pkg_spec("zod@3.22.0"), Some(("zod", "3.22.0")));
    }

    #[test]
    fn test_split_pkg_spec_scoped() {
        assert_eq!(
            split_pkg_spec("@scope/pkg@1.2.3"),
            Some(("@scope/pkg", "1.2.3"))
        );
    }

    #[test]
    fn test_split_pkg_spec_npm_protocol() {
        assert_eq!(
            split_pkg_spec("zod@npm:^3.22.0"),
            Some(("zod", "npm:^3.22.0"))
        );
    }

    #[test]
    fn test_split_pkg_spec_no_separator() {
        assert_eq!(split_pkg_spec("zod"), None);
        assert_eq!(split_pkg_spec("@scope/pkg"), None);
    }

    #[test]
    fn test_strip_peer_suffix() {
        assert_eq!(strip_peer_suffix("18.0.0"), "18.0.0");
        assert_eq!(strip_peer_suffix("18.0.0(react@18.0.0)"), "18.0.0");
        assert_eq!(strip_peer_suffix("15.5.15(a@1)(b@2(c@3))"), "15.5.15");
        assert_eq!(strip_peer_suffix("3.22.0  "), "3.22.0");
    }

    #[test]
    fn test_strip_inline_comment() {
        assert_eq!(strip_inline_comment("1.2.3"), "1.2.3");
        assert_eq!(strip_inline_comment("1.2.3 # comment"), "1.2.3");
        assert_eq!(strip_inline_comment("1.2.3  # trailing"), "1.2.3");
        // URL fragment (no space before #) must pass through.
        assert_eq!(
            strip_inline_comment("github:foo/bar#branch"),
            "github:foo/bar#branch"
        );
    }

    #[test]
    fn test_clean_value() {
        assert_eq!(clean_value("  \"1.2.3\"  "), "1.2.3");
        assert_eq!(clean_value("  1.2.3 # comment"), "1.2.3");
        assert_eq!(clean_value("  '1.2.3' # comment"), "1.2.3");
    }

    #[test]
    fn test_is_registry_version() {
        assert!(is_registry_version("1.2.3"));
        assert!(is_registry_version("1.0.0-beta.1"));
        assert!(is_registry_version("1.0.0-rc.1+build.5114f85"));
        assert!(!is_registry_version(""));
        assert!(!is_registry_version("0.0.0-use.local"));
        assert!(!is_registry_version("link:../pkg"));
        assert!(!is_registry_version("file:./tarball.tgz"));
        assert!(!is_registry_version("workspace:*"));
        assert!(!is_registry_version("workspace:^1.0.0"));
        assert!(!is_registry_version("portal:../pkg"));
        assert!(!is_registry_version("github:owner/repo"));
        assert!(!is_registry_version("git+https://example.com/repo.git"));
        assert!(!is_registry_version("npm:other-pkg@^1"));
    }

    // ---- package.json fallback ----

    #[test]
    fn package_json_strips_range_prefix() {
        let json = r#"{"dependencies":{"zod":"^3.22.0"}}"#;
        assert_eq!(
            parse_package_json_version(json, "zod"),
            Some("3.22.0".into())
        );
    }

    #[test]
    fn package_json_reads_dev_and_peer() {
        let json = r#"{
            "devDependencies":{"typescript":"~5.3.0"},
            "peerDependencies":{"react":">=18.0.0"}
        }"#;
        assert_eq!(
            parse_package_json_version(json, "typescript"),
            Some("5.3.0".into())
        );
        assert_eq!(
            parse_package_json_version(json, "react"),
            Some("18.0.0".into())
        );
    }

    #[test]
    fn package_json_skips_workspace_protocol() {
        let json = r#"{"dependencies":{"my-lib":"workspace:*"}}"#;
        assert_eq!(parse_package_json_version(json, "my-lib"), None);
    }

    #[test]
    fn package_json_skips_link_and_file_protocols() {
        let json = r#"{
            "dependencies":{
                "linked":"link:../linked",
                "tarball":"file:./pkg.tgz"
            }
        }"#;
        assert_eq!(parse_package_json_version(json, "linked"), None);
        assert_eq!(parse_package_json_version(json, "tarball"), None);
    }

    #[test]
    fn package_json_skips_git_and_github_protocols() {
        let json = r#"{
            "dependencies":{
                "from-github":"github:owner/repo#v1.0.0",
                "from-git":"git+https://example.com/repo.git"
            }
        }"#;
        assert_eq!(parse_package_json_version(json, "from-github"), None);
        assert_eq!(parse_package_json_version(json, "from-git"), None);
    }

    #[test]
    fn package_json_absent_returns_none() {
        let json = r#"{"dependencies":{"zod":"^3.22.0"}}"#;
        assert_eq!(parse_package_json_version(json, "not-there"), None);
    }

    #[test]
    fn package_json_invalid_json_returns_none() {
        assert_eq!(parse_package_json_version("not json", "zod"), None);
    }
}

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Deserialize;

use crate::core::error::{Error, Result};

use super::{Registry, ResolvedPackage};

static RE_SCOPED_PKG: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^(@[^/]+/[^@]+)(?:@(.+))?$").unwrap());

const NPM_REGISTRY: &str = "https://registry.npmjs.org";

/// npm's `repository` field accepts either a string shorthand
/// (`"github:user/repo"`, `"user/repo"`, or a git URL) or an object with
/// `url`/`directory` keys.
#[derive(Deserialize)]
#[serde(untagged)]
enum NpmRepository {
    Url(String),
    Object {
        url: Option<String>,
        directory: Option<String>,
    },
}

impl NpmRepository {
    fn url(&self) -> Option<&str> {
        match self {
            NpmRepository::Url(u) => Some(u),
            NpmRepository::Object { url, .. } => url.as_deref(),
        }
    }

    fn directory(&self) -> Option<&str> {
        match self {
            NpmRepository::Url(_) => None,
            NpmRepository::Object { directory, .. } => directory.as_deref(),
        }
    }
}

#[derive(Deserialize)]
struct NpmVersionInfo {
    repository: Option<NpmRepository>,
}

#[derive(Deserialize)]
struct NpmResponse {
    #[serde(rename = "dist-tags")]
    dist_tags: HashMap<String, String>,
    versions: HashMap<String, NpmVersionInfo>,
    repository: Option<NpmRepository>,
}

pub fn parse_npm_spec(spec: &str) -> (String, Option<String>) {
    if spec.starts_with('@') {
        if let Some(caps) = RE_SCOPED_PKG.captures(spec) {
            let name = caps[1].to_string();
            let version = caps.get(2).map(|m| m.as_str().to_string());
            return (name, version);
        }
    }

    // Regular packages: zod@3.22.0
    if let Some(at_idx) = spec.rfind('@') {
        if at_idx > 0 {
            return (
                spec[..at_idx].to_string(),
                Some(spec[at_idx + 1..].to_string()),
            );
        }
    }

    (spec.to_string(), None)
}

fn npm_registry_url(name: &str) -> String {
    let encoded = urlencoding::encode(name);
    format!("{NPM_REGISTRY}/{encoded}")
}

fn fetch_npm_info(name: &str) -> Result<NpmResponse> {
    let url = npm_registry_url(name);

    let client = super::http_client();
    let resp = client
        .get(&url)
        .header("Accept", "application/json")
        .send()?;

    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(Error::PackageNotFound {
            name: name.to_string(),
            registry: "npm".to_string(),
        });
    }
    if !resp.status().is_success() {
        return Err(Error::HttpStatus {
            context: "package info".to_string(),
            status: resp.status().to_string(),
        });
    }

    Ok(resp.json()?)
}

/// `owner/repo` with no scheme or host is npm's GitHub shorthand.
fn is_owner_repo_shorthand(s: &str) -> bool {
    !s.contains("://") && !s.contains('@') && s.split('/').count() == 2
}

fn normalize_repo_url(raw: &str) -> String {
    let trimmed = raw.trim();

    // scp-like SSH syntax: git@host:owner/repo[.git]
    let owned;
    let s = if let Some(rest) = trimmed.strip_prefix("git@") {
        owned = match rest.split_once(':') {
            Some((host, path)) => format!("https://{host}/{path}"),
            None => trimmed.to_string(),
        };
        owned.as_str()
    } else {
        trimmed
    };

    let mut url = s
        .trim_start_matches("git+")
        .replace("git://", "https://")
        .replace("ssh://git@", "https://")
        .trim_end_matches(".git")
        .to_string();

    // `ssh://git@host:owner/repo` still has a colon after the scheme swap.
    for host in ["github.com", "gitlab.com", "bitbucket.org"] {
        url = url.replace(&format!("https://{host}:"), &format!("https://{host}/"));
    }

    let url = if let Some(suffix) = url.strip_prefix("github:") {
        format!("https://github.com/{suffix}")
    } else if let Some(suffix) = url.strip_prefix("gitlab:") {
        format!("https://gitlab.com/{suffix}")
    } else if let Some(suffix) = url.strip_prefix("bitbucket:") {
        format!("https://bitbucket.org/{suffix}")
    } else if is_owner_repo_shorthand(&url) {
        format!("https://github.com/{url}")
    } else {
        url
    };

    url
}

fn extract_repo_url(
    top_repo: Option<&NpmRepository>,
    version_repo: Option<&NpmRepository>,
) -> Option<(String, Option<String>)> {
    let repo = version_repo.or(top_repo)?;
    let raw = repo.url()?;

    Some((
        normalize_repo_url(raw),
        repo.directory().map(|d| d.to_string()),
    ))
}

pub fn resolve_npm_package(name: &str, version: Option<&str>) -> Result<ResolvedPackage> {
    let info = fetch_npm_info(name)?;

    let resolved_version = match version {
        Some(v) => v.to_string(),
        None => info
            .dist_tags
            .get("latest")
            .ok_or_else(|| {
                Error::VersionNotFound(format!("No latest version found for \"{name}\""))
            })?
            .clone(),
    };

    if !info.versions.contains_key(&resolved_version) {
        let mut sorted_versions: Vec<&String> = info.versions.keys().collect();
        sorted_versions.sort();
        let tail: Vec<&str> = sorted_versions
            .iter()
            .rev()
            .take(5)
            .map(|v| v.as_str())
            .collect();
        let versions_str = tail.into_iter().rev().collect::<Vec<_>>().join(", ");
        return Err(Error::VersionNotFound(format!(
            "Version \"{resolved_version}\" not found for \"{name}\". Recent versions: {versions_str}"
        )));
    }

    let version_info = info.versions.get(&resolved_version);
    let (repo_url, repo_directory) = extract_repo_url(
        info.repository.as_ref(),
        version_info.and_then(|v| v.repository.as_ref()),
    )
    .ok_or_else(|| {
        Error::NoRepoUrl(format!(
            "No repository URL found for \"{name}@{resolved_version}\". \
             This package may not have its source published."
        ))
    })?;

    let git_tag = format!("v{resolved_version}");

    Ok(ResolvedPackage {
        registry: Registry::Npm,
        name: name.to_string(),
        version: resolved_version,
        repo_url,
        repo_directory,
        git_tag,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_npm_spec_simple() {
        let (name, version) = parse_npm_spec("zod");
        assert_eq!(name, "zod");
        assert_eq!(version, None);
    }

    #[test]
    fn test_parse_npm_spec_with_version() {
        let (name, version) = parse_npm_spec("zod@3.22.0");
        assert_eq!(name, "zod");
        assert_eq!(version, Some("3.22.0".into()));
    }

    #[test]
    fn test_parse_npm_spec_scoped() {
        let (name, version) = parse_npm_spec("@babel/core@7.0.0");
        assert_eq!(name, "@babel/core");
        assert_eq!(version, Some("7.0.0".into()));
    }

    #[test]
    fn test_parse_npm_spec_scoped_no_version() {
        let (name, version) = parse_npm_spec("@babel/core");
        assert_eq!(name, "@babel/core");
        assert_eq!(version, None);
    }

    #[test]
    fn test_npm_registry_url_unscoped() {
        let url = npm_registry_url("zod");
        assert_eq!(url, "https://registry.npmjs.org/zod");
    }

    #[test]
    fn test_npm_registry_url_scoped() {
        let url = npm_registry_url("@babel/core");
        assert_eq!(url, "https://registry.npmjs.org/%40babel%2Fcore");
    }

    #[test]
    fn test_repository_string_shorthand_deserializes() {
        let repo: NpmRepository = serde_json::from_str("\"github:user/repo\"").unwrap();
        assert_eq!(repo.url(), Some("github:user/repo"));
        assert_eq!(repo.directory(), None);
    }

    #[test]
    fn test_repository_object_still_deserializes() {
        let json = r#"{"type":"git","url":"https://github.com/u/r.git","directory":"packages/r"}"#;
        let repo: NpmRepository = serde_json::from_str(json).unwrap();
        assert_eq!(repo.url(), Some("https://github.com/u/r.git"));
        assert_eq!(repo.directory(), Some("packages/r"));
    }

    #[test]
    fn test_normalize_repo_url_github_shorthand() {
        assert_eq!(
            normalize_repo_url("github:user/repo"),
            "https://github.com/user/repo"
        );
    }

    #[test]
    fn test_normalize_repo_url_gitlab_shorthand() {
        assert_eq!(
            normalize_repo_url("gitlab:user/repo"),
            "https://gitlab.com/user/repo"
        );
    }

    #[test]
    fn test_normalize_repo_url_bitbucket_shorthand() {
        assert_eq!(
            normalize_repo_url("bitbucket:user/repo"),
            "https://bitbucket.org/user/repo"
        );
    }

    #[test]
    fn test_normalize_repo_url_owner_repo_implies_github() {
        assert_eq!(
            normalize_repo_url("user/repo"),
            "https://github.com/user/repo"
        );
    }

    #[test]
    fn test_normalize_repo_url_https() {
        assert_eq!(
            normalize_repo_url("https://github.com/user/repo.git"),
            "https://github.com/user/repo"
        );
    }

    #[test]
    fn test_normalize_repo_url_git_plus_https() {
        assert_eq!(
            normalize_repo_url("git+https://github.com/user/repo.git"),
            "https://github.com/user/repo"
        );
    }

    #[test]
    fn test_normalize_repo_url_ssh_scheme() {
        assert_eq!(
            normalize_repo_url("git+ssh://git@github.com/user/repo.git"),
            "https://github.com/user/repo"
        );
        assert_eq!(
            normalize_repo_url("ssh://git@github.com/user/repo.git"),
            "https://github.com/user/repo"
        );
    }

    #[test]
    fn test_normalize_repo_url_scp_like() {
        assert_eq!(
            normalize_repo_url("git@github.com:user/repo.git"),
            "https://github.com/user/repo"
        );
        assert_eq!(
            normalize_repo_url("git@gitlab.com:user/repo.git"),
            "https://gitlab.com/user/repo"
        );
    }

    #[test]
    fn test_extract_repo_url_string_shorthand() {
        let repo = NpmRepository::Url("github:user/repo".to_string());
        assert_eq!(
            extract_repo_url(None, Some(&repo)),
            Some(("https://github.com/user/repo".to_string(), None))
        );
    }

    #[test]
    fn test_extract_repo_url_object_with_directory() {
        let repo = NpmRepository::Object {
            url: Some("https://github.com/user/repo.git".to_string()),
            directory: Some("packages/repo".to_string()),
        };
        assert_eq!(
            extract_repo_url(None, Some(&repo)),
            Some((
                "https://github.com/user/repo".to_string(),
                Some("packages/repo".to_string())
            ))
        );
    }

    #[test]
    fn test_extract_repo_url_version_overrides_top_level() {
        let top = NpmRepository::Url("github:top/repo".to_string());
        let ver = NpmRepository::Url("github:ver/repo".to_string());
        assert_eq!(
            extract_repo_url(Some(&top), Some(&ver)),
            Some(("https://github.com/ver/repo".to_string(), None))
        );
    }
}

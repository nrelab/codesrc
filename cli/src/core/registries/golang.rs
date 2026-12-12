use serde::Deserialize;

use crate::core::error::{Error, Result};

use super::{normalize_repo_url, Registry, ResolvedPackage};

const GO_PROXY: &str = "https://proxy.golang.org";

#[derive(Deserialize)]
struct GoVersionInfo {
    #[serde(rename = "Version")]
    version: String,
}

#[derive(Deserialize)]
struct GoLatestInfo {
    #[serde(rename = "Version")]
    version: String,
}

pub fn parse_go_spec(spec: &str) -> (String, Option<String>) {
    if let Some(at_idx) = spec.rfind('@') {
        if at_idx > 0 {
            return (
                spec[..at_idx].trim().to_string(),
                Some(spec[at_idx + 1..].trim().to_string()),
            );
        }
    }
    (spec.trim().to_string(), None)
}

/// Go module versions canonically start with `v` (`v1.2.3`). Accept specs
/// with or without it and always query the proxy with the `v` form.
fn canonical_version(v: &str) -> String {
    if v.starts_with('v') {
        v.to_string()
    } else {
        format!("v{v}")
    }
}

/// Version stored in the cache index and used for clone tags — bare
/// semver like the other registries (`1.2.3`, not `v1.2.3`).
fn display_version(canonical: &str) -> String {
    canonical.strip_prefix('v').unwrap_or(canonical).to_string()
}

fn fetch_go_version(module: &str, version: Option<&str>) -> Result<String> {
    let client = super::http_client();

    let (url, context) = match version {
        Some(v) => (format!("{GO_PROXY}/{module}/@v/{v}.info"), "module version"),
        None => (format!("{GO_PROXY}/{module}/@latest"), "module info"),
    };

    let resp = client
        .get(&url)
        .header("Accept", "application/json")
        .send()?;

    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(match version {
            Some(v) => {
                Error::VersionNotFound(format!("Version \"{v}\" not found for module \"{module}\""))
            }
            None => Error::PackageNotFound {
                name: module.to_string(),
                registry: "Go modules".to_string(),
            },
        });
    }
    if !resp.status().is_success() {
        return Err(Error::HttpStatus {
            context: context.to_string(),
            status: resp.status().to_string(),
        });
    }

    if version.is_some() {
        let info: GoVersionInfo = resp.json()?;
        Ok(info.version)
    } else {
        let info: GoLatestInfo = resp.json()?;
        Ok(info.version)
    }
}

const STATIC_GO_HOSTS: &[&str] = &["github.com", "gitlab.com", "bitbucket.org"];

/// Repo URL + optional in-repo directory for a Go module path.
///
/// Known forge hosts follow the static `host/owner/repo[/sub/dir][/vN]`
/// pattern. Everything else goes through `?go-get=1` vanity discovery,
/// which returns a `<meta name="go-import">` tag declaring the repo.
fn resolve_repo_url(module: &str) -> Result<(String, Option<String>)> {
    for host in STATIC_GO_HOSTS {
        let prefix = format!("{host}/");
        if let Some(rest) = module.strip_prefix(&prefix) {
            let mut segs = rest.split('/');
            let (Some(owner), Some(repo)) = (segs.next(), segs.next()) else {
                break;
            };
            if owner.is_empty() || repo.is_empty() {
                break;
            }

            // Drop a leading `/vN` major-version suffix, then whatever
            // remains is a subdirectory inside the repo.
            let mut dir_segs: Vec<&str> = segs.collect();
            if dir_segs.first().is_some_and(|s| {
                s.starts_with('v') && s[1..].chars().all(|c| c.is_ascii_digit()) && s.len() > 1
            }) {
                dir_segs.remove(0);
            }
            let directory = if dir_segs.is_empty() {
                None
            } else {
                Some(dir_segs.join("/"))
            };

            return Ok((format!("https://{host}/{owner}/{repo}"), directory));
        }
    }

    vanity_repo_url(module)
}

/// Fetch `https://<module>?go-get=1` and parse the `go-import` meta tag:
/// `<meta name="go-import" content="prefix vcs repo-url">`.
fn vanity_repo_url(module: &str) -> Result<(String, Option<String>)> {
    let url = format!("https://{module}?go-get=1");
    let client = super::http_client();
    let resp = client.get(&url).header("Accept", "text/html").send()?;

    if !resp.status().is_success() {
        return Err(Error::NoRepoUrl(format!(
            "No repository URL found for module \"{module}\". \
             The module may not have its source published."
        )));
    }

    let body = resp.text()?;
    let prefix = extract_go_import(&body).ok_or_else(|| {
        Error::NoRepoUrl(format!(
            "No go-import metadata found for module \"{module}\". \
             The module may not have its source published."
        ))
    })?;

    let (import_prefix, repo) = prefix;
    if !module.starts_with(&import_prefix) {
        return Err(Error::NoRepoUrl(format!(
            "go-import prefix \"{import_prefix}\" does not match module \"{module}\""
        )));
    }

    let remainder = module[import_prefix.len()..].trim_start_matches('/');
    let directory = if remainder.is_empty() {
        None
    } else {
        Some(remainder.to_string())
    };

    Ok((normalize_repo_url(&repo), directory))
}

/// Parse the first `<meta name="go-import" content="...">` tag. Returns
/// `(prefix, repo_url)` — the vcs field is always `git` for our purposes.
fn extract_go_import(html: &str) -> Option<(String, String)> {
    let marker = "go-import";
    let mut search_from = 0;

    while let Some(pos) = html[search_from..].find(marker) {
        let tag_start = search_from + pos;
        // Find the enclosing <meta ...> tag bounds.
        let tag_end = html[tag_start..].find('>')? + tag_start;
        let tag = &html[tag_start..=tag_end];
        search_from = tag_end + 1;

        let Some(content_pos) = tag.find("content=\"") else {
            continue;
        };
        let content_start = content_pos + "content=\"".len();
        let Some(content_end_rel) = tag[content_start..].find('"') else {
            continue;
        };
        let content = &tag[content_start..content_start + content_end_rel];

        // content = "<prefix> <vcs> <repo-url>"
        let mut parts = content.split_whitespace();
        let (Some(p), Some(_vcs), Some(repo)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        return Some((p.to_string(), repo.to_string()));
    }

    None
}

pub fn resolve_go_package(name: &str, version: Option<&str>) -> Result<ResolvedPackage> {
    let module = name.trim();

    // @latest or @v{version}.info — both return the canonical `vX.Y.Z` form.
    let requested = version.map(canonical_version);
    let canonical = fetch_go_version(module, requested.as_deref())?;

    let (repo_url, repo_directory) = resolve_repo_url(module)?;
    let version = display_version(&canonical);

    Ok(ResolvedPackage {
        registry: Registry::Go,
        name: module.to_string(),
        version,
        repo_url,
        repo_directory,
        git_tag: canonical,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_go_spec_simple() {
        let (name, version) = parse_go_spec("github.com/spf13/cobra");
        assert_eq!(name, "github.com/spf13/cobra");
        assert_eq!(version, None);
    }

    #[test]
    fn test_parse_go_spec_with_version() {
        let (name, version) = parse_go_spec("github.com/spf13/cobra@v1.8.0");
        assert_eq!(name, "github.com/spf13/cobra");
        assert_eq!(version, Some("v1.8.0".into()));
    }

    #[test]
    fn test_canonical_version() {
        assert_eq!(canonical_version("1.2.3"), "v1.2.3");
        assert_eq!(canonical_version("v1.2.3"), "v1.2.3");
        assert_eq!(
            canonical_version("v0.0.0-20240101000000-abcdef123456"),
            "v0.0.0-20240101000000-abcdef123456"
        );
    }

    #[test]
    fn test_display_version() {
        assert_eq!(display_version("v1.2.3"), "1.2.3");
        assert_eq!(display_version("1.2.3"), "1.2.3");
        assert_eq!(display_version("v2.0.0+incompatible"), "2.0.0+incompatible");
    }

    #[test]
    fn test_resolve_repo_url_github_simple() {
        assert_eq!(
            resolve_repo_url("github.com/spf13/cobra").unwrap(),
            ("https://github.com/spf13/cobra".to_string(), None)
        );
    }

    #[test]
    fn test_resolve_repo_url_github_subdir() {
        assert_eq!(
            resolve_repo_url("github.com/go-chi/chi/v5/middleware").unwrap(),
            (
                "https://github.com/go-chi/chi".to_string(),
                Some("middleware".to_string())
            )
        );
    }

    #[test]
    fn test_resolve_repo_url_github_major_suffix() {
        assert_eq!(
            resolve_repo_url("github.com/go-chi/chi/v5").unwrap(),
            ("https://github.com/go-chi/chi".to_string(), None)
        );
    }

    #[test]
    fn test_resolve_repo_url_gitlab() {
        assert_eq!(
            resolve_repo_url("gitlab.com/gitlab-org/gitlab-runner").unwrap(),
            (
                "https://gitlab.com/gitlab-org/gitlab-runner".to_string(),
                None
            )
        );
    }

    #[test]
    fn test_extract_go_import() {
        let html = r#"<html><head>
<meta name="go-import" content="go.uber.org/zap git https://github.com/uber-go/zap">
</head></html>"#;
        assert_eq!(
            extract_go_import(html),
            Some((
                "go.uber.org/zap".to_string(),
                "https://github.com/uber-go/zap".to_string()
            ))
        );
    }

    #[test]
    fn test_extract_go_import_picks_matching_first() {
        let html =
            r#"<meta name="go-import" content="example.com/mod git https://example.com/repo.git">"#;
        assert_eq!(
            extract_go_import(html),
            Some((
                "example.com/mod".to_string(),
                "https://example.com/repo.git".to_string()
            ))
        );
    }

    #[test]
    fn test_extract_go_import_none() {
        assert_eq!(extract_go_import("<html>no meta</html>"), None);
    }
}

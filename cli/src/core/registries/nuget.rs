use std::sync::LazyLock;

use serde::Deserialize;

use crate::core::error::{Error, Result};

use super::{is_git_repo_url, normalize_repo_url, Registry, ResolvedPackage};

const NUGET_API: &str = "https://api.nuget.org/v3-flatcontainer";

static RE_REPO_URL: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"<repository\b[^>]*\burl\s*=\s*["']([^"']+)"#).unwrap());
static RE_PROJECT_URL: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"<projectUrl>\s*([^<]+?)\s*</projectUrl>").unwrap());

#[derive(Deserialize)]
struct NuGetIndex {
    versions: Vec<String>,
}

pub fn parse_nuget_spec(spec: &str) -> (String, Option<String>) {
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

/// NuGet package IDs are case-insensitive; the flat container API requires
/// the lowercase form in URLs.
fn nuget_id(name: &str) -> String {
    name.trim().to_lowercase()
}

fn fetch_index(id: &str) -> Result<NuGetIndex> {
    let url = format!("{NUGET_API}/{id}/index.json");

    let client = super::http_client();
    let resp = client
        .get(&url)
        .header("Accept", "application/json")
        .send()?;

    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(Error::PackageNotFound {
            name: id.to_string(),
            registry: "NuGet".to_string(),
        });
    }
    if !resp.status().is_success() {
        return Err(Error::HttpStatus {
            context: "package versions".to_string(),
            status: resp.status().to_string(),
        });
    }

    Ok(resp.json()?)
}

fn fetch_nuspec(id: &str, version: &str) -> Result<String> {
    let url = format!("{NUGET_API}/{id}/{version}/{id}.nuspec");

    let client = super::http_client();
    let resp = client.get(&url).send()?;

    if !resp.status().is_success() {
        return Err(Error::HttpStatus {
            context: "nuspec".to_string(),
            status: resp.status().to_string(),
        });
    }

    Ok(resp.text()?)
}

/// Normalise a repository URL from nuspec metadata: strip git transport
/// prefixes and `.git` suffixes, then canonicalise known forge paths.
fn clean_repo_url(raw: &str) -> String {
    let s = raw.trim();
    let owned;
    let s = if let Some(rest) = s.strip_prefix("git@") {
        owned = match rest.split_once(':') {
            Some((host, path)) => format!("https://{host}/{path}"),
            None => s.to_string(),
        };
        owned.as_str()
    } else {
        s
    };

    s.trim_start_matches("git+")
        .replace("git://", "https://")
        .replace("ssh://git@", "https://")
        .trim_end_matches(".git")
        .to_string()
}

fn extract_repo_url(nuspec: &str) -> Option<String> {
    if let Some(caps) = RE_REPO_URL.captures(nuspec) {
        let url = clean_repo_url(&caps[1]);
        if is_git_repo_url(&url) {
            return Some(normalize_repo_url(&url));
        }
    }

    if let Some(caps) = RE_PROJECT_URL.captures(nuspec) {
        let url = caps[1].trim();
        if is_git_repo_url(url) {
            return Some(normalize_repo_url(url));
        }
    }

    None
}

pub fn resolve_nuget_package(name: &str, version: Option<&str>) -> Result<ResolvedPackage> {
    let id = nuget_id(name);
    let index = fetch_index(&id)?;

    let resolved_version = match version {
        Some(v) => index
            .versions
            .iter()
            .find(|e| e.eq_ignore_ascii_case(v))
            .ok_or_else(|| {
                let recent: Vec<&str> = index
                    .versions
                    .iter()
                    .rev()
                    .take(5)
                    .map(|s| s.as_str())
                    .collect();
                Error::VersionNotFound(format!(
                    "Version \"{v}\" not found for package \"{name}\". Recent versions: {}",
                    recent.into_iter().rev().collect::<Vec<_>>().join(", ")
                ))
            })?
            .clone(),
        None => index
            .versions
            .iter()
            .rev()
            .find(|v| !v.contains('-'))
            .or_else(|| index.versions.last())
            .ok_or_else(|| {
                Error::VersionNotFound(format!("No versions found for package \"{name}\""))
            })?
            .clone(),
    };

    let nuspec = fetch_nuspec(&id, &resolved_version)?;
    let repo_url = extract_repo_url(&nuspec).ok_or_else(|| {
        Error::NoRepoUrl(format!(
            "No repository URL found for \"{name}@{resolved_version}\". \
             This package may not have its source published."
        ))
    })?;

    Ok(ResolvedPackage {
        registry: Registry::NuGet,
        name: id,
        version: resolved_version.clone(),
        repo_url,
        repo_directory: None,
        git_tag: resolved_version,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_nuget_spec_simple() {
        let (name, version) = parse_nuget_spec("Newtonsoft.Json");
        assert_eq!(name, "Newtonsoft.Json");
        assert_eq!(version, None);
    }

    #[test]
    fn test_parse_nuget_spec_with_version() {
        let (name, version) = parse_nuget_spec("Newtonsoft.Json@13.0.3");
        assert_eq!(name, "Newtonsoft.Json");
        assert_eq!(version, Some("13.0.3".into()));
    }

    #[test]
    fn test_nuget_id_lowercases() {
        assert_eq!(nuget_id("Newtonsoft.Json"), "newtonsoft.json");
    }

    #[test]
    fn test_clean_repo_url_strips_prefixes() {
        assert_eq!(
            clean_repo_url("git+https://github.com/u/r.git"),
            "https://github.com/u/r"
        );
        assert_eq!(
            clean_repo_url("git@github.com:u/r.git"),
            "https://github.com/u/r"
        );
        assert_eq!(
            clean_repo_url("git://github.com/u/r.git"),
            "https://github.com/u/r"
        );
    }

    #[test]
    fn test_extract_repo_url_repository_element() {
        let nuspec = r#"<metadata><repository type="git" url="https://github.com/u/r" commit="abc"/></metadata>"#;
        assert_eq!(
            extract_repo_url(nuspec),
            Some("https://github.com/u/r".to_string())
        );
    }

    #[test]
    fn test_extract_repo_url_project_url_fallback() {
        let nuspec = r#"<metadata><projectUrl>https://github.com/u/r</projectUrl></metadata>"#;
        assert_eq!(
            extract_repo_url(nuspec),
            Some("https://github.com/u/r".to_string())
        );
    }

    #[test]
    fn test_extract_repo_url_ignores_non_git_project_url() {
        let nuspec = r#"<metadata><projectUrl>https://example.com/docs</projectUrl></metadata>"#;
        assert_eq!(extract_repo_url(nuspec), None);
    }

    #[test]
    fn test_extract_repo_url_none() {
        assert_eq!(extract_repo_url("<metadata></metadata>"), None);
    }
}

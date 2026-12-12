use std::collections::HashMap;

use serde::Deserialize;

use crate::core::error::{Error, Result};

use super::{is_git_repo_url, normalize_repo_url, Registry, ResolvedPackage};

const RUBYGEMS_API: &str = "https://rubygems.org/api/v1";

#[derive(Deserialize)]
struct RubygemsVersion {
    number: String,
    platform: Option<String>,
    prerelease: Option<bool>,
    metadata: Option<HashMap<String, String>>,
}

pub fn parse_rubygems_spec(spec: &str) -> (String, Option<String>) {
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

fn fetch_rubygems_versions(name: &str) -> Result<Vec<RubygemsVersion>> {
    let url = format!("{RUBYGEMS_API}/versions/{}.json", urlencoding::encode(name));

    let client = super::http_client();
    let resp = client
        .get(&url)
        .header("Accept", "application/json")
        .send()?;

    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(Error::PackageNotFound {
            name: name.to_string(),
            registry: "RubyGems".to_string(),
        });
    }
    if !resp.status().is_success() {
        return Err(Error::HttpStatus {
            context: "gem versions".to_string(),
            status: resp.status().to_string(),
        });
    }

    Ok(resp.json()?)
}

/// Platform-specific gems (e.g. `nokogiri (x86_64-linux)`) share the same
/// version number as the generic `ruby` platform build; prefer the generic
/// entry when both exist.
fn is_generic_platform(v: &RubygemsVersion) -> bool {
    v.platform.as_deref().is_none_or(|p| p == "ruby")
}

fn extract_repo_url(version: &RubygemsVersion) -> Option<String> {
    let metadata = version.metadata.as_ref()?;

    for key in ["source_code_uri", "homepage_uri"] {
        if let Some(url) = metadata.get(key) {
            if is_git_repo_url(url) {
                return Some(normalize_repo_url(url));
            }
        }
    }

    for url in metadata.values() {
        if is_git_repo_url(url) {
            return Some(normalize_repo_url(url));
        }
    }

    None
}

pub fn resolve_rubygems_package(name: &str, version: Option<&str>) -> Result<ResolvedPackage> {
    let versions = fetch_rubygems_versions(name)?;

    let resolved = match version {
        Some(v) => versions
            .iter()
            .find(|e| e.number == v && is_generic_platform(e))
            .or_else(|| versions.iter().find(|e| e.number == v))
            .ok_or_else(|| {
                let recent: Vec<&str> =
                    versions.iter().take(5).map(|e| e.number.as_str()).collect();
                Error::VersionNotFound(format!(
                    "Version \"{v}\" not found for gem \"{name}\". Recent versions: {}",
                    recent.join(", ")
                ))
            })?,
        None => versions
            .iter()
            .find(|e| is_generic_platform(e) && !e.prerelease.unwrap_or(false))
            .or_else(|| versions.iter().find(|e| !e.prerelease.unwrap_or(false)))
            .or_else(|| versions.first())
            .ok_or_else(|| {
                Error::VersionNotFound(format!("No versions found for gem \"{name}\""))
            })?,
    };

    let resolved_version = resolved.number.clone();

    let repo_url = extract_repo_url(resolved).ok_or_else(|| {
        Error::NoRepoUrl(format!(
            "No repository URL found for \"{name}@{resolved_version}\". \
             This gem may not have its source published."
        ))
    })?;

    Ok(ResolvedPackage {
        registry: Registry::RubyGems,
        name: name.to_string(),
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
    fn test_parse_rubygems_spec_simple() {
        let (name, version) = parse_rubygems_spec("rails");
        assert_eq!(name, "rails");
        assert_eq!(version, None);
    }

    #[test]
    fn test_parse_rubygems_spec_with_version() {
        let (name, version) = parse_rubygems_spec("rails@7.1.0");
        assert_eq!(name, "rails");
        assert_eq!(version, Some("7.1.0".into()));
    }

    #[test]
    fn test_parse_rubygems_spec_prerelease_version() {
        let (name, version) = parse_rubygems_spec("rack@3.2.0.beta1");
        assert_eq!(name, "rack");
        assert_eq!(version, Some("3.2.0.beta1".into()));
    }

    #[test]
    fn test_is_generic_platform() {
        let ruby = RubygemsVersion {
            number: "1.0.0".into(),
            platform: Some("ruby".into()),
            prerelease: None,
            metadata: None,
        };
        let native = RubygemsVersion {
            number: "1.0.0".into(),
            platform: Some("x86_64-linux".into()),
            prerelease: None,
            metadata: None,
        };
        let absent = RubygemsVersion {
            number: "1.0.0".into(),
            platform: None,
            prerelease: None,
            metadata: None,
        };
        assert!(is_generic_platform(&ruby));
        assert!(!is_generic_platform(&native));
        assert!(is_generic_platform(&absent));
    }

    #[test]
    fn test_extract_repo_url_source_code_uri() {
        let mut metadata = HashMap::new();
        metadata.insert(
            "source_code_uri".to_string(),
            "https://github.com/rack/rack".to_string(),
        );
        let v = RubygemsVersion {
            number: "3.2.9".into(),
            platform: Some("ruby".into()),
            prerelease: None,
            metadata: Some(metadata),
        };
        assert_eq!(
            extract_repo_url(&v),
            Some("https://github.com/rack/rack".to_string())
        );
    }

    #[test]
    fn test_extract_repo_url_falls_back_to_homepage() {
        let mut metadata = HashMap::new();
        metadata.insert(
            "homepage_uri".to_string(),
            "https://github.com/user/repo".to_string(),
        );
        let v = RubygemsVersion {
            number: "1.0.0".into(),
            platform: None,
            prerelease: None,
            metadata: Some(metadata),
        };
        assert_eq!(
            extract_repo_url(&v),
            Some("https://github.com/user/repo".to_string())
        );
    }

    #[test]
    fn test_extract_repo_url_scans_metadata_values() {
        let mut metadata = HashMap::new();
        metadata.insert("changelog_uri".to_string(), "https://example.com".into());
        metadata.insert(
            "bug_tracker_uri".to_string(),
            "https://github.com/user/repo/issues".to_string(),
        );
        let v = RubygemsVersion {
            number: "1.0.0".into(),
            platform: None,
            prerelease: None,
            metadata: Some(metadata),
        };
        // bug_tracker_uri points into the repo but isn't a repo root; only
        // git-repo-looking URLs are accepted, and this one is on github.com.
        assert!(extract_repo_url(&v).is_some());
    }

    #[test]
    fn test_extract_repo_url_none_without_metadata() {
        let v = RubygemsVersion {
            number: "1.0.0".into(),
            platform: None,
            prerelease: None,
            metadata: None,
        };
        assert_eq!(extract_repo_url(&v), None);
    }
}

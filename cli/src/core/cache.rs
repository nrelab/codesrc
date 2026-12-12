use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use super::error::{Error, Result};
use super::registries::Registry;

static RE_HTTPS_REPO: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"https?://([^/]+)/([^/]+)/([^/]+)").unwrap());
static RE_SSH_REPO: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"git@([^:]+):([^/]+)/(.+)").unwrap());

const CODESRC_DIR: &str = ".codesrc";
const REPOS_DIR: &str = "repos";
const SOURCES_FILE: &str = "sources.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackageEntry {
    pub name: String,
    pub version: String,
    pub registry: Registry,
    pub path: String,
    #[serde(rename = "fetchedAt")]
    pub fetched_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoEntry {
    pub name: String,
    pub version: String,
    pub path: String,
    #[serde(rename = "fetchedAt")]
    pub fetched_at: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SourcesIndex {
    #[serde(rename = "updatedAt", skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub packages: Option<Vec<PackageEntry>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repos: Option<Vec<RepoEntry>>,
}

pub fn get_codesrc_dir() -> Result<PathBuf> {
    if let Ok(home) = std::env::var("CODESRC_HOME") {
        return Ok(PathBuf::from(home));
    }
    dirs::home_dir()
        .map(|h| h.join(CODESRC_DIR))
        .ok_or(Error::HomeDirNotFound)
}

/// Initialize a project-local cache at `<base>/.codesrc`. Writes a
/// `.gitignore` that excludes all fetched sources from the parent
/// repository's git status. Returns the absolute cache directory.
pub fn init_local_cache(base: &Path) -> Result<PathBuf> {
    let dir = base.join(CODESRC_DIR);
    fs::create_dir_all(&dir)?;

    let gitignore = dir.join(".gitignore");
    if !gitignore.exists() {
        fs::write(&gitignore, "*\n")?;
    }

    Ok(std::path::absolute(&dir).unwrap_or(dir))
}

pub fn get_repos_dir() -> Result<PathBuf> {
    Ok(get_codesrc_dir()?.join(REPOS_DIR))
}

/// Extract host/owner/repo from a git URL.
pub fn parse_repo_url(url: &str) -> Option<(String, String, String)> {
    if let Some(caps) = RE_HTTPS_REPO.captures(url) {
        let repo = caps[3].trim_end_matches(".git").to_string();
        return Some((caps[1].to_string(), caps[2].to_string(), repo));
    }

    if let Some(caps) = RE_SSH_REPO.captures(url) {
        let repo = caps[3].trim_end_matches(".git").to_string();
        return Some((caps[1].to_string(), caps[2].to_string(), repo));
    }

    None
}

pub fn get_repo_display_name(repo_url: &str) -> Option<String> {
    parse_repo_url(repo_url).map(|(host, owner, repo)| format!("{host}/{owner}/{repo}"))
}

pub fn get_repo_path(display_name: &str, version: &str) -> Result<PathBuf> {
    Ok(get_repos_dir()?.join(display_name).join(version))
}

pub fn get_repo_relative_path(display_name: &str, version: &str) -> String {
    format!("{REPOS_DIR}/{display_name}/{version}")
}

pub fn get_absolute_path(relative_path: &str) -> Result<PathBuf> {
    Ok(get_codesrc_dir()?.join(relative_path))
}

pub fn read_sources() -> Result<SourcesIndex> {
    let path = get_codesrc_dir()?.join(SOURCES_FILE);
    if !path.exists() {
        return Ok(SourcesIndex::default());
    }
    match fs::read_to_string(&path) {
        Ok(content) => match serde_json::from_str(&content) {
            Ok(index) => Ok(index),
            Err(e) => {
                let bak = path.with_extension("json.bak");
                eprintln!(
                    "Warning: {} is corrupt ({}), backing up to {}",
                    path.display(),
                    e,
                    bak.display()
                );
                let _ = fs::copy(&path, &bak);
                Ok(SourcesIndex::default())
            }
        },
        Err(_) => Ok(SourcesIndex::default()),
    }
}

pub fn list_sources() -> Result<(Vec<PackageEntry>, Vec<RepoEntry>)> {
    let index = read_sources()?;
    Ok((
        index.packages.unwrap_or_default(),
        index.repos.unwrap_or_default(),
    ))
}

/// Atomic write: serializes to a temp file then renames, so concurrent
/// readers never see a partially-written sources.json.
pub fn write_sources(packages: Vec<PackageEntry>, repos: Vec<RepoEntry>) -> Result<()> {
    let dir = get_codesrc_dir()?;
    let path = dir.join(SOURCES_FILE);

    if packages.is_empty() && repos.is_empty() {
        if path.exists() {
            fs::remove_file(&path)?;
        }
        return Ok(());
    }

    fs::create_dir_all(&dir)?;

    let index = SourcesIndex {
        updated_at: Some(chrono::Utc::now().to_rfc3339()),
        packages: if packages.is_empty() {
            None
        } else {
            Some(packages)
        },
        repos: if repos.is_empty() { None } else { Some(repos) },
    };

    let json = serde_json::to_string_pretty(&index)?;
    let tmp = dir.join(".sources.json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

/// All cached entries for a package name + registry. Multiple versions of
/// the same package can be cached simultaneously.
pub fn get_package_entries(name: &str, registry: Registry) -> Result<Vec<PackageEntry>> {
    let (packages, _) = list_sources()?;
    Ok(packages
        .into_iter()
        .filter(|p| p.name == name && p.registry == registry)
        .collect())
}

/// All cached refs for a repo display name (`host/owner/repo`).
pub fn get_repo_entries(display_name: &str) -> Result<Vec<RepoEntry>> {
    let (_, repos) = list_sources()?;
    Ok(repos
        .into_iter()
        .filter(|r| r.name == display_name)
        .collect())
}

/// `repos/<host>/<owner>/<repo>/<version>` — the on-disk directory unique to
/// one cached version. Package paths may append a repo subdirectory beyond
/// this; everything deeper belongs to the same version.
pub fn extract_version_dir(full_path: &str) -> String {
    let parts: Vec<&str> = full_path.split('/').collect();
    if parts.len() >= 5 && parts[0] == "repos" {
        parts[..5].join("/")
    } else {
        full_path.to_string()
    }
}

/// Remove the on-disk files for a single cached package entry. Returns
/// `true` if a directory was removed. Skips deletion when another index
/// entry still points inside the same version directory (e.g. monorepo
/// packages sharing one clone).
pub fn remove_package_entry(entry: &PackageEntry) -> Result<bool> {
    let dir = extract_version_dir(&entry.path);

    let (packages, repos) = list_sources()?;
    let shared = packages
        .iter()
        .any(|p| p.path != entry.path && extract_version_dir(&p.path) == dir)
        || repos.iter().any(|r| extract_version_dir(&r.path) == dir);

    if shared {
        return Ok(false);
    }

    let full = get_codesrc_dir()?.join(&dir);
    if !full.exists() {
        return Ok(false);
    }
    fs::remove_dir_all(&full)?;
    cleanup_empty_parent_dirs(&dir)?;
    Ok(true)
}

pub fn remove_repo_source(display_name: &str, version: Option<&str>) -> Result<bool> {
    if let Some(ver) = version {
        let path = get_repo_path(display_name, ver)?;
        if !path.exists() {
            return Ok(false);
        }
        fs::remove_dir_all(&path)?;
        cleanup_empty_parent_dirs(&get_repo_relative_path(display_name, ver))?;
        Ok(true)
    } else {
        let repo_dir = get_repos_dir()?.join(display_name);
        if !repo_dir.exists() {
            return Ok(false);
        }
        fs::remove_dir_all(&repo_dir)?;
        cleanup_empty_parent_dirs(&format!("{REPOS_DIR}/{display_name}"))?;
        Ok(true)
    }
}

fn cleanup_empty_parent_dirs(relative_path: &str) -> Result<()> {
    let parts: Vec<&str> = relative_path.split('/').collect();
    if parts.len() < 2 {
        return Ok(());
    }

    let base = get_codesrc_dir()?;
    for i in (1..parts.len()).rev() {
        let dir = base.join(parts[..i].join("/"));
        if dir.exists() {
            if let Ok(entries) = fs::read_dir(&dir) {
                if entries.count() == 0 {
                    let _ = fs::remove_dir(&dir);
                } else {
                    break;
                }
            }
        }
    }
    Ok(())
}

pub fn cleanup_empty_dirs(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                cleanup_empty_dirs(&entry.path());
            }
        }
    }
    if let Ok(entries) = fs::read_dir(dir) {
        if entries.count() == 0 {
            let _ = fs::remove_dir(dir);
        }
    }
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn test_parse_repo_url_https() {
        let result = parse_repo_url("https://github.com/colinhacks/zod").unwrap();
        assert_eq!(
            result,
            ("github.com".into(), "colinhacks".into(), "zod".into())
        );
    }

    #[test]
    fn test_parse_repo_url_ssh() {
        let result = parse_repo_url("git@github.com:colinhacks/zod.git").unwrap();
        assert_eq!(
            result,
            ("github.com".into(), "colinhacks".into(), "zod".into())
        );
    }

    #[test]
    fn test_get_repo_display_name() {
        assert_eq!(
            get_repo_display_name("https://github.com/colinhacks/zod"),
            Some("github.com/colinhacks/zod".into())
        );
    }

    #[test]
    fn test_extract_version_dir() {
        assert_eq!(
            extract_version_dir("repos/github.com/owner/repo/1.0.0/packages/sub"),
            "repos/github.com/owner/repo/1.0.0".to_string()
        );
        assert_eq!(
            extract_version_dir("repos/github.com/owner/repo/1.0.0"),
            "repos/github.com/owner/repo/1.0.0".to_string()
        );
        assert_eq!(extract_version_dir("other"), "other".to_string());
    }

    #[test]
    fn test_read_sources_corrupt_json_creates_backup() {
        let _env_guard = ENV_LOCK.lock().unwrap();
        let tmp = std::env::temp_dir().join("codesrc_test_corrupt");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let sources_path = tmp.join(SOURCES_FILE);
        let backup_path = tmp.join("sources.json.bak");
        fs::write(&sources_path, "NOT VALID JSON {{{").unwrap();

        std::env::set_var("CODESRC_HOME", tmp.to_str().unwrap());
        let index = read_sources().unwrap();
        std::env::remove_var("CODESRC_HOME");

        assert!(index.packages.is_none());
        assert!(index.repos.is_none());
        assert!(backup_path.exists(), "backup file should be created");
        let bak_content = fs::read_to_string(&backup_path).unwrap();
        assert_eq!(bak_content, "NOT VALID JSON {{{");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_read_sources_valid_json() {
        let _env_guard = ENV_LOCK.lock().unwrap();
        let tmp = std::env::temp_dir().join("codesrc_test_valid");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let sources_path = tmp.join(SOURCES_FILE);
        fs::write(
            &sources_path,
            r#"{"updatedAt":"2024-01-01T00:00:00Z","packages":[{"name":"zod","version":"3.22.0","registry":"npm","path":"repos/github.com/colinhacks/zod/v3.22.0","fetchedAt":"2024-01-01T00:00:00Z"}]}"#,
        )
        .unwrap();

        std::env::set_var("CODESRC_HOME", tmp.to_str().unwrap());
        let index = read_sources().unwrap();
        std::env::remove_var("CODESRC_HOME");

        assert!(index.packages.is_some());
        assert_eq!(index.packages.unwrap().len(), 1);

        let _ = fs::remove_dir_all(&tmp);
    }
}

use crate::core::cache::{
    get_package_entries, list_sources, remove_package_entry, remove_repo_source, write_sources,
    PackageEntry,
};
use crate::core::error::{Error, Result};
use crate::core::registries::repo::{is_repo_spec, parse_repo_spec};
use crate::core::registries::{parse_package_spec, Registry};

const ALL_REGISTRIES: [Registry; 6] = [
    Registry::Npm,
    Registry::PyPI,
    Registry::Crates,
    Registry::RubyGems,
    Registry::Go,
    Registry::NuGet,
];

/// Find cached package entries matching `name` (and `version` when given).
/// The detected registry is searched first; other registries are only
/// consulted when nothing matched there.
fn find_package_entries(
    name: &str,
    registry: Registry,
    version: Option<&str>,
) -> Result<Vec<PackageEntry>> {
    let matches = |entries: Vec<PackageEntry>| -> Vec<PackageEntry> {
        entries
            .into_iter()
            .filter(|e| version.is_none_or(|v| e.version == v))
            .collect()
    };

    let found = matches(get_package_entries(name, registry)?);
    if !found.is_empty() {
        return Ok(found);
    }

    for reg in ALL_REGISTRIES {
        if reg == registry {
            continue;
        }
        let found = matches(get_package_entries(name, reg)?);
        if !found.is_empty() {
            return Ok(found);
        }
    }

    Ok(Vec::new())
}

pub fn run(items: &[String]) -> Result<()> {
    let mut removed = 0u32;
    let mut not_found = 0u32;
    let mut had_errors = false;

    let mut removed_packages: Vec<PackageEntry> = Vec::new();
    let mut removed_repos: Vec<(String, Option<String>)> = Vec::new();

    for item in items {
        let is_repo = is_repo_spec(item)
            || (item.contains('/') && !item.contains(':') && !item.starts_with('@'));

        if is_repo {
            let repo_spec = match parse_repo_spec(item) {
                Some(spec) => spec,
                None => {
                    println!("  ✗ Could not parse repo spec: {item}");
                    had_errors = true;
                    continue;
                }
            };
            let display_name = format!("{}/{}/{}", repo_spec.host, repo_spec.owner, repo_spec.repo);

            match remove_repo_source(&display_name, repo_spec.git_ref.as_deref()) {
                Ok(true) => {
                    println!("  ✓ Removed {display_name}");
                    removed += 1;
                    removed_repos.push((display_name, repo_spec.git_ref.clone()));
                }
                Ok(false) => {
                    println!("  ⚠ {item} not found");
                    not_found += 1;
                }
                Err(e) => {
                    println!("  ✗ Error removing {item}: {e}");
                    had_errors = true;
                }
            }
        } else {
            let spec = parse_package_spec(item);
            let matched = find_package_entries(&spec.name, spec.registry, spec.version.as_deref())?;

            if matched.is_empty() {
                println!("  ⚠ {} not found", spec.name);
                not_found += 1;
                continue;
            }

            for entry in &matched {
                match remove_package_entry(entry) {
                    Ok(repo_removed) => {
                        println!(
                            "  ✓ Removed {}@{} ({})",
                            entry.name, entry.version, entry.registry
                        );
                        if repo_removed {
                            println!("    → Also removed repo (no other packages use it)");
                        }
                        removed += 1;
                        removed_packages.push(entry.clone());
                    }
                    Err(e) => {
                        println!("  ✗ Error removing {}@{}: {e}", entry.name, entry.version);
                        had_errors = true;
                    }
                }
            }
        }
    }

    let nf_msg = if not_found > 0 {
        format!(", {not_found} not found")
    } else {
        String::new()
    };
    println!("\nRemoved {removed} source(s){nf_msg}");

    if removed > 0 {
        let (packages, repos) = list_sources()?;

        let remaining_packages: Vec<_> = packages
            .into_iter()
            .filter(|p| {
                !removed_packages
                    .iter()
                    .any(|r| p.name == r.name && p.registry == r.registry && p.version == r.version)
            })
            .collect();

        let remaining_repos: Vec<_> = repos
            .into_iter()
            .filter(|r| {
                !removed_repos.iter().any(|(name, version)| {
                    r.name == *name && version.as_deref().is_none_or(|v| r.version == v)
                })
            })
            .collect();

        write_sources(remaining_packages, remaining_repos)?;
    }

    if had_errors {
        return Err(Error::Other("Some items could not be removed".to_string()));
    }

    Ok(())
}

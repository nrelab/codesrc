use crate::core::cache::{get_absolute_path, list_sources};
use crate::core::error::Result;
use crate::core::registries::Registry;

pub fn run(json: bool, filter: Option<&str>, registry_filter: Option<&str>) -> Result<()> {
    let (packages, repos) = list_sources()?;
    let registry_filter = match registry_filter {
        Some(value) => Some(parse_registry_filter(value)?),
        None => None,
    };
    let filter = filter.map(str::to_lowercase);

    let packages: Vec<_> = packages
        .into_iter()
        .filter(|pkg| registry_filter.is_none_or(|registry| pkg.registry == registry))
        .filter(|pkg| {
            filter.as_deref().is_none_or(|needle| {
                pkg.name.to_lowercase().contains(needle)
                    || pkg.version.to_lowercase().contains(needle)
                    || pkg.path.to_lowercase().contains(needle)
                    || pkg.registry.to_string().contains(needle)
            })
        })
        .collect();
    let mut repos: Vec<_> = repos
        .into_iter()
        .filter(|repo| {
            filter.as_deref().is_none_or(|needle| {
                repo.name.to_lowercase().contains(needle)
                    || repo.version.to_lowercase().contains(needle)
                    || repo.path.to_lowercase().contains(needle)
            })
        })
        .collect();

    if registry_filter.is_some() {
        repos.clear();
    }

    let total = packages.len() + repos.len();

    if total == 0 {
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "packages": [],
                    "repos": [],
                }))?
            );
            return Ok(());
        }
        if filter.is_some() || registry_filter.is_some() {
            println!("No cached sources match the requested filters.");
            return Ok(());
        }
        println!("No sources cached yet.");
        println!("\nUse `codesrc fetch <package>` to cache source code for a package.");
        println!("Use `codesrc fetch <owner>/<repo>` to cache a GitHub repository.");
        println!("\nSupported registries:");
        println!("  • npm:      codesrc fetch zod, codesrc fetch npm:react");
        println!("  • PyPI:     codesrc fetch pypi:requests");
        println!("  • crates:   codesrc fetch crates:serde");
        println!("  • RubyGems: codesrc fetch gem:rails");
        println!("  • Go:       codesrc fetch go:github.com/spf13/cobra");
        println!("  • NuGet:    codesrc fetch nuget:Newtonsoft.Json");
        return Ok(());
    }

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "packages": packages,
                "repos": repos,
            }))?
        );
        return Ok(());
    }

    let registries = [
        Registry::Npm,
        Registry::PyPI,
        Registry::Crates,
        Registry::RubyGems,
        Registry::Go,
        Registry::NuGet,
    ];
    let mut displayed_packages = false;

    for registry in &registries {
        let pkgs: Vec<_> = packages
            .iter()
            .filter(|p| p.registry == *registry)
            .collect();
        if pkgs.is_empty() {
            continue;
        }

        if displayed_packages {
            println!();
        }

        println!("{} Packages:\n", registry.label());
        displayed_packages = true;

        for pkg in &pkgs {
            let date = format_date(&pkg.fetched_at);
            println!("  {}@{}", pkg.name, pkg.version);
            println!("    Path: {}", get_absolute_path(&pkg.path)?.display());
            println!("    Fetched: {date}");
            println!();
        }
    }

    if !repos.is_empty() {
        if displayed_packages {
            println!();
        }
        println!("Repositories:\n");

        for repo in &repos {
            let date = format_date(&repo.fetched_at);
            println!("  {}@{}", repo.name, repo.version);
            println!("    Path: {}", get_absolute_path(&repo.path)?.display());
            println!("    Fetched: {date}");
            println!();
        }
    }

    // Summary
    let mut parts = Vec::new();
    let mut registry_parts = Vec::new();
    for registry in &registries {
        let count = packages.iter().filter(|p| p.registry == *registry).count();
        if count > 0 {
            registry_parts.push(format!("{count} {}", registry.label()));
        }
    }

    if !packages.is_empty() {
        if registry_parts.is_empty() {
            parts.push(format!("{} package(s)", packages.len()));
        } else {
            parts.push(format!(
                "{} package(s) ({})",
                packages.len(),
                registry_parts.join(", ")
            ));
        }
    }

    if !repos.is_empty() {
        parts.push(format!("{} repo(s)", repos.len()));
    }

    println!("Total: {}", parts.join(", "));

    Ok(())
}

fn format_date(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|dt| dt.format("%b %d, %Y").to_string())
        .unwrap_or_else(|_| iso.to_string())
}

fn parse_registry_filter(value: &str) -> Result<Registry> {
    match value.trim().to_lowercase().as_str() {
        "npm" => Ok(Registry::Npm),
        "pypi" | "pip" | "python" => Ok(Registry::PyPI),
        "crates" | "cargo" | "rust" | "crates.io" => Ok(Registry::Crates),
        "gem" | "ruby" | "rubygems" => Ok(Registry::RubyGems),
        "go" | "golang" | "gomod" => Ok(Registry::Go),
        "nuget" | "dotnet" => Ok(Registry::NuGet),
        _ => Err(crate::core::error::Error::Other(format!(
            "Unknown registry filter: {value}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_registry_filter_canonical_names() {
        assert_eq!(parse_registry_filter("npm").unwrap(), Registry::Npm);
        assert_eq!(parse_registry_filter("pypi").unwrap(), Registry::PyPI);
        assert_eq!(parse_registry_filter("crates").unwrap(), Registry::Crates);
        assert_eq!(
            parse_registry_filter("rubygems").unwrap(),
            Registry::RubyGems
        );
        assert_eq!(parse_registry_filter("go").unwrap(), Registry::Go);
        assert_eq!(parse_registry_filter("nuget").unwrap(), Registry::NuGet);
    }

    #[test]
    fn test_parse_registry_filter_aliases() {
        assert_eq!(parse_registry_filter("pip").unwrap(), Registry::PyPI);
        assert_eq!(parse_registry_filter("cargo").unwrap(), Registry::Crates);
        assert_eq!(parse_registry_filter("gem").unwrap(), Registry::RubyGems);
        assert_eq!(parse_registry_filter("golang").unwrap(), Registry::Go);
        assert_eq!(parse_registry_filter("dotnet").unwrap(), Registry::NuGet);
    }

    #[test]
    fn test_parse_registry_filter_rejects_unknown_value() {
        assert!(parse_registry_filter("composer").is_err());
    }
}

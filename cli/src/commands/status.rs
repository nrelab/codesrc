use std::fs;
use std::path::Path;

use crate::core::cache::{get_codesrc_dir, list_sources};
use crate::core::error::Result;

fn directory_size(path: &Path) -> u64 {
    let mut size = 0;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.is_dir() {
                size += directory_size(&entry.path());
            } else {
                size += metadata.len();
            }
        }
    }
    size
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn run(json: bool) -> Result<()> {
    let dir = get_codesrc_dir()?;
    let (packages, repos) = list_sources()?;
    let size_bytes = directory_size(&dir);

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "location": dir.display().to_string(),
                "packageCount": packages.len(),
                "repoCount": repos.len(),
                "sizeBytes": size_bytes,
            }))?
        );
        return Ok(());
    }

    println!("Cache: {}", dir.display());
    println!("  Packages: {}", packages.len());
    println!("  Repositories: {}", repos.len());
    println!("  Disk usage: {}", format_bytes(size_bytes));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_bytes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(1_572_864), "1.5 MB");
    }
}

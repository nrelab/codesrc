use crate::core::error::{Error, Result};
use crate::core::fetcher::ensure_cached;

pub fn run(
    specs: &[String],
    cwd: Option<&str>,
    quiet: bool,
    keep_git: bool,
    json: bool,
) -> Result<()> {
    let cwd = cwd.unwrap_or(".");

    let mut fetched = 0u32;
    let mut cached = 0u32;
    let mut had_errors = false;
    let mut results = Vec::new();

    for spec in specs {
        match ensure_cached(spec, cwd, !quiet, keep_git) {
            Ok(outcome) => {
                if json {
                    results.push(serde_json::json!({
                        "spec": spec,
                        "name": outcome.name,
                        "version": outcome.version,
                        "registry": outcome.source_label,
                        "path": outcome.path.display().to_string(),
                        "status": if outcome.from_cache { "cached" } else { "fetched" },
                    }));
                }
                if outcome.from_cache {
                    cached += 1;
                    if !quiet && !json {
                        println!(
                            "  ✓ {}@{} already cached ({})",
                            outcome.name,
                            outcome.version,
                            outcome.path.display()
                        );
                    }
                } else {
                    fetched += 1;
                    if !quiet && !json {
                        if let Some(warn) = &outcome.warning {
                            println!("  ⚠ {warn}");
                        }
                        println!(
                            "  ✓ Fetched {}@{} from {} ({})",
                            outcome.name,
                            outcome.version,
                            outcome.source_label,
                            outcome.path.display()
                        );
                    }
                }
            }
            Err(e) => {
                had_errors = true;
                if json {
                    results.push(serde_json::json!({
                        "spec": spec,
                        "status": "error",
                        "error": e.to_string(),
                    }));
                } else {
                    eprintln!("  ✗ {spec}: {e}");
                }
            }
        }
    }

    if json {
        println!("{}", serde_json::to_string_pretty(&results)?);
    } else if !quiet {
        let mut parts = Vec::new();
        if fetched > 0 {
            parts.push(format!("{fetched} fetched"));
        }
        if cached > 0 {
            parts.push(format!("{cached} already cached"));
        }
        if !parts.is_empty() {
            println!("\n{}", parts.join(", "));
        }
    }

    if had_errors {
        return Err(Error::Other(
            "Some sources could not be fetched".to_string(),
        ));
    }

    Ok(())
}

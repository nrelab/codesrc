use crate::core::error::Result;
use crate::core::fetcher::ensure_cached;

pub fn run(
    specs: &[String],
    cwd: Option<&str>,
    verbose: bool,
    keep_git: bool,
    json: bool,
) -> Result<()> {
    let cwd = cwd.unwrap_or(".");
    let mut results = Vec::new();

    for spec in specs {
        let outcome = ensure_cached(spec, cwd, verbose, keep_git)?;
        if json {
            results.push(serde_json::json!({
                "spec": spec,
                "name": outcome.name,
                "version": outcome.version,
                "registry": outcome.source_label,
                "path": outcome.path.display().to_string(),
                "fromCache": outcome.from_cache,
            }));
        } else {
            println!("{}", outcome.path.display());
        }
    }

    if json {
        println!("{}", serde_json::to_string_pretty(&results)?);
    }
    Ok(())
}

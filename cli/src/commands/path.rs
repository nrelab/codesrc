use crate::core::error::Result;
use crate::core::fetcher::ensure_cached;

pub fn run(specs: &[String], cwd: Option<&str>, verbose: bool, keep_git: bool) -> Result<()> {
    let cwd = cwd.unwrap_or(".");
    for spec in specs {
        let outcome = ensure_cached(spec, cwd, verbose, keep_git)?;
        println!("{}", outcome.path.display());
    }
    Ok(())
}

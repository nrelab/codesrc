mod commands;
mod core;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "codesrc")]
#[command(about = "Fetch source code for packages to give coding agents deeper context")]
#[command(version)]
struct Cli {
    /// Use ./.codesrc in the current project instead of the global cache
    #[arg(long, global = true)]
    local: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Fetch source code for one or more packages or repos into the cache
    Fetch {
        /// Packages or repo specs (e.g., zod, pypi:requests, owner/repo)
        #[arg(required = true)]
        packages: Vec<String>,
        /// Working directory for lockfile version resolution
        #[arg(long)]
        cwd: Option<String>,
        /// Suppress progress output
        #[arg(long, short)]
        quiet: bool,
        /// Keep .git directories in fetched sources
        #[arg(long)]
        keep_git: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Print the absolute path to cached source (fetches on cache miss)
    Path {
        /// Packages or repo specs (e.g., zod, pypi:requests, owner/repo)
        #[arg(required = true)]
        packages: Vec<String>,
        /// Working directory for lockfile version resolution
        #[arg(long)]
        cwd: Option<String>,
        /// Show progress during fetch
        #[arg(long)]
        verbose: bool,
        /// Keep .git directories in fetched sources
        #[arg(long)]
        keep_git: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// List all globally cached sources
    List {
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Filter by package/repository name or version
        #[arg(long, value_name = "TEXT")]
        filter: Option<String>,
        /// Only list packages from this registry
        #[arg(long, value_name = "REGISTRY")]
        registry: Option<String>,
    },
    /// Show cache location and usage summary
    Status {
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Remove cached source code for packages or repos
    #[command(alias = "rm")]
    Remove {
        /// Packages or repos to remove
        #[arg(required = true)]
        packages: Vec<String>,
    },
    /// Remove all cached packages and/or repos
    Clean {
        /// Only remove packages (all registries)
        #[arg(long)]
        packages: bool,
        /// Only remove repos
        #[arg(long)]
        repos: bool,
        /// Only remove npm packages
        #[arg(long)]
        npm: bool,
        /// Only remove PyPI packages
        #[arg(long)]
        pypi: bool,
        /// Only remove crates.io packages
        #[arg(long)]
        crates: bool,
        /// Only remove RubyGems packages
        #[arg(long)]
        rubygems: bool,
        /// Only remove Go modules
        #[arg(long)]
        go: bool,
        /// Only remove NuGet packages
        #[arg(long)]
        nuget: bool,
    },
}

/// Point the cache at `./.codesrc` under the project directory when `--local`
/// is passed. The project directory is the `--cwd` value for commands that
/// accept one, otherwise the process working directory. Done by setting
/// `CODESRC_HOME` so all cache accessors pick it up unchanged.
fn use_local_cache(command: &Option<Commands>) -> core::error::Result<()> {
    let Some(cmd) = command else {
        return Ok(());
    };
    let cwd = match cmd {
        Commands::Fetch { cwd, .. } | Commands::Path { cwd, .. } => cwd.as_deref(),
        _ => None,
    };
    let dir = core::cache::init_local_cache(std::path::Path::new(cwd.unwrap_or(".")))?;
    std::env::set_var("CODESRC_HOME", dir);
    Ok(())
}

fn run(cli: Cli) -> core::error::Result<()> {
    if cli.local {
        use_local_cache(&cli.command)?;
    }

    match cli.command {
        Some(Commands::Fetch {
            packages,
            cwd,
            quiet,
            keep_git,
            json,
        }) => commands::fetch::run(&packages, cwd.as_deref(), quiet, keep_git, json),

        Some(Commands::Path {
            packages,
            cwd,
            verbose,
            keep_git,
            json,
        }) => commands::path::run(&packages, cwd.as_deref(), verbose, keep_git, json),

        Some(Commands::List {
            json,
            filter,
            registry,
        }) => commands::list::run(json, filter.as_deref(), registry.as_deref()),

        Some(Commands::Status { json }) => commands::status::run(json),

        Some(Commands::Remove { packages }) => commands::remove::run(&packages),

        Some(Commands::Clean {
            packages,
            repos,
            npm,
            pypi,
            crates,
            rubygems,
            go,
            nuget,
        }) => {
            let registry = if npm {
                Some(core::registries::Registry::Npm)
            } else if pypi {
                Some(core::registries::Registry::PyPI)
            } else if crates {
                Some(core::registries::Registry::Crates)
            } else if rubygems {
                Some(core::registries::Registry::RubyGems)
            } else if go {
                Some(core::registries::Registry::Go)
            } else if nuget {
                Some(core::registries::Registry::NuGet)
            } else {
                None
            };

            commands::clean::run(packages || registry.is_some(), repos, registry)
        }

        None => {
            Cli::parse_from(["codesrc", "--help"]);
            Ok(())
        }
    }
}

fn main() {
    let cli = Cli::parse();

    if let Err(e) = run(cli) {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}

use std::{path::Path, time::Duration};

use clap::{Args, CommandFactory, Parser, Subcommand};
use tracing_appender::non_blocking::WorkerGuard;

use crate::{
    config::MutantKrakenConfig,
    error::{self, MutantKrakenError},
    mutation_tool::{check_threshold, MutationToolBuilder, ThresholdVerdict},
};

#[derive(Subcommand, Debug, Clone)]
pub enum Commands {
    /// Mutate the files in the given path
    /// If no path is given, the current directory will be used
    /// A csv file will be generated along with a html table
    Mutate(MutationCommandConfig),
    /// Display help text on how to setup the config file
    /// or create a config file in the current directory
    Config(ConfigCommandConfig),
    /// Clean the mutant-kraken-dist directory
    /// This will delete all files in the directory
    /// This is useful if you want to remove all the files
    Clean(MutationCommandConfig),
}

const ABOUT: &str = include_str!("../assets/about.txt");

#[derive(Parser, Debug)]
#[command(
    author,
    version,
    about = ABOUT,
    long_about = None
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Args, Debug, Clone, PartialEq)]
pub struct MutationCommandConfig {
    /// The path to the files to be mutated
    /// Error will be thrown if the path is not a directory
    #[clap(default_value = ".")]
    pub path: String,
    /// Seed for the random choices (new literal values, which `when` branch is removed, ...).
    /// The same seed on the same code gives the same mutants. Overrides `general.seed` in the
    /// config file. If neither is set, a random seed is picked and printed.
    #[clap(long)]
    pub seed: Option<u64>,
    /// Minimum mutation score (0-100). If the score ends up lower, the report is still written
    /// and the exit code is 2. Overrides `general.threshold` in the config file.
    #[clap(long, value_parser = parse_threshold)]
    pub threshold: Option<f64>,
    /// Find files and mutants, write `mutations/mutations.json` and the mutant files, then stop.
    /// No Gradle, no build, no tests, no report. Prints the number of files, mutants per
    /// operator and the seed. Needs no `gradlew`. `--threshold` is skipped.
    #[clap(long)]
    pub dry_run: bool,
}

/// Exit code when the mutation score is below the threshold.
pub const EXIT_BELOW_THRESHOLD: i32 = 2;

fn parse_threshold(s: &str) -> Result<f64, String> {
    let v: f64 = s.parse().map_err(|_| format!("`{s}` is not a number"))?;
    crate::config::validate_threshold(v)?;
    Ok(v)
}

#[derive(Args, Debug, Clone)]
pub struct ConfigCommandConfig {
    /// Create a config file in the current directory
    #[clap(long, short, default_value = "false")]
    pub setup: bool,
}

impl Default for MutationCommandConfig {
    fn default() -> Self {
        Self {
            path: std::env::current_dir()
                .map(|p| p.display().to_string())
                // A missing working directory is reported later as a bad path
                .unwrap_or_else(|_| ".".to_string()),
            seed: None,
            threshold: None,
            dry_run: false,
        }
    }
}

pub fn run_with_timeout<T, F>(mut f: F, timeout: Duration) -> error::Result<T>
where
    T: Send + 'static,
    F: FnMut() -> error::Result<T> + Send + 'static,
{
    // Create a channel to send a message when the function is done
    let (sender, receiver) = std::sync::mpsc::channel();
    // Spawn a thread to run the function
    std::thread::spawn(move || {
        // The receiver is gone after a timeout; the late result is dropped
        let _ = sender.send(f());
    });
    // Wait for the function to finish or timeout
    match receiver.recv_timeout(timeout) {
        Ok(res) => res,
        Err(_) => Err(MutantKrakenError::Error(format!(
            "Timeout reached, mutation tool took longer than {} seconds to finish",
            timeout.as_secs()
        ))),
    }
}

pub fn run_cli() {
    let _guard: WorkerGuard;
    tracing::info!("Starting mutant Kraken");

    let args = Cli::parse();
    let mutate_tool_builder = MutationToolBuilder::new();

    match args.command {
        Commands::Mutate(mutate_config) => {
            // Check the path first: setup_logging would create it as a side effect
            let project = Path::new(&mutate_config.path);
            if !project.is_dir() {
                let msg = if project.exists() {
                    "Path is not a directory"
                } else {
                    "Path does not exist"
                };
                Cli::command()
                    .error(
                        clap::error::ErrorKind::Io,
                        format!("{msg}: {}", mutate_config.path),
                    )
                    .exit();
            }
            let config = match MutantKrakenConfig::load_config(mutate_config.path.clone()) {
                Ok(config) => config,
                Err(e) => Cli::command()
                    .error(clap::error::ErrorKind::Io, e.to_string())
                    .exit(),
            };
            _guard = match setup_logging(&config.logging.log_level, mutate_config.path.clone()) {
                Ok(guard) => guard,
                Err(e) => Cli::command()
                    .error(
                        clap::error::ErrorKind::Io,
                        format!("Could not create log directory: {e}"),
                    )
                    .exit(),
            };
            let dry_run = mutate_config.dry_run;
            let threshold = mutate_config.threshold.or(config.general.threshold);
            let mut tool = match mutate_tool_builder
                .set_mutate_config(mutate_config)
                .set_general_config(config)
                .set_mutation_comment(true)
                .build()
            {
                Ok(tool) => tool,
                Err(e) => Cli::command()
                    .error(clap::error::ErrorKind::Io, e.to_string())
                    .exit(),
            };
            let res = match tool.mutantkraken_config.general.timeout {
                Some(timeout) => {
                    run_with_timeout(move || tool.mutate(), Duration::from_secs(timeout))
                }
                None => tool.mutate(),
            };
            let score = match res {
                Ok(score) => score,
                Err(e) => {
                    let error_msg = match e {
                        error::MutantKrakenError::FileReadingError(msg) => msg,
                        error::MutantKrakenError::MutationGenerationError => {
                            "Error Generating Mutations".into()
                        }
                        error::MutantKrakenError::MutationGatheringError => {
                            "Error Gathering Mutations".into()
                        }
                        error::MutantKrakenError::MutationBuildTestError => {
                            "Error Building and Testing Mutations".into()
                        }
                        error::MutantKrakenError::ConversionError => "Error Converting".into(),
                        error::MutantKrakenError::Error(msg) => msg,
                    };
                    Cli::command()
                        .error(clap::error::ErrorKind::Io, error_msg)
                        .exit();
                }
            };
            if !dry_run && check_threshold(score, threshold) == ThresholdVerdict::Fail {
                drop(_guard); // flush the log file, process::exit skips destructors
                std::process::exit(EXIT_BELOW_THRESHOLD);
            }
        }
        Commands::Config(config) => {
            if config.setup {
                let config_file_path = Path::new("mutantkraken.config.json");
                if config_file_path.exists() {
                    println!("Config file already exists");
                } else {
                    if let Err(e) =
                        std::fs::write(config_file_path, include_str!("../assets/config.json"))
                    {
                        Cli::command()
                            .error(
                                clap::error::ErrorKind::Io,
                                format!("Could not write config file: {e}"),
                            )
                            .exit();
                    }
                    println!("Config file created");
                }
            } else {
                println!("Config file setup instructions:");
                println!(
                    "1. Create a file named mutantkraken.config.json in the root of your project"
                );
                println!("2. Copy the following into the file:");
                println!("{}", include_str!("../assets/config.json"));
                println!("3. Edit the config file to your liking");
            }
        }
        Commands::Clean(config) => {
            // Check to see if the output directory exists
            let output_dir = Path::new(config.path.as_str()).join("mutant-kraken-dist");
            if output_dir.exists() {
                // Delete the output directory
                if let Err(e) = std::fs::remove_dir_all(output_dir) {
                    Cli::command()
                        .error(
                            clap::error::ErrorKind::Io,
                            format!("Could not delete output directory: {e}"),
                        )
                        .exit();
                }
            }
        }
    }
}

fn setup_logging(log_level: &str, dir: String) -> std::io::Result<WorkerGuard> {
    let log_level = match log_level.to_lowercase().as_str() {
        "trace" => tracing::Level::TRACE,
        "debug" => tracing::Level::DEBUG,
        "info" => tracing::Level::INFO,
        "warn" => tracing::Level::WARN,
        "error" => tracing::Level::ERROR,
        _ => tracing::Level::INFO,
    };
    // Create dist log folder if it doesn't exist
    let log_dir = Path::new(dir.as_str())
        .join("mutant-kraken-dist")
        .join("logs");
    std::fs::create_dir_all(&log_dir)?;
    let file_appender = tracing_appender::rolling::never(log_dir, "mutant-kraken.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);
    tracing_subscriber::fmt()
        .with_max_level(log_level)
        .with_ansi(false)
        .with_target(false)
        .with_writer(non_blocking)
        .with_thread_ids(true)
        .init();
    Ok(guard)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn verify_cli_parse() {
        Cli::command().debug_assert();
    }

    #[test]
    fn dry_run_flag_parses() {
        let on = Cli::try_parse_from(["mutant-kraken", "mutate", "--dry-run", "p"]).unwrap();
        let Commands::Mutate(m) = on.command else {
            panic!("expected mutate")
        };
        assert!(m.dry_run);
        let off = Cli::try_parse_from(["mutant-kraken", "mutate"]).unwrap();
        let Commands::Mutate(m) = off.command else {
            panic!("expected mutate")
        };
        assert!(!m.dry_run);
    }

    #[test]
    fn threshold_flag_parses_and_validates() {
        let ok = Cli::try_parse_from(["mutant-kraken", "mutate", "--threshold", "80.5"]).unwrap();
        let Commands::Mutate(m) = ok.command else {
            panic!("expected mutate")
        };
        assert_eq!(m.threshold, Some(80.5));
        let none = Cli::try_parse_from(["mutant-kraken", "mutate"]).unwrap();
        let Commands::Mutate(m) = none.command else {
            panic!("expected mutate")
        };
        assert_eq!(m.threshold, None);
        for bad in ["101", "-1", "abc", "NaN"] {
            assert!(
                Cli::try_parse_from(["mutant-kraken", "mutate", "--threshold", bad]).is_err(),
                "{bad} should be rejected"
            );
        }
    }
}

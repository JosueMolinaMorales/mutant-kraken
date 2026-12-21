use std::{fs, io::BufReader, path::Path};

use serde::{Deserialize, Serialize};

use crate::{error::MutantKrakenError, mutation_tool::MutationOperators};

#[derive(Debug, Serialize, Deserialize, Default, PartialEq, Clone)]
#[serde(default)]
pub struct MutantKrakenConfig {
    pub general: GeneralConfig,
    pub ignore: IgnoreConfig,
    pub threading: ThreadingConfig,
    pub output: OutputConfig,
    pub logging: LoggingConfig,
}

/// Upper bound of the measured per-mutant test timeout, in seconds.
pub const MAX_TEST_TIMEOUT_SECS: u64 = 120;
/// Lower bound of the measured per-mutant test timeout, in seconds.
pub const MIN_TEST_TIMEOUT_SECS: u64 = 20;
/// The measured timeout is `baseline * TIMEOUT_FACTOR + TIMEOUT_SLACK_SECS`.
pub const TIMEOUT_FACTOR: u32 = 3;
pub const TIMEOUT_SLACK_SECS: u64 = 10;

/// Per-mutant test timeout from the time of the baseline `gradlew test` run:
/// `clamp(baseline * 3 + 10 s, 20 s, 120 s)`.
pub fn adaptive_test_timeout(baseline: std::time::Duration) -> std::time::Duration {
    use std::time::Duration;
    (baseline * TIMEOUT_FACTOR + Duration::from_secs(TIMEOUT_SLACK_SECS)).clamp(
        Duration::from_secs(MIN_TEST_TIMEOUT_SECS),
        Duration::from_secs(MAX_TEST_TIMEOUT_SECS),
    )
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Clone)]
#[serde(default)]
pub struct GeneralConfig {
    /// The time in seconds to wait for the mutation tool to finish
    /// before killing the process
    pub timeout: Option<u64>,

    /// Seconds to let one mutant's gradle test run before the whole gradle
    /// process tree is killed and the mutant is marked Timeout. When unset, it is
    /// measured from the baseline test run (see `adaptive_test_timeout`).
    pub test_timeout_secs: Option<u64>,

    pub operators: Vec<MutationOperators>,

    /// How many Gradle builds run in parallel, each in its own copy of the
    /// project. Separate from `threading.max_threads`, which sizes the rayon
    /// pool used for parsing and mutating files. Each build is heavy (a JVM
    /// plus a Gradle daemon), so keep this low. Values below 1 count as 1.
    pub build_threads: usize,

    /// Seed for the random choices. The CLI `--seed` overrides it. When unset, a random
    /// seed is picked for each run and reported.
    pub seed: Option<u64>,

    /// Minimum mutation score (0-100). Below it the run exits with code 2.
    /// The CLI `--threshold` overrides it.
    #[serde(default)]
    pub threshold: Option<f64>,
}

/// A threshold must be a number from 0 to 100.
pub fn validate_threshold(v: f64) -> Result<(), String> {
    if (0.0..=100.0).contains(&v) {
        Ok(())
    } else {
        Err(format!("threshold must be between 0 and 100, got {v}"))
    }
}

/// min(4, available_parallelism / 2), at least 1.
pub fn default_build_threads() -> usize {
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    (cpus / 2).clamp(1, 4)
}

impl Default for GeneralConfig {
    /// No timeout by default, and every operator is enabled.
    fn default() -> Self {
        use MutationOperators::*;
        Self {
            timeout: None,
            test_timeout_secs: None,
            build_threads: default_build_threads(),
            seed: None,
            threshold: None,
            operators: vec![
                ArithmeticReplacementOperator,
                UnaryRemovalOperator,
                LogicalReplacementOperator,
                RelationalReplacementOperator,
                AssignmentReplacementOperator,
                UnaryReplacementOperator,
                NotNullAssertionOperator,
                ElvisRemoveOperator,
                ElvisLiteralChangeOperator,
                LiteralChangeOperator,
                ExceptionChangeOperator,
                WhenRemoveBranchOperator,
                RemoveLabelOperator,
                FunctionalBinaryReplacementOperator,
                FunctionalReplacementOperator,
            ],
        }
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(default)]
pub struct LoggingConfig {
    pub log_level: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(default)]
pub struct IgnoreConfig {
    pub ignore_files: Vec<String>,
    pub ignore_directories: Vec<String>,
    /// Regexes matched against the full file path (with `/` separators).
    pub ignore_paths: Vec<String>,
}

fn default_ignore_paths() -> Vec<String> {
    vec![
        // Test source sets: src/test, src/androidTest, src/testFixtures and
        // Kotlin multiplatform ones such as src/commonTest or src/jvmTest.
        r#"(^|/)src/([A-Za-z0-9]*Test|test|testFixtures)/"#.to_string(),
    ]
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(default)]
pub struct ThreadingConfig {
    pub max_threads: usize,
}

#[derive(Debug, Serialize, Deserialize, Default, PartialEq, Eq, Clone)]
#[serde(default)]
pub struct OutputConfig {
    pub display_end_table: bool,
}

impl MutantKrakenConfig {
    pub fn new() -> Self {
        Self::default()
    }

    /// A missing file means defaults. A file that exists but cannot be read or
    /// parsed is an error, so a typo never silently turns into default settings.
    pub fn load_config<P: AsRef<Path>>(path: P) -> Result<Self, MutantKrakenError> {
        let file_path = path.as_ref().join("mutantkraken.config.json");
        let mut config = match fs::File::open(&file_path) {
            Ok(file) => serde_json::from_reader(BufReader::new(file)).map_err(|e| {
                MutantKrakenError::Error(format!(
                    "Could not parse config file {}: {}",
                    file_path.display(),
                    e
                ))
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                println!("[WARNING] ⚠  Could not find mutantkraken.config.json file in root directory, using default config.");
                Self::default()
            }
            Err(e) => {
                return Err(MutantKrakenError::Error(format!(
                    "Could not open config file {}: {}",
                    file_path.display(),
                    e
                )))
            }
        };

        if config.general.operators.is_empty() {
            println!("[WARNING] ⚠️  No mutation operators specified in config file, using default operators.");
            config.general.operators = GeneralConfig::default().operators;
        }

        if let Some(t) = config.general.threshold {
            validate_threshold(t).map_err(|e| {
                MutantKrakenError::Error(format!(
                    "Invalid general.threshold in {}: {}",
                    file_path.display(),
                    e
                ))
            })?;
        }

        Ok(config)
    }
}

impl Default for IgnoreConfig {
    fn default() -> Self {
        Self {
            ignore_files: vec![
                r#"^.*Test\.[^.]*$"#.to_string(), // Ignore all files that end with Test.*
            ],
            ignore_directories: vec![
                "dist".into(),
                "build".into(),
                "bin".into(),
                ".gradle".into(),
                ".idea".into(),
                "gradle".into(),
            ],
            ignore_paths: default_ignore_paths(),
        }
    }
}

impl Default for ThreadingConfig {
    fn default() -> Self {
        Self { max_threads: 30 }
    }
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            log_level: "info".into(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{env::temp_dir, fs::File, io::Write};
    use MutationOperators::*;
    #[test]
    fn test_default_general_config() {
        let default_general = GeneralConfig::default();
        assert_eq!(default_general.timeout, None);
        assert_eq!(default_general.test_timeout_secs, None);
        assert_eq!(
            default_general.operators,
            vec![
                ArithmeticReplacementOperator,
                UnaryRemovalOperator,
                LogicalReplacementOperator,
                RelationalReplacementOperator,
                AssignmentReplacementOperator,
                UnaryReplacementOperator,
                NotNullAssertionOperator,
                ElvisRemoveOperator,
                ElvisLiteralChangeOperator,
                LiteralChangeOperator,
                ExceptionChangeOperator,
                WhenRemoveBranchOperator,
                RemoveLabelOperator,
                FunctionalBinaryReplacementOperator,
                FunctionalReplacementOperator,
            ]
        );
    }

    #[test]
    fn test_build_threads_default_and_override() {
        let n = default_build_threads();
        assert!((1..=4).contains(&n));
        assert_eq!(GeneralConfig::default().build_threads, n);
        let config: MutantKrakenConfig =
            serde_json::from_str(r#"{ "general": { "build_threads": 2 } }"#).unwrap();
        assert_eq!(config.general.build_threads, 2);
    }

    #[test]
    fn test_threshold_config() {
        assert_eq!(GeneralConfig::default().threshold, None);
        let c: MutantKrakenConfig =
            serde_json::from_str(r#"{ "general": { "threshold": 80 } }"#).unwrap();
        assert_eq!(c.general.threshold, Some(80.0));
        let dir = temp_dir().join("bad_threshold_config");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("mutantkraken.config.json"),
            r#"{ "general": { "threshold": 150 } }"#,
        )
        .unwrap();
        let err = MutantKrakenConfig::load_config(&dir).unwrap_err();
        assert!(err.to_string().contains("general.threshold"));
    }

    #[test]
    fn test_default_ignore_config() {
        let default_ignore = IgnoreConfig::default();
        assert_eq!(default_ignore.ignore_files.len(), 1);
        assert_eq!(default_ignore.ignore_directories.len(), 6);
        assert_eq!(default_ignore.ignore_paths.len(), 1);
    }

    #[test]
    fn test_default_threading_config() {
        let default_threading = ThreadingConfig::default();
        assert_eq!(default_threading.max_threads, 30);
    }

    #[test]
    fn test_default_logging_config() {
        let default_logging = LoggingConfig::default();
        assert_eq!(default_logging.log_level, "info");
    }

    #[test]
    fn test_default_output_config() {
        let default_output = OutputConfig::default();
        assert_eq!(default_output.display_end_table, false);
    }

    #[test]
    fn test_new_mutantkraken_config() {
        let config = MutantKrakenConfig::new();
        assert_eq!(config.general.timeout, None);
        assert_eq!(
            config.general.operators,
            vec![
                ArithmeticReplacementOperator,
                UnaryRemovalOperator,
                LogicalReplacementOperator,
                RelationalReplacementOperator,
                AssignmentReplacementOperator,
                UnaryReplacementOperator,
                NotNullAssertionOperator,
                ElvisRemoveOperator,
                ElvisLiteralChangeOperator,
                LiteralChangeOperator,
                ExceptionChangeOperator,
                WhenRemoveBranchOperator,
                RemoveLabelOperator,
                FunctionalBinaryReplacementOperator,
                FunctionalReplacementOperator,
            ]
        );
        assert_eq!(config.ignore.ignore_files.len(), 1);
        assert_eq!(config.ignore.ignore_directories.len(), 6);
        assert_eq!(config.threading.max_threads, 30);
        assert_eq!(config.output.display_end_table, false);
        assert_eq!(config.logging.log_level, "info");
    }

    #[test]
    fn test_load_config_from_valid_file() {
        let temp_dir = temp_dir();
        let file_path = temp_dir.join("mutantkraken.config.json");
        let mut file = File::create(file_path).expect("Failed to create temporary file");

        // Create a valid JSON content
        let config = MutantKrakenConfig {
            general: GeneralConfig {
                timeout: Some(10),
                test_timeout_secs: None,
                build_threads: 3,
                seed: Some(5),
                threshold: Some(75.0),
                operators: vec![
                    MutationOperators::UnaryRemovalOperator,
                    MutationOperators::AssignmentReplacementOperator,
                ],
            },
            ignore: IgnoreConfig {
                ignore_files: vec!["file1".into(), "file2".into()],
                ignore_directories: vec!["dir1".into(), "dir2".into()],
                ignore_paths: vec!["path1".into()],
            },
            threading: ThreadingConfig { max_threads: 42 },
            output: OutputConfig {
                display_end_table: true,
            },
            logging: LoggingConfig {
                log_level: "debug".into(),
            },
        };

        let config_json = serde_json::to_string_pretty(&config).unwrap();
        file.write_all(config_json.as_bytes())
            .expect("Failed to write to temporary file");

        let config = MutantKrakenConfig::load_config(temp_dir).unwrap();
        assert_eq!(config.general.timeout, Some(10));
        assert_eq!(
            config.general.operators,
            vec![
                MutationOperators::UnaryRemovalOperator,
                MutationOperators::AssignmentReplacementOperator
            ]
        );
        assert_eq!(config.ignore.ignore_files, vec!["file1", "file2"]);
        assert_eq!(config.ignore.ignore_directories, vec!["dir1", "dir2"]);
        assert_eq!(config.threading.max_threads, 42);
        assert_eq!(config.output.display_end_table, true);
        assert_eq!(config.logging.log_level, "debug");
    }

    #[test]
    fn test_load_config_from_invalid_file() {
        // Create an invalid JSON content
        let temp_dir = temp_dir().join("invalid_config");
        // Create the temporary directory
        fs::create_dir_all(&temp_dir).expect("Failed to create temporary directory");
        // Create the temporary file
        let file_path = temp_dir.join("mutantkraken.config.json");
        let mut file = File::create(file_path).expect("Failed to create temporary file");

        let invalid_json_content = r#"
            {
                "general": {
                    "timeout": "invalid_timeout_value"
                }
            }
        "#;

        writeln!(file, "{}", invalid_json_content).expect("Failed to write to temporary file");
        let err = MutantKrakenConfig::load_config(temp_dir).unwrap_err();
        assert!(err.to_string().contains("Could not parse config file"));
    }

    #[test]
    fn test_shipped_template_parses_into_defaults() {
        let template = include_str!("../assets/config.json");
        let parsed: MutantKrakenConfig = serde_json::from_str(template).unwrap();
        assert_eq!(parsed, MutantKrakenConfig::default());
    }

    #[test]
    fn test_partial_config_loads() {
        let dir = temp_dir().join("partial_config");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("mutantkraken.config.json"),
            r#"{ "threading": { "max_threads": 4 }, "ignore": { "ignore_files": ["x"] } }"#,
        )
        .unwrap();
        let config = MutantKrakenConfig::load_config(&dir).unwrap();
        assert_eq!(config.threading.max_threads, 4);
        assert_eq!(config.ignore.ignore_files, vec!["x"]);
        assert_eq!(
            config.ignore.ignore_directories,
            IgnoreConfig::default().ignore_directories
        );
        assert_eq!(config.general, GeneralConfig::default());
        assert_eq!(config.logging, LoggingConfig::default());
    }

    #[test]
    fn test_load_config_from_missing_file() {
        // Create a temp directory
        let temp_dir = temp_dir().join("missing_config");
        // Create the temp directory
        fs::create_dir_all(&temp_dir).expect("Failed to create temporary directory");
        // Test loading config from a missing file
        let config = MutantKrakenConfig::load_config(temp_dir).unwrap();
        // Since the file is missing, it should fall back to default values
        assert_eq!(config.general.timeout, None);
        assert_eq!(
            config.general.operators,
            vec![
                ArithmeticReplacementOperator,
                UnaryRemovalOperator,
                LogicalReplacementOperator,
                RelationalReplacementOperator,
                AssignmentReplacementOperator,
                UnaryReplacementOperator,
                NotNullAssertionOperator,
                ElvisRemoveOperator,
                ElvisLiteralChangeOperator,
                LiteralChangeOperator,
                ExceptionChangeOperator,
                WhenRemoveBranchOperator,
                RemoveLabelOperator,
                FunctionalBinaryReplacementOperator,
                FunctionalReplacementOperator,
            ]
        );
    }

    #[test]
    fn test_adaptive_test_timeout_formula_and_clamp() {
        use std::time::Duration;
        let t = |s: u64| adaptive_test_timeout(Duration::from_secs(s)).as_secs();
        assert_eq!(t(0), 20); // 10 s, clamped up
        assert_eq!(t(3), 20); // 19 s, clamped up
        assert_eq!(t(10), 40); // 10 * 3 + 10
        assert_eq!(t(36), 118); // just under the cap
        assert_eq!(t(37), 120); // 121 s, clamped down
        assert_eq!(t(1000), 120);
    }

    #[test]
    fn test_test_timeout_absent_and_present() {
        let absent: GeneralConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(absent.test_timeout_secs, None);
        let null: GeneralConfig = serde_json::from_str(r#"{"test_timeout_secs": null}"#).unwrap();
        assert_eq!(null.test_timeout_secs, None);
        // An old config with a plain number still loads.
        let set: GeneralConfig = serde_json::from_str(r#"{"test_timeout_secs": 45}"#).unwrap();
        assert_eq!(set.test_timeout_secs, Some(45));
    }
}

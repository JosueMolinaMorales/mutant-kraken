use std::time::{Duration, Instant, SystemTime};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
};

use indicatif::{ProgressBar, ProgressStyle};
use regex::Regex;

use cli_table::{Table, WithTitle};

use crate::cli::MutationCommandConfig;
use crate::config::{adaptive_test_timeout, MutantKrakenConfig};
use crate::error::{self, MutantKrakenError, Result};
use crate::mutation_tool::{
    mutation::{
        format_score, mutation_score, sort_mutations, FileMutations, Mutation, MutationResult,
    },
    MutationOperators,
};
use crate::{gradle, html_gen, sarif, stryker};

/// What `--dry-run` found: nothing was built or tested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DryRunSummary {
    pub files: usize,
    pub mutants: usize,
    /// Mutant count per operator, sorted by operator name.
    pub per_operator: std::collections::BTreeMap<String, usize>,
    pub seed: u64,
}

impl DryRunSummary {
    pub fn new(file_mutations: &HashMap<String, FileMutations>, seed: u64) -> Self {
        let mut per_operator = std::collections::BTreeMap::new();
        let mut mutants = 0;
        for m in file_mutations.values().flat_map(|fm| &fm.mutations) {
            *per_operator.entry(m.mutation_type.to_string()).or_insert(0) += 1;
            mutants += 1;
        }
        Self {
            files: file_mutations.len(),
            mutants,
            per_operator,
            seed,
        }
    }

    fn print(&self) {
        println!("Dry run: no Gradle, no build, no tests.");
        println!("Files: {}", self.files);
        println!("Mutants: {}", self.mutants);
        for (op, n) in &self.per_operator {
            println!("  {op}: {n}");
        }
        println!("Seed: {}", self.seed);
    }
}

/// One `output.csv` row: the `Mutation` columns in their old order, then `killed_by`.
#[derive(serde::Serialize)]
struct CsvRow<'a> {
    id: &'a str,
    file_name: &'a str,
    line_number: usize,
    new_op: &'a str,
    old_op: &'a str,
    mutation_type: &'a MutationOperators,
    result: &'a MutationResult,
    killed_by: String,
}

pub struct MutationTool {
    pub mutate_config: MutationCommandConfig,
    pub mutation_operators: Arc<Vec<MutationOperators>>,
    pub output_directory: String,
    pub mutation_dir: PathBuf,
    pub backup_dir: PathBuf,
    pub enable_mutation_comment: bool,
    thread_pool: rayon::ThreadPool,
    pub mutantkraken_config: MutantKrakenConfig,
    /// Seed for every random choice of this run: `--seed`, else `general.seed`, else random.
    pub seed: u64,
}

impl MutationTool {
    /// Creates a new instance of the mutation tool with the given configuration.
    ///
    /// # Arguments
    ///
    /// * `mutate_config` - The mutation command configuration.
    /// * `mutantkraken_config` - The MutantKraken configuration.
    /// * `output_directory` - The output directory for the mutated files.
    /// * `mutation_operators` - The mutation operators to use.
    /// * `enable_mutation_comment` - Whether to enable mutation comments in the mutated files.
    ///
    /// # Returns
    ///
    /// A `Result` containing the new instance of the mutation tool, or an error if one occurred.
    pub fn new(
        mutate_config: MutationCommandConfig,
        mutantkraken_config: MutantKrakenConfig,
        output_directory: String,
        mutation_operators: Vec<MutationOperators>,
        enable_mutation_comment: bool,
    ) -> Result<Self> {
        // Fail early if the Kotlin grammar cannot be loaded
        new_parser()?;

        // Validate config path
        // Check if it exists
        let config_path = Path::new(&mutate_config.path);
        if !config_path.exists() {
            return Err(MutantKrakenError::Error("Path does not exist".into()));
        }
        if !config_path.is_dir() {
            return Err(MutantKrakenError::Error("Path is not a directory".into()));
        }

        // Create directories
        // If the Backups directory exists, delete it (a dry run leaves backups alone)
        let backup_dir = Path::new(&output_directory).join("backups");
        if !mutate_config.dry_run && backup_dir.exists() {
            std::fs::remove_dir_all(&backup_dir).map_err(|e| {
                MutantKrakenError::Error(format!("Could not delete backup directory: {e}"))
            })?;
        }
        // If the mutations directory exists, delete it
        let mutation_dir = Path::new(&output_directory).join("mutations");
        if mutation_dir.exists() {
            std::fs::remove_dir_all(&mutation_dir).map_err(|e| {
                MutantKrakenError::Error(format!("Could not delete mutations directory: {e}"))
            })?;
        }
        if !mutation_dir.exists() {
            fs::create_dir_all(&mutation_dir)?;
        }
        if !mutate_config.dry_run && !backup_dir.exists() {
            fs::create_dir(&backup_dir)?;
        }

        // Create thread pool
        let thread_pool = rayon::ThreadPoolBuilder::new()
            .num_threads(mutantkraken_config.threading.max_threads)
            .build()
            .map_err(|e| {
                MutantKrakenError::Error(format!("Error while creating thread pool: {}", e))
            })?;

        let seed = mutate_config
            .seed
            .or(mutantkraken_config.general.seed)
            .unwrap_or_else(rand::random);

        Ok(Self {
            mutate_config,
            mutation_operators: Arc::new(mutation_operators),
            output_directory,
            mutation_dir,
            backup_dir,
            enable_mutation_comment,
            thread_pool,
            mutantkraken_config,
            seed,
        })
    }

    /// Creates a mutated file name by appending the mutation ID to the original file name.
    ///
    /// # Arguments
    ///
    /// * `file_name` - A string slice that holds the name of the original file.
    /// * `mutation` - A reference to a `Mutation` struct that holds the mutation ID.
    ///
    /// # Returns
    ///
    /// A `Result` that contains a string with the mutated file name if successful, or a `MutantKrakenError` if an error occurs.
    fn create_mutated_file_name(&self, file_name: &str, mutation: &Mutation) -> Result<String> {
        Ok(format!(
            "{}_{}",
            mutation.id,
            Path::new(&file_name)
                .file_name()
                .ok_or(MutantKrakenError::Error(
                    "Error Creating Mutated File Name".into()
                ))?
                .to_str()
                .ok_or(MutantKrakenError::Error(
                    "Eror Creating Mutated File Name".into()
                ))?
        ))
    }

    /// Mutates the project by gathering files, gathering mutations per file, generating mutations per file,
    /// building and testing, reporting results, saving results in csv, and generating an HTML report.
    pub fn mutate(&mut self) -> Result<Option<f32>> {
        let started_at = SystemTime::now();
        let timer = Instant::now();
        tracing::info!("Mutation tool started...");
        println!(
            "Seed: {} (rerun with --seed {} to repeat this run)",
            self.seed, self.seed
        );
        tracing::info!("Seed: {}", self.seed);
        // Phase 1: Get files from project
        println!("[1/7] 📂 Gathering files...");
        let mut existing_files = self.get_files_from_project()?;
        // Phase 2: Gather mutations per file
        println!("[2/7] 🔎 Gathering mutations...");
        let file_mutations = self.gather_mutations_per_file(&mut existing_files)?;
        // Store all mutations in a json file
        self.store_mutations(&file_mutations)?;
        if self.mutate_config.dry_run {
            // Same files, same seed, same ids as a real run. Stop before any Gradle work.
            self.generate_mutations_per_file(&file_mutations)?;
            let summary = DryRunSummary::new(&file_mutations, self.seed);
            summary.print();
            if self
                .mutate_config
                .threshold
                .or(self.mutantkraken_config.general.threshold)
                .is_some()
            {
                println!("Dry run: threshold is skipped.");
            }
            return Ok(None);
        }
        // Phase 3: Generate mutations per file
        println!("[3/7] 🔨 Generating mutations...");
        self.generate_mutations_per_file(&file_mutations)?;
        // Phase 4: Build and test
        println!("[4/7] 🏗 Building and testing...");
        let mut mutations = self.build_and_test(&file_mutations)?;
        // Parallel runs finish in any order. Sort once so every report lists the same order.
        sort_mutations(&mut mutations);
        // Phase 5: Report results
        println!("[5/7] 📊 Reporting results...");
        self.report_results(&mutations)?;
        // Phase 6: Save Results in csv
        println!("[6/7] 💾 Saving results...");
        self.save_results(&mutations)?;
        // Phase 7: Generate HTML Report
        println!("[7/7] 📊 Generating HTML report...");
        let threshold = self
            .mutate_config
            .threshold
            .or(self.mutantkraken_config.general.threshold);
        let score = mutation_score(mutations.iter().map(|m| &m.result));
        let report =
            stryker::report_for_run(Path::new(&self.mutate_config.path), &mutations, threshold);
        let output_dir = Path::new(self.output_directory.as_str());
        let run = html_gen::RunInfo {
            seed: self.seed,
            threshold,
            bands: stryker::thresholds(threshold),
            started_at,
            duration: timer.elapsed(),
            project: html_gen::project_name(&self.mutate_config.path),
            version: env!("CARGO_PKG_VERSION"),
            score,
            command: html_gen::rerun_command(
                &self.mutate_config.path,
                self.seed,
                self.mutate_config.threshold,
            ),
        };
        html_gen::build_html_page(&report, &run, output_dir)?;
        stryker::write_report(output_dir, &report)?;
        sarif::write_sarif(output_dir, Path::new(&self.mutate_config.path), &mutations)?;
        Ok(score)
    }

    /// Store All Mutations into a json filed name mutations.json within mutant-kraken-dist/mutations directory
    fn store_mutations(&self, file_mutations: &HashMap<String, FileMutations>) -> Result<()> {
        // HashMap order is random; write files by path and mutants in the shared order.
        let sorted: BTreeMap<&String, FileMutations> = file_mutations
            .iter()
            .map(|(k, fm)| {
                let mut fm = fm.clone();
                sort_mutations(&mut fm.mutations);
                (k, fm)
            })
            .collect();
        std::fs::write(
            Path::new(self.output_directory.as_str())
                .join("mutations")
                .join("mutations.json"),
            serde_json::to_string_pretty(&sorted)
                .map_err(|_| error::MutantKrakenError::ConversionError)?,
        )
        .map_err(|e| error::MutantKrakenError::Error(e.to_string()))?;

        Ok(())
    }

    /// Saves the given mutations to a CSV file located in the `OUT_DIRECTORY`.
    ///
    /// # Arguments
    ///
    /// * `mutations` - A reference to a vector of `Mutation` structs to be saved.
    ///
    /// # Errors
    ///
    /// Returns a `MutantKrakenError` if there was an error creating the CSV writer, serializing a mutation,
    /// flushing the CSV writer, or writing to the output file.
    ///
    fn save_results(&self, mutations: &Vec<Mutation>) -> Result<()> {
        let mut writer = csv::WriterBuilder::new()
            .from_path(Path::new(self.output_directory.as_str()).join("output.csv"))
            .map_err(|e| {
                MutantKrakenError::Error(format!("Error while creating csv writer: {}", e))
            })?;
        for mutation in mutations {
            // The csv crate cannot write a Vec, so `killed_by` is joined with `;` here.
            let row = CsvRow {
                id: &mutation.id,
                file_name: &mutation.file_name,
                line_number: mutation.line_number,
                new_op: &mutation.new_op,
                old_op: &mutation.old_op,
                mutation_type: &mutation.mutation_type,
                result: &mutation.result,
                killed_by: mutation.killed_by.join(";"),
            };
            writer.serialize(row).map_err(|e| {
                MutantKrakenError::Error(format!("Error while serializing mutation: {}", e))
            })?;
        }
        writer.flush().map_err(|e| {
            MutantKrakenError::Error(format!("Error while flushing csv writer: {}", e))
        })?;
        Ok(())
    }

    /// This function retrieves all files from the project directory specified in the `mutate_config` field of the `Tool` struct.
    /// It returns a `Result` containing a `Vec` of `String`s representing the file paths.
    /// If no files are found in the directory, it returns an `Err` containing a `MutantKrakenError`.
    fn get_files_from_project(&self) -> Result<Vec<String>> {
        let start = Instant::now();
        let mut existing_files: Vec<String> = vec![];
        self.get_files_from_directory(self.mutate_config.path.clone(), &mut existing_files)?;
        let end = Instant::now();
        tracing::info!(
            "Gathering files took {} seconds",
            end.duration_since(start).as_secs()
        );
        tracing::debug!(
            "Found a total of {} files. Files found from path: {:#?}",
            existing_files.len(),
            existing_files
        );
        tracing::info!("Gathering all mutations for files...");
        if existing_files.is_empty() {
            tracing::error!("No files found in path");
            return Err(MutantKrakenError::Error("No files found in path".into()));
        }
        Ok(existing_files)
    }

    fn report_results(&self, mutations: &Vec<Mutation>) -> Result<()> {
        let mut total_mutations = 0;
        let mut total_killed_mutants = 0;
        let mut total_survived_mutants = 0;
        let mut total_timeouts_or_build_fails = 0;
        total_mutations += mutations.len();
        mutations.iter().for_each(|m| match m.result {
            MutationResult::Killed => total_killed_mutants += 1,
            MutationResult::Survived => total_survived_mutants += 1,
            _ => total_timeouts_or_build_fails += 1,
        });
        if self.mutantkraken_config.output.display_end_table {
            cli_table::print_stdout(mutations.with_title()).map_err(|e| {
                MutantKrakenError::Error(format!("Error while printing table: {}", e))
            })?;
        }
        let table = vec![
            vec!["Total mutations".to_string(), total_mutations.to_string()],
            vec![
                "Total killed mutants".to_string(),
                total_killed_mutants.to_string(),
            ],
            vec![
                "Total survived mutants".to_string(),
                total_survived_mutants.to_string(),
            ],
            vec![
                "Total timeouts or build fails".to_string(),
                total_timeouts_or_build_fails.to_string(),
            ],
            vec!["Seed".to_string(), self.seed.to_string()],
            vec![
                "Mutation score".to_string(),
                format_score(mutation_score(mutations.iter().map(|m| &m.result))),
            ],
        ]
        .table();
        cli_table::print_stdout(table)?;
        Ok(())
    }

    fn copy_files(&self, file_mutations: &HashMap<String, FileMutations>) -> Result<()> {
        // Make Copies of all files
        for (file_name, _) in file_mutations.iter() {
            let original_file_path = Path::new(file_name).to_path_buf();
            let backup_path = backup_path_for(
                &self.backup_dir,
                Path::new(&self.mutate_config.path),
                &original_file_path,
            )?;
            if let Some(parent) = backup_path.parent() {
                fs::create_dir_all(parent)?;
            }
            // Save a copy of the original file
            fs::copy(&original_file_path, &backup_path)?;
        }
        Ok(())
    }

    /// Builds and tests mutated files in parallel using a thread pool.
    ///
    /// # Arguments
    ///
    /// * `file_mutations` - A hashmap containing the mutations for each file.
    ///
    /// # Returns
    ///
    /// A `Result` containing a vector of `Mutation` structs.
    ///
    fn build_and_test(
        &mut self,
        file_mutations: &HashMap<String, FileMutations>,
    ) -> Result<Vec<Mutation>> {
        let test_timeout = self.gradle_checks()?;

        // Get total number of mutations
        let num_mutations = file_mutations
            .iter()
            .fold(0, |acc, (_, fm)| acc + fm.mutations.len());
        // Set up progress bar
        let progress_bar = create_progress_bar(num_mutations)?;

        // Make Copies of all files
        self.copy_files(file_mutations)?;

        // Merge all mutants into one vector
        let mut chunks = create_mutation_chucks(
            file_mutations,
            self.mutantkraken_config.general.build_threads,
        );

        // Set up threading
        let path = Arc::new(self.mutate_config.path.clone());
        let mutation_dir = Arc::new(self.mutation_dir.clone());
        let backup_dir = Arc::new(self.backup_dir.clone());
        let thread_pool = rayon::ThreadPoolBuilder::new()
            .num_threads(chunks.len())
            .build()
            .map_err(|e| MutantKrakenError::Error(e.to_string()))?;
        let skip_dirs = self.copy_skip_dirs();
        // Create every temp project copy before any task starts, so a setup error
        // returns cleanly instead of panicking inside the pool.
        let temp_root = Path::new(self.output_directory.as_str()).join("temp");
        let mut temp_dirs = Vec::with_capacity(chunks.len());
        for _ in chunks.iter() {
            match self.create_chunk_temp_dir(&skip_dirs) {
                Ok(td) => temp_dirs.push(td),
                Err(err) => {
                    let _ = fs::remove_dir_all(&temp_root);
                    return Err(err);
                }
            }
        }
        thread_pool.scope(|s| {
            for (chunck, td) in chunks.iter_mut().zip(temp_dirs) {
                let path = path.clone();
                let mutation_dir = mutation_dir.clone();
                let backup_dir = backup_dir.clone();
                let progress_bar = progress_bar.clone();
                s.spawn(move |_| {
                    chunck.iter_mut().for_each(|mutation| {
                        progress_bar.inc(1);
                        if let Err(err) = run_mutant(
                            &td,
                            Path::new(path.as_str()),
                            &mutation_dir,
                            &backup_dir,
                            test_timeout,
                            mutation,
                        ) {
                            tracing::error!("Failed to run mutant {}: {}", mutation.id, err);
                            mutation.result = MutationResult::Failed;
                        }
                    });
                });
            }
        });
        progress_bar.finish();
        // Delete temp directory
        if let Err(err) = fs::remove_dir_all(Path::new(self.output_directory.as_str()).join("temp"))
        {
            println!("[ERROR] Failed to delete mutant-kraken-dist/temp directory. Please view logs for more information.");
            tracing::error!(
                "Failed to delete mutant-kraken-dist/temp directory: {}",
                err
            );
        }
        Ok(chunks.into_iter().flatten().collect())
    }

    /// Creates a unique temp copy of the project and returns the project root inside it.
    fn create_chunk_temp_dir(&self, skip_dirs: &[String]) -> Result<PathBuf> {
        let uuid = uuid::Uuid::new_v4();
        let mut td = Path::new(self.output_directory.as_str()).join(format!("temp/{}", uuid));
        // Mirror the original project path inside the temp directory
        for c in PathBuf::from(&self.mutate_config.path).components() {
            if let Component::Normal(dir) = c {
                td = td.join(dir);
            }
        }
        fs::create_dir_all(&td)?;
        create_temp_directory(PathBuf::from(&self.mutate_config.path), &td, skip_dirs)?;
        Ok(td)
    }

    /// Directory names to leave out of build copies: the configured
    /// `ignore_directories`, except `gradle`, which holds the wrapper jar the
    /// build needs (it is in the default ignore list to skip mutating it).
    fn copy_skip_dirs(&self) -> Vec<String> {
        self.mutantkraken_config
            .ignore
            .ignore_directories
            .iter()
            .filter(|d| d.as_str() != "gradle")
            .cloned()
            .collect()
    }

    /// Returns the per-mutant test timeout: `general.test_timeout_secs` when set, else
    /// measured from the time of the baseline `gradlew test` run.
    fn gradle_checks(&mut self) -> Result<Duration> {
        let path = PathBuf::from(&self.mutate_config.path);
        if !gradle::build_project_success(&path)? {
            return Err(MutantKrakenError::Error(
                "Project does not build successfully. Please fix the errors and try again.".into(),
            ));
        }
        let start = Instant::now();
        if !gradle::project_tests_pass(&path)? {
            return Err(MutantKrakenError::Error(
                "Project tests do not pass. Please fix the errors and try again.".into(),
            ));
        }
        let baseline = start.elapsed();
        let (timeout, source) = match self.mutantkraken_config.general.test_timeout_secs {
            Some(secs) => (Duration::from_secs(secs), "configured".to_string()),
            None => (
                adaptive_test_timeout(baseline),
                format!(
                    "measured from a {:.1}s baseline test run",
                    baseline.as_secs_f64()
                ),
            ),
        };
        println!(
            "Per-mutant test timeout: {}s ({})",
            timeout.as_secs(),
            source
        );
        tracing::info!(
            "Per-mutant test timeout: {}s ({})",
            timeout.as_secs(),
            source
        );
        Ok(timeout)
    }

    /// Generates mutations for each file in the given `file_mutations` HashMap.
    /// Each mutation is applied to the corresponding file, and the resulting mutated file is written to
    /// the output directory specified in the `MutationTool` configuration.
    fn generate_mutations_per_file(
        &self,
        file_mutations: &HashMap<String, FileMutations>,
    ) -> Result<()> {
        tracing::info!("Generating mutations per file");
        let start = Instant::now();
        // Read every source first, so a file that vanished fails the run with a clean error
        let sources = file_mutations
            .iter()
            .map(|(file_name, fm)| {
                let file_str = fs::read_to_string(file_name).map_err(|e| {
                    MutantKrakenError::FileReadingError(format!("Could not read {file_name}: {e}"))
                })?;
                Ok((file_name, fm, file_str))
            })
            .collect::<Result<Vec<_>>>()?;
        // The first error from a write task; the scope cannot return one itself
        let first_error: Mutex<Option<MutantKrakenError>> = Mutex::new(None);
        self.thread_pool.scope(|s| {
            // Iterate over each file and generate mutations
            for (file_name, fm, file_str) in &sources {
                let first_error = &first_error;
                s.spawn(move |_| {
                    // Iterate over each mutation and apply it to the file
                    for m in &fm.mutations {
                        let file = apply_mutation(file_str, m, self.enable_mutation_comment);
                        let written =
                            self.create_mutated_file_name(file_name, m)
                                .and_then(|name| {
                                    // Write the mutated file to the output directory
                                    fs::write(self.mutation_dir.join(name), file)
                                        .map_err(Into::into)
                                });
                        if let Err(e) = written {
                            first_error
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .get_or_insert(e);
                            return;
                        }
                    }
                });
            }
        });
        if let Some(e) = first_error.into_inner().unwrap_or_else(|p| p.into_inner()) {
            return Err(e);
        }
        let end = Instant::now();
        tracing::info!(
            "Generating mutations per file took: {}",
            end.duration_since(start).as_secs_f64()
        );
        Ok(())
    }

    /// Gathers mutations for each file in the given list of existing files.
    ///
    /// # Arguments
    ///
    /// * `existing_files` - A mutable slice of strings representing the paths to the existing files.
    ///
    /// # Returns
    ///
    /// A `Result` containing a `HashMap` of `String` keys and `FileMutations` values, or an error if the operation fails.
    ///
    fn gather_mutations_per_file(
        &mut self,
        existing_files: &mut [String],
    ) -> Result<HashMap<String, FileMutations>> {
        // Record the start time for measuring performance
        let start = Instant::now();

        // Create shared mutable state for collecting mutations and mutation count
        let file_mutations: Arc<Mutex<HashMap<String, FileMutations>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let mutation_count = Arc::new(Mutex::new(0));
        let project_root = Path::new(&self.mutate_config.path);
        let seed = self.seed;
        // Use thread pool to parallelize mutation gathering for each file
        self.thread_pool.scope(|s| {
            for file in existing_files {
                // Clone shared state for each thread
                let mutation_count = mutation_count.clone();
                let file_mutations = file_mutations.clone();
                let mutation_operators = self.mutation_operators.clone();

                // Spawn a thread for each file
                s.spawn(move |_| {
                    // Parse the file content using the parser
                    // Each task owns its parser, so parsing runs in parallel
                    // A file that cannot be read (for example non-UTF-8) or parsed is
                    // skipped with a warning, so it does not stop the run.
                    let source = match fs::read_to_string(&file) {
                        Ok(source) => source,
                        Err(e) => {
                            tracing::warn!("Skipping {file}: could not read as UTF-8 text: {e}");
                            return;
                        }
                    };
                    let ast = match new_parser() {
                        Ok(mut parser) => parser.parse(source, None),
                        Err(e) => {
                            tracing::warn!("Skipping {file}: could not create parser: {e}");
                            return;
                        }
                    };
                    let Some(ast) = ast else {
                        tracing::warn!("Skipping {file}: parsing failed");
                        return;
                    };

                    // Iterate through mutation operators to find mutations
                    for mut_op in mutation_operators.iter() {
                        // Get a list of mutations that can be made
                        let rel_path = Path::new(file.as_str())
                            .strip_prefix(project_root)
                            .unwrap_or(Path::new(file.as_str()))
                            .to_string_lossy();
                        let mutations = mut_op.find_mutation(&ast, file, &rel_path, seed);

                        // Update mutation count and file mutations
                        // A poisoned lock still holds valid data (only push/add ran under it)
                        *mutation_count.lock().unwrap_or_else(|p| p.into_inner()) +=
                            mutations.len();
                        file_mutations
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .entry(file.clone())
                            .and_modify(|fm| fm.mutations.extend(mutations.clone()))
                            .or_insert(FileMutations {
                                mutations: mutations.clone(),
                            });
                    }
                });
            }
        });

        // Record the end time and log the time taken to gather mutations
        let end = Instant::now();
        tracing::info!(
            "Time to gather mutations: {}",
            end.duration_since(start).as_secs()
        );

        // Unwrap and log the total mutation count
        let mutation_count = Arc::try_unwrap(mutation_count)
            .map_err(|_| MutantKrakenError::Error("Failed to unwrap mutation_count".to_string()))?
            .into_inner()
            .map_err(|_| MutantKrakenError::Error("Failed to unwrap mutation_count".to_string()))?;
        tracing::info!("Mutations made to all files");
        tracing::info!("Total mutations made: {}", mutation_count);

        // Return an error if no mutations were found, otherwise return the collected file mutations
        if mutation_count == 0 {
            return Err(MutantKrakenError::Error(
                "No mutations were found in the project".into(),
            ));
        }
        Arc::try_unwrap(file_mutations)
            .map_err(|_| MutantKrakenError::Error("Failed to unwrap file_mutations".to_string()))?
            .into_inner()
            .map_err(|_| MutantKrakenError::Error("Failed to unwrap file_mutations".to_string()))
    }

    /// Returns true if the file name matches `ignore_files` or the full path
    /// (with `/` separators) matches `ignore_paths`.
    fn is_file_ignored(&self, path: &Path) -> Result<bool> {
        let ignore = &self.mutantkraken_config.ignore;
        // The patterns come from the user's config file, so a bad one is an error
        let matches = |pattern: &String, text: &str| -> Result<bool> {
            Regex::new(pattern)
                .map(|re| re.is_match(text))
                .map_err(|e| {
                    MutantKrakenError::Error(format!("Invalid ignore pattern `{pattern}`: {e}"))
                })
        };
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();
        let full_path = path.to_string_lossy().replace('\\', "/");
        for p in &ignore.ignore_files {
            if matches(p, &file_name)? {
                return Ok(true);
            }
        }
        for p in &ignore.ignore_paths {
            if matches(p, &full_path)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Gets all files from the given directory and adds them to the given vector.
    /// This function is recursive, so it will also get files from subdirectories.
    /// It will ignore files and directories that match the ignore patterns in the `MutantKrakenConfig`.
    /// It will also ignore the `mutant-kraken-dist` directory.
    /// If the given path is not a directory, it will return an error.
    fn get_files_from_directory(
        &self,
        path: String,
        existing_files: &mut Vec<String>,
    ) -> Result<()> {
        // Open the directory at the given path
        let directory = Path::new(path.as_str())
            .read_dir()
            .map_err(|_| MutantKrakenError::MutationGatheringError)?;

        // Iterate over entries in the directory
        for entry in directory {
            // Handle potential errors when reading directory entries
            let entry = entry.map_err(|_| MutantKrakenError::MutationGatheringError)?;
            let path = entry.path();

            // Skip processing if the entry corresponds to a specific directory
            if path
                .file_name()
                .ok_or(MutantKrakenError::MutationGatheringError)?
                .to_str()
                .ok_or(MutantKrakenError::MutationGatheringError)?
                == "mutant-kraken-dist"
            {
                continue;
            }

            // Recursively process subdirectories, except ignored ones. Only the
            // names below the project root are checked, never the root's own parents.
            if path.is_dir() {
                if path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    self.mutantkraken_config
                        .ignore
                        .ignore_directories
                        .iter()
                        .any(|d| d == n)
                }) {
                    continue;
                }
                self.get_files_from_directory(
                    path.to_str()
                        .ok_or(MutantKrakenError::MutationGatheringError)?
                        .to_string(),
                    existing_files,
                )?;
                continue;
            }

            // Skip files with extensions other than "kt"
            if path.extension() != Some("kt".as_ref()) {
                continue;
            }

            if self.is_file_ignored(&path)? {
                continue;
            }

            // Add the path to the list of existing files
            existing_files.push(
                path.to_str()
                    .ok_or(MutantKrakenError::Error(
                        "Failed to convert os str to string".into(),
                    ))?
                    .to_string(),
            );
        }

        Ok(())
    }
}

/// Directories never copied into a build copy: VCS data, Gradle caches and
/// outputs, and our own output folder.
const COPY_SKIP_DIRS: [&str; 5] = [".git", ".gradle", "build", "out", "mutant-kraken-dist"];

/// Recursively copies `dir` into `temp_dir`, skipping `COPY_SKIP_DIRS` and `extra_skip`.
/// `gradlew` and `gradlew.bat` are copied with `fs::copy` to keep their permissions.
/// Symlinked directories are never followed (that could loop forever): they are
/// skipped and logged. Symlinked files are copied as regular files.
fn create_temp_directory(dir: PathBuf, temp_dir: &Path, extra_skip: &[String]) -> Result<()> {
    for entry in dir.read_dir()? {
        let entry = entry?;
        let path = entry.path();
        let file_name = path
            .file_name()
            .ok_or(MutantKrakenError::ConversionError)?
            .to_str()
            .ok_or(MutantKrakenError::ConversionError)?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() && path.is_dir() {
            tracing::warn!("Not copying symlinked directory {}", path.display());
            continue;
        }
        if file_type.is_dir() {
            if COPY_SKIP_DIRS.contains(&file_name) || extra_skip.iter().any(|d| d == file_name) {
                continue;
            }
            let temp_dir = temp_dir.join(file_name);
            fs::create_dir(&temp_dir)?;
            create_temp_directory(path, &temp_dir, extra_skip)?;
        } else if path.is_file() {
            // fs::copy keeps permissions and follows symlinks to files
            fs::copy(&path, temp_dir.join(file_name))?;
        } else {
            tracing::warn!(
                "Not copying {} (broken symlink or special file)",
                path.display()
            );
        }
    }
    Ok(())
}

/// Restores `target` from `backup` when dropped, so the file is put back even if the
/// code in between returns early or panics (unwinding runs Drop).
struct RestoreGuard {
    backup: PathBuf,
    target: PathBuf,
}

impl Drop for RestoreGuard {
    fn drop(&mut self) {
        // No panic here: a panic in Drop while unwinding aborts the process.
        if let Err(err) = fs::copy(&self.backup, &self.target) {
            tracing::error!(
                "Failed to restore {} from {}: {}",
                self.target.display(),
                self.backup.display(),
                err
            );
        }
    }
}

/// Runs one mutant in the temp project `td`. The original file is restored on every
/// exit path, including a panic, by `RestoreGuard`.
fn run_mutant(
    td: &Path,
    project_path: &Path,
    mutation_dir: &Path,
    backup_dir: &Path,
    test_timeout: Duration,
    mutation: &mut Mutation,
) -> Result<()> {
    let file_name = Path::new(&mutation.file_name)
        .strip_prefix(project_path)
        .map_err(|e| MutantKrakenError::Error(format!("Failed to strip prefix: {}", e)))?
        .to_path_buf();
    let base_name = file_name
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            MutantKrakenError::Error(format!("Invalid file name: {}", file_name.display()))
        })?;
    let original_file_path = td.join(&file_name);
    let mutated_file_path = mutation_dir.join(format!("{}_{}", mutation.id, base_name));
    let _restore = RestoreGuard {
        backup: backup_dir.join(&file_name),
        target: original_file_path.clone(),
    };
    if let Err(err) = gradle::run(
        &td.to_path_buf(),
        &mutated_file_path,
        &original_file_path,
        mutation,
        test_timeout,
    ) {
        // gradle::run reports a compile error as Ok with BuildFailed already set, so an Err
        // here is a tool problem (IO, missing gradlew), not a build failure.
        tracing::error!(
            "Tool error while running mutant {} ({}): {}",
            mutation.id,
            mutation.file_name,
            err
        );
        mutation.result = MutationResult::Failed;
    }
    Ok(())
}

/// Backups mirror the project layout, keyed by path relative to the project root,
/// so same-named files in different packages do not overwrite each other.
fn backup_path_for(backup_dir: &Path, project_root: &Path, file: &Path) -> Result<PathBuf> {
    let relative = file
        .strip_prefix(project_root)
        .map_err(|_| MutantKrakenError::MutationBuildTestError)?;
    Ok(backup_dir.join(relative))
}

fn create_mutation_chucks(
    file_mutations: &HashMap<String, FileMutations>,
    build_threads: usize,
) -> Vec<Vec<Mutation>> {
    // Merge all mutants into one vector
    let all_mutations: Vec<Mutation> = file_mutations
        .values()
        .flat_map(|fm| fm.mutations.clone())
        .collect();

    // Partition the mutations into chunks
    let chunk_size = all_mutations.len().div_ceil(build_threads.max(1)).max(1);
    let chunks: Vec<Vec<Mutation>> = all_mutations
        .chunks(chunk_size)
        .map(|c| c.to_vec())
        .collect();
    chunks
}

fn new_parser() -> Result<tree_sitter::Parser> {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_kotlin::language())
        .map_err(|e| MutantKrakenError::Error(format!("Error while setting language: {}", e)))?;
    Ok(parser)
}

fn create_progress_bar(num_mutations: usize) -> Result<Arc<ProgressBar>> {
    let progress_bar = Arc::new(ProgressBar::new(num_mutations as u64));
    progress_bar.set_style(
        ProgressStyle::default_bar()
            .template(
                "[{elapsed_precise}] {bar:40.cyan/blue} {pos:>7}/{len:7} {msg} - Running tests...",
            )
            .map_err(|e| MutantKrakenError::Error(e.to_string()))?
            .progress_chars("=> "),
    );
    Ok(progress_bar)
}

/// Returns `src` with `m`'s byte span replaced by its new operator. Every other
/// byte is kept as is, so CRLF line endings and a missing or present trailing
/// newline survive. With `comment` set, the mutation comment goes on its own
/// lines above the line where the mutation starts, using the file's line ending.
fn apply_mutation(src: &str, m: &Mutation, comment: bool) -> String {
    let mut out = String::with_capacity(src.len() + m.new_op.len());
    out.push_str(&src[..m.start_byte]);
    out.push_str(&m.new_op);
    out.push_str(&src[m.end_byte..]);
    if comment {
        let line_start = src[..m.start_byte].rfind('\n').map_or(0, |i| i + 1);
        let mut text = format!("{}\n", m);
        if src.contains("\r\n") {
            text = text.replace('\n', "\r\n");
        }
        out.insert_str(line_start, &text);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use uuid::Uuid;

    use crate::mutation_tool::test_util::*;

    use super::*;

    #[test]
    fn test_parallel_parsing_gives_same_mutations_as_sequential() {
        let sources: Vec<String> = (0..8)
            .map(|i| format!("fun f{i}(a: Int, b: Int): Int {{ return a + b * {i} - (a / 2) }}\nfun g{i}(x: Boolean) = !x && true\n"))
            .collect();
        let find = |src: &String| {
            let tree = new_parser().unwrap().parse(src, None).unwrap();
            // The random mutation id is left out of the comparison
            // New operators come out in random order, so sort before comparing
            let mut out: Vec<_> = [
                MutationOperators::ArithmeticReplacementOperator,
                MutationOperators::UnaryRemovalOperator,
                MutationOperators::LogicalReplacementOperator,
            ]
            .iter()
            .flat_map(|op| op.find_mutation(&tree, &"f.kt".to_string(), "f.kt", 42))
            .map(|m| (m.start_byte, m.end_byte, m.line_number, m.new_op))
            .collect();
            out.sort();
            out
        };
        let sequential: Vec<_> = sources.iter().map(find).collect();
        let parallel: Vec<_> = std::thread::scope(|s| {
            let hs: Vec<_> = sources
                .iter()
                .map(|src| s.spawn(move || find(src)))
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert_eq!(sequential, parallel);
        assert!(sequential.iter().all(|m| !m.is_empty()));
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mk_{}_{}", name, Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn gradle_tool_error_is_failed_not_build_failed() {
        let project = scratch("err_project");
        let td = scratch("err_td");
        let dirs = scratch("err_dirs");
        // No gradlew in `td`, so gradle::run returns Err.
        fs::write(td.join("F.kt"), "fun f() {}").unwrap();
        fs::write(dirs.join("F.kt"), "fun f() {}").unwrap();
        let mut m = Mutation::new(
            0,
            1,
            "a".into(),
            "b".into(),
            1,
            MutationOperators::ArithmeticReplacementOperator,
            project.join("F.kt").to_string_lossy().into_owned(),
        );
        run_mutant(&td, &project, &dirs, &dirs, Duration::from_secs(1), &mut m).unwrap();
        assert_eq!(m.result, MutationResult::Failed);
    }

    #[test]
    fn restore_guard_restores_file_on_panic() {
        let dir = std::env::temp_dir().join(format!("mk-guard-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let backup = dir.join("backup.kt");
        let target = dir.join("target.kt");
        fs::write(&backup, "original").unwrap();
        fs::write(&target, "mutated").unwrap();
        let res = std::panic::catch_unwind(|| {
            let _g = super::RestoreGuard {
                backup: backup.clone(),
                target: target.clone(),
            };
            fs::write(&target, "mutated again").unwrap();
            panic!("boom");
        });
        assert!(res.is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "original");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn copy_skips_heavy_and_ignored_dirs() {
        let src = scratch("copy_src");
        let dst = scratch("copy_dst");
        for d in [
            ".git",
            ".gradle",
            "build",
            "out",
            "mutant-kraken-dist",
            "custom",
            "gradle/wrapper",
            "src",
        ] {
            fs::create_dir_all(src.join(d)).unwrap();
            fs::write(src.join(d).join("f.txt"), "x").unwrap();
        }
        fs::write(src.join("gradlew"), "x").unwrap();
        let extra = vec!["custom".to_string()];
        super::create_temp_directory(src.clone(), &dst, &extra).unwrap();
        for d in [
            ".git",
            ".gradle",
            "build",
            "out",
            "mutant-kraken-dist",
            "custom",
        ] {
            assert!(!dst.join(d).exists(), "{d} should be skipped");
        }
        assert!(dst.join("src/f.txt").exists());
        assert!(dst.join("gradle/wrapper/f.txt").exists());
        assert!(dst.join("gradlew").exists());
        fs::remove_dir_all(src).unwrap();
        fs::remove_dir_all(dst).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn copy_does_not_follow_symlink_loop() {
        let src = scratch("loop_src");
        let dst = scratch("loop_dst");
        fs::create_dir_all(src.join("a")).unwrap();
        fs::write(src.join("a/real.kt"), "x").unwrap();
        std::os::unix::fs::symlink(&src, src.join("a/loop")).unwrap();
        std::os::unix::fs::symlink(src.join("a/real.kt"), src.join("a/link.kt")).unwrap();
        super::create_temp_directory(src.clone(), &dst, &[]).unwrap();
        assert!(dst.join("a/real.kt").exists());
        assert!(dst.join("a/link.kt").is_file());
        assert!(!dst.join("a/loop").exists());
        fs::remove_dir_all(src).unwrap();
        fs::remove_dir_all(dst).unwrap();
    }

    #[test]
    fn chunk_count_follows_build_threads() {
        let m = || {
            Mutation::new(
                0,
                1,
                "a".into(),
                "b".into(),
                1,
                MutationOperators::ArithmeticReplacementOperator,
                "f.kt".into(),
            )
        };
        let mut fm = HashMap::new();
        fm.insert(
            "f.kt".to_string(),
            FileMutations {
                mutations: (0..10).map(|_| m()).collect(),
            },
        );
        for threads in [1, 2, 3, 10] {
            assert_eq!(create_mutation_chucks(&fm, threads).len(), threads);
        }
        assert_eq!(create_mutation_chucks(&fm, 0).len(), 1);
        assert!(create_mutation_chucks(&HashMap::new(), 4).is_empty());
    }

    fn create_temp_directory(file_contents: &str) -> (Uuid, String) {
        let mutation_test_id = Uuid::new_v4();
        let file_id = format!("./{}/{}.kt", mutation_test_id, mutation_test_id);
        let output_directory = format!("./{}/mutations/", mutation_test_id);
        // Create temp output directory
        fs::create_dir_all(&output_directory).unwrap();
        // Add test files to directory
        fs::write(file_id, file_contents).unwrap();

        (mutation_test_id, output_directory)
    }

    fn find_kt(root: &Path) -> Vec<String> {
        let (id, out) = create_temp_directory("fun main() {}");
        let tool = create_mutator_with_specific_operators(id, out, vec![]);
        let mut files = vec![];
        tool.get_files_from_directory(root.to_string_lossy().to_string(), &mut files)
            .unwrap();
        remove_directory(id);
        files
    }

    #[test]
    fn project_under_ignored_named_parent_is_still_found() {
        let root = scratch("k7_parent").join("build").join("myapp");
        fs::create_dir_all(root.join("src/main/kotlin")).unwrap();
        fs::write(root.join("src/main/kotlin/A.kt"), "fun a() {}").unwrap();
        let files = find_kt(&root);
        assert_eq!(files.len(), 1, "{files:?}");
        assert!(files[0].ends_with("A.kt"));
    }

    #[test]
    fn ignored_dir_inside_project_is_still_skipped() {
        let root = scratch("k7_inner").join("myapp");
        fs::create_dir_all(root.join("src/main/kotlin")).unwrap();
        fs::create_dir_all(root.join("build/generated")).unwrap();
        fs::write(root.join("src/main/kotlin/A.kt"), "fun a() {}").unwrap();
        fs::write(root.join("build/generated/G.kt"), "fun g() {}").unwrap();
        let files = find_kt(&root);
        assert_eq!(files.len(), 1, "{files:?}");
        assert!(files[0].ends_with("A.kt"));
    }

    #[test]
    fn test_test_source_sets_are_ignored_by_default() {
        let (id, out) = create_temp_directory("fun main() {}");
        let tool = create_mutator_with_specific_operators(id, out, vec![]);
        for p in [
            "src/test/kotlin/TestUtils.kt",
            "app/src/androidTest/kotlin/Helper.kt",
            "lib/src/testFixtures/kotlin/Fixture.kt",
            "src/commonTest/kotlin/Helper.kt",
        ] {
            assert!(
                tool.is_file_ignored(Path::new(p)).unwrap(),
                "{p} should be ignored"
            );
        }
        for p in [
            "src/main/kotlin/Utils.kt",
            "src/main/kotlin/test/Utils.kt",
            "src/commonMain/kotlin/Utils.kt",
        ] {
            assert!(
                !tool.is_file_ignored(Path::new(p)).unwrap(),
                "{p} should not be ignored"
            );
        }
        remove_directory(id);
    }

    fn dry_run_tool(root: &Path, out: &Path, dry_run: bool) -> MutationTool {
        MutationTool::new(
            MutationCommandConfig {
                path: root.to_string_lossy().to_string(),
                seed: Some(7),
                threshold: Some(90.0),
                dry_run,
            },
            MutantKrakenConfig::default(),
            out.to_string_lossy().to_string(),
            vec![
                MutationOperators::ArithmeticReplacementOperator,
                MutationOperators::LogicalReplacementOperator,
            ],
            false,
        )
        .unwrap()
    }

    #[test]
    fn csv_has_killed_by_as_last_column_joined_with_semicolons() {
        let root = scratch("csv_killed_by");
        let out = scratch("csv_killed_by_out");
        let tool = dry_run_tool(&root, &out, false);
        let mut killed = mutation_at("val a = 1 + 2", "+", "-", 1);
        killed.result = MutationResult::Killed;
        killed.killed_by = vec!["T.a".to_string(), "T.b".to_string()];
        let survived = mutation_at("val a = 1 + 2", "+", "*", 1);
        tool.save_results(&vec![killed, survived]).unwrap();
        let text = fs::read_to_string(out.join("output.csv")).unwrap();
        let mut lines = text.lines();
        assert!(lines.next().unwrap().ends_with(",result,killed_by"));
        assert!(lines.next().unwrap().ends_with(",T.a;T.b"));
        assert!(lines.next().unwrap().ends_with(','));
    }

    #[test]
    fn dry_run_lists_mutants_without_gradle_and_ids_match_a_real_run() {
        // No gradlew anywhere: a real run would fail at the Gradle pre-flight.
        let root = scratch("dry_run");
        fs::write(
            root.join("A.kt"),
            "fun f(a: Int, b: Int, c: Boolean) = if (c && a > 1) a + b else a - b\n",
        )
        .unwrap();
        let out = root.join("mutant-kraken-dist");
        fs::create_dir_all(&out).unwrap();

        let mut dry = dry_run_tool(&root, &out, true);
        assert_eq!(dry.mutate().unwrap(), None);
        assert!(out.join("mutations/mutations.json").exists());
        assert!(!out.join("backups").exists());
        assert!(!out.join("temp").exists());
        for f in ["output.csv", "report.html", "mutation-report.json"] {
            assert!(!out.join(f).exists(), "{f} must not be written");
        }

        // The gather step of a normal run, same seed, gives the same ids.
        let out2 = root.join("dist2");
        fs::create_dir_all(&out2).unwrap();
        let mut real = dry_run_tool(&root, &out2, false);
        let mut files = real.get_files_from_project().unwrap();
        let gathered = real.gather_mutations_per_file(&mut files).unwrap();
        let mut real_ids: Vec<_> = gathered
            .values()
            .flat_map(|fm| fm.mutations.iter().map(|m| m.id.clone()))
            .collect();
        real_ids.sort();

        let json: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(out.join("mutations/mutations.json")).unwrap(),
        )
        .unwrap();
        let mut dry_ids: Vec<String> = json
            .as_object()
            .unwrap()
            .values()
            .flat_map(|v| v["mutations"].as_array().unwrap())
            .map(|m| m["id"].as_str().unwrap().to_string())
            .collect();
        dry_ids.sort();
        assert!(!dry_ids.is_empty());
        assert_eq!(dry_ids, real_ids);
        // One mutant file per mutant
        let n = fs::read_dir(out.join("mutations")).unwrap().count();
        assert_eq!(n, dry_ids.len() + 1); // + mutations.json
        let summary = DryRunSummary::new(&gathered, 7);
        assert_eq!(summary.files, 1);
        assert_eq!(summary.mutants, dry_ids.len());
        assert_eq!(summary.per_operator.values().sum::<usize>(), dry_ids.len());
    }

    fn remove_directory(mutation_test_id: Uuid) {
        fs::remove_dir_all(format!("./{}", mutation_test_id)).unwrap()
    }

    fn create_mutator_with_specific_operators(
        mutation_test_id: Uuid,
        output_directory: String,
        operators: Vec<MutationOperators>,
    ) -> MutationTool {
        MutationTool::new(
            MutationCommandConfig {
                path: format!("./{}", mutation_test_id),
                seed: None,
                threshold: None,
                dry_run: false,
            },
            MutantKrakenConfig::default(),
            output_directory,
            operators,
            false,
        )
        .unwrap()
    }

    fn get_mutated_file_name(file_name: &str, m: &Mutation, output_directory: String) -> PathBuf {
        Path::new(&output_directory).join("mutations").join(format!(
            "{}_{}",
            m.id,
            Path::new(&file_name).file_name().unwrap().to_str().unwrap()
        ))
    }

    fn assert_all_mutation_files_were_created(
        mutator: &mut MutationTool,
        mutation_test_id: Uuid,
        output_directory: String,
    ) {
        let fm = mutator
            .gather_mutations_per_file(&mut mutator.get_files_from_project().unwrap())
            .unwrap();
        mutator.generate_mutations_per_file(&fm).unwrap();
        // Check that the mutated files were created
        for (file_name, fm) in fm {
            for m in fm.mutations.clone() {
                let mutated_file_name =
                    get_mutated_file_name(&file_name, &m, output_directory.clone());
                assert!(Path::new(mutated_file_name.to_str().unwrap()).exists());
            }
        }
        // Remove directory
        remove_directory(mutation_test_id);
    }

    fn assert_all_mutations_are_correct(
        mutator: &mut MutationTool,
        mutation_test_id: Uuid,
        output_directory: String,
    ) {
        let fm = mutator
            .gather_mutations_per_file(&mut mutator.get_files_from_project().unwrap())
            .unwrap();
        mutator.generate_mutations_per_file(&fm).unwrap();
        // Check that the mutated files were created
        for (file_name, fm) in fm {
            for m in fm.mutations {
                let mutated_file_name =
                    get_mutated_file_name(&file_name, &m, output_directory.clone());
                let mut_file = fs::read_to_string(mutated_file_name)
                    .unwrap()
                    .as_bytes()
                    .to_vec();
                let new_op_len = m.new_op.as_bytes().len();
                let mut_range = m.start_byte..(m.start_byte + new_op_len);
                // Checks that the mutated file does not have the same contents as the original file
                // Print out strings
                assert_eq!(m.new_op.as_bytes().to_vec(), mut_file[mut_range].to_vec());
            }
        }
        // Remove contents in temp directory
        remove_directory(mutation_test_id);
    }

    // #[test]
    // fn test_tool_exists_if_no_mutable_files_found() {
    //     todo!()
    // }

    // #[test]
    // fn test_tool_exists_if_no_mutations_are_made() {
    //     todo!()
    // }

    #[test]
    fn test_mutate_arithmetic_mutated_files_exist() {
        let (mutation_test_id, output_directory) = create_temp_directory(KOTLIN_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::ArithmeticReplacementOperator],
        );
        assert_all_mutation_files_were_created(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_arithmetic_mutations_are_correct() {
        let (mutation_test_id, output_directory) = create_temp_directory(KOTLIN_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::ArithmeticReplacementOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_assignment_mutated_files_exist() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_ASSIGNMENT_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::AssignmentReplacementOperator],
        );
        assert_all_mutation_files_were_created(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_assignment_mutations_are_correct() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_ASSIGNMENT_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::AssignmentReplacementOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_logical_mutated_files_exist() {
        let (mutation_test_id, output_directory) = create_temp_directory(KOTLIN_LOGICAL_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::LogicalReplacementOperator],
        );
        assert_all_mutation_files_were_created(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_logical_mutations_are_correct() {
        let (mutation_test_id, output_directory) = create_temp_directory(KOTLIN_LOGICAL_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::LogicalReplacementOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_relational_mutated_files_exist() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_RELATIONAL_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::RelationalReplacementOperator],
        );
        assert_all_mutation_files_were_created(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_relational_mutations_are_correct() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_RELATIONAL_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::RelationalReplacementOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_unary_mutated_files_exist() {
        let (mutation_test_id, output_directory) = create_temp_directory(KOTLIN_UNARY_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::UnaryReplacementOperator],
        );
        assert_all_mutation_files_were_created(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_unary_mutations_are_correct() {
        let (mutation_test_id, output_directory) = create_temp_directory(KOTLIN_UNARY_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::UnaryReplacementOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_unary_removal_mutated_files_exist() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_UNARY_REMOVAL_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::UnaryRemovalOperator],
        );
        assert_all_mutation_files_were_created(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_unary_removal_mutations_are_correct() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_UNARY_REMOVAL_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::UnaryRemovalOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_null_assertion_mutated_files_exist() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_TEST_NULL_ASSERTION_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::NotNullAssertionOperator],
        );
        assert_all_mutation_files_were_created(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_no_null_assertion_mutations_are_correct() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_TEST_NULL_ASSERTION_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::NotNullAssertionOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_elvis_mutated_files_exist() {
        let (mutation_test_id, output_directory) = create_temp_directory(KOTLIN_ELVIS_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::ElvisRemoveOperator],
        );
        assert_all_mutation_files_were_created(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_elvis_remove_mutations_are_correct() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_ELVIS_LITERAL_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::ElvisRemoveOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_elvis_literal_change_mutations_are_correct() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_ELVIS_LITERAL_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::ElvisLiteralChangeOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_elvis_literal_change_files_exist() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_ELVIS_LITERAL_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::ElvisLiteralChangeOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_literal_change_mutations_are_correct() {
        let (mutation_test_id, output_directory) = create_temp_directory(KOTLIN_LITERAL_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::LiteralChangeOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_literal_remove_mutations_files_exist() {
        let (mutation_test_id, output_directory) = create_temp_directory(KOTLIN_LITERAL_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::LiteralChangeOperator],
        );
        assert_all_mutation_files_were_created(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_exception_change_mutations_are_correct() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_EXCEPTION_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::ExceptionChangeOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_exception_change_mutations_file_exist() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_EXCEPTION_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::ExceptionChangeOperator],
        );
        assert_all_mutation_files_were_created(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_mutate_when_branch_remove_mutations_are_correct() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_WHEN_EXPRESSION_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::WhenRemoveBranchOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_when_branch_remove_mutations_files_exist() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_WHEN_EXPRESSION_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::WhenRemoveBranchOperator],
        );
        assert_all_mutation_files_were_created(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_label_remove_mutations_are_correct() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_LABEL_REMOVING_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::RemoveLabelOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_label_remove_mutations_files_exist() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_LABEL_REMOVING_TEST_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::RemoveLabelOperator],
        );
        assert_all_mutation_files_were_created(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_functional_binary_replacement_mutations_are_correct() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_FUNCTIONAL_BINARY_REPLACEMENT_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::FunctionalBinaryReplacementOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_functional_binary_replacement_mutations_files_exist() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_FUNCTIONAL_BINARY_REPLACEMENT_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::FunctionalBinaryReplacementOperator],
        );
        assert_all_mutation_files_were_created(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_functional_replacement_mutations_are_correct() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_FUNCTIONAL_REPLACEMENT_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::FunctionalReplacementOperator],
        );
        assert_all_mutations_are_correct(&mut mutator, mutation_test_id, output_directory);
    }

    #[test]
    fn test_copy_files_keeps_same_named_files_apart() {
        let (id, output_directory) = create_temp_directory("fun a() {}");
        let root = format!("./{}", id);
        let (a, b) = (
            format!("{}/a/Utils.kt", root),
            format!("{}/b/Utils.kt", root),
        );
        fs::create_dir_all(format!("{}/a", root)).unwrap();
        fs::create_dir_all(format!("{}/b", root)).unwrap();
        fs::write(&a, "package a").unwrap();
        fs::write(&b, "package b").unwrap();
        let mutator = create_mutator_with_specific_operators(
            id,
            output_directory,
            vec![MutationOperators::FunctionalReplacementOperator],
        );
        let file_mutations: HashMap<String, FileMutations> = [&a, &b]
            .iter()
            .map(|f| (f.to_string(), FileMutations { mutations: vec![] }))
            .collect();

        mutator.copy_files(&file_mutations).unwrap();

        let root_path = Path::new(&mutator.mutate_config.path);
        for (src, want) in [(&a, "package a"), (&b, "package b")] {
            let backup = backup_path_for(&mutator.backup_dir, root_path, Path::new(src)).unwrap();
            assert_eq!(fs::read_to_string(backup).unwrap(), want);
        }
        remove_directory(id);
    }

    #[test]
    fn test_functional_replacement_mutations_files_exist() {
        let (mutation_test_id, output_directory) =
            create_temp_directory(KOTLIN_FUNCTIONAL_REPLACEMENT_CODE);
        let mut mutator = create_mutator_with_specific_operators(
            mutation_test_id,
            output_directory.clone(),
            vec![MutationOperators::FunctionalReplacementOperator],
        );
        assert_all_mutation_files_were_created(&mut mutator, mutation_test_id, output_directory);
    }

    fn mutation_at(src: &str, old: &str, new: &str, line: usize) -> Mutation {
        let start = src.find(old).unwrap();
        Mutation::new(
            start,
            start + old.len(),
            new.into(),
            old.into(),
            line,
            MutationOperators::ArithmeticReplacementOperator,
            "f.kt".into(),
        )
    }

    #[test]
    fn apply_mutation_keeps_crlf_and_trailing_newline() {
        let src = "val a = 1\r\nval b = a + 2\r\n";
        let m = mutation_at(src, "+", "-", 2);
        assert_eq!(
            apply_mutation(src, &m, false),
            "val a = 1\r\nval b = a - 2\r\n"
        );
    }

    #[test]
    fn apply_mutation_keeps_lf_and_missing_trailing_newline() {
        let with_nl = "val a = 1\nval b = a + 2\n";
        let m = mutation_at(with_nl, "+", "-", 2);
        assert_eq!(
            apply_mutation(with_nl, &m, false),
            "val a = 1\nval b = a - 2\n"
        );
        let without = "val a = 1\nval b = a + 2";
        let m = mutation_at(without, "+", "-", 2);
        assert_eq!(
            apply_mutation(without, &m, false),
            "val a = 1\nval b = a - 2"
        );
    }

    #[test]
    fn apply_mutation_comment_goes_above_mutated_line() {
        let src = "val a = 1\r\nval b = a + 2\r\n";
        let m = mutation_at(src, "+", "-", 2);
        let out = apply_mutation(src, &m, true);
        assert!(out.starts_with("val a = 1\r\n\r\n            /**"));
        assert!(out.ends_with("*/\r\nval b = a - 2\r\n"));
        assert!(!out.replace("\r\n", "").contains('\n'));
        assert!(out.contains("Line number: 2\r\n"));
    }

    #[test]
    fn non_utf8_kt_file_is_skipped_and_the_rest_still_mutates() {
        let root = scratch("non_utf8");
        let good = root.join("A.kt");
        let bad = root.join("Bad.kt");
        fs::write(&good, "fun f(a: Int, b: Int) = a + b\n").unwrap();
        fs::write(&bad, [0x66u8, 0x75, 0x6e, 0xff, 0xfe, 0x0a]).unwrap();
        let out = root.join("mutant-kraken-dist");
        fs::create_dir_all(&out).unwrap();

        let mut tool = dry_run_tool(&root, &out, true);
        let mut files = vec![
            good.to_string_lossy().to_string(),
            bad.to_string_lossy().to_string(),
        ];
        let gathered = tool.gather_mutations_per_file(&mut files).unwrap();
        assert_eq!(gathered.len(), 1);
        assert!(gathered.contains_key(&files[0]));
    }

    #[test]
    fn invalid_ignore_regex_is_an_error_not_a_panic() {
        let root = scratch("bad_regex");
        let out = root.join("mutant-kraken-dist");
        let mut tool = dry_run_tool(&root, &out, true);
        tool.mutantkraken_config.ignore.ignore_files = vec!["(".to_string()];
        let err = tool.is_file_ignored(Path::new("A.kt")).unwrap_err();
        assert!(err.to_string().contains("Invalid ignore pattern"));
    }
}

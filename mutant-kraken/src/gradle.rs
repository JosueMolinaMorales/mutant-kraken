use std::{
    fs,
    io::Read,
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::Duration,
};
use wait_timeout::ChildExt;

use crate::{
    error::{MutantKrakenError, Result},
    mutation_tool::{Mutation, MutationResult},
};

#[derive(PartialEq, Eq)]
pub enum GradleCommand<'a> {
    Assemble,
    Test(Option<&'a str>),
}

impl<'a> ToString for GradleCommand<'a> {
    fn to_string(&self) -> String {
        match *self {
            GradleCommand::Assemble => "assemble".to_string(),
            GradleCommand::Test(_) => "test".to_string(),
        }
    }
}

pub fn build_project_success(path: &PathBuf) -> Result<bool> {
    let res = build_gradle_command(path, GradleCommand::Assemble)?
        .wait()
        .map_err(|e| MutantKrakenError::Error(format!("Failed to run gradle command: {}", e)))?;
    Ok(res.success())
}

pub fn project_tests_pass(path: &PathBuf) -> Result<bool> {
    let res = build_gradle_command(path, GradleCommand::Test(None))?
        .wait()
        .map_err(|e| MutantKrakenError::Error(format!("Failed to run gradle command: {}", e)))?;
    Ok(res.success())
}

/// Run the gradle commands, assemble and test
/// This will check to see if there is a gradlew file in the root of the directory
pub fn run(
    config_path: &PathBuf,
    mutated_file_path: &PathBuf,
    original_file_path: &PathBuf,
    mutation: &mut Mutation,
) -> Result<()> {
    // Check to see if gradlew exists in the root of the directory
    if !config_path.join("gradlew").exists() {
        return Err(MutantKrakenError::Error(
            "gradlew does not exist at the root of this project".into(),
        ));
    }
    // Copy the mutated file to the original file
    // Write the bytes rather than fs::copy: copy can keep the source mtime (clonefile on
    // macOS), and Gradle treats a file with the same size and mtime as unchanged. With no
    // `clean` per mutant, that would skip recompiling the mutant.
    fs::write(original_file_path, fs::read(mutated_file_path)?)?;

    // Compile the project first, skip if compilation fails
    let res = build_gradle_command(config_path, GradleCommand::Assemble)?
        .wait_with_output()
        .map_err(|e| MutantKrakenError::Error(format!("Failed to run gradle command: {}", e)))?;

    if !res.status.success() {
        tracing::info!("Build failed for: {}", mutated_file_path.display());
        mutation.result = MutationResult::BuildFailed;
        // Log the error
        tracing::info!("Error: {}", String::from_utf8_lossy(&res.stderr));
        return Ok(());
    }

    let filter = original_file_path
        .file_name()
        .ok_or(MutantKrakenError::ConversionError)?
        .to_str()
        .ok_or(MutantKrakenError::ConversionError)?
        .strip_suffix(".kt")
        .ok_or(MutantKrakenError::ConversionError)?;

    let mut child_process = build_gradle_command(config_path, GradleCommand::Test(Some(filter)))?;
    tracing::debug!("Running test for mutation: {}", mutated_file_path.display());
    // Will need to keep an eye on this timeout. The reason its here is because of infinite loops that
    // can occur from the mutations.
    let res = match child_process.wait_timeout(Duration::from_secs(120)) {
        Ok(Some(status)) => status,
        Ok(None) => {
            child_process.kill().map_err(|e| {
                MutantKrakenError::Error(format!("Failed to kill child process: {}", e))
            })?;
            tracing::error!("Test timed out for: {}", mutated_file_path.display());

            mutation.result = MutationResult::Timeout;
            return Ok(());
        }
        Err(e) => {
            tracing::error!("Test failed: {}", e);
            child_process.kill().map_err(|e| {
                MutantKrakenError::Error(format!("Failed to kill child process: {}", e))
            })?;
            mutation.result = MutationResult::Failed;
            return Ok(());
        }
    };
    if !res.success() {
        // A filter that matches no test makes gradle fail with "No tests found".
        // That is not a kill, so mark it Failed (see bug 8 for a better handling).
        let mut stderr = String::new();
        if let Some(mut e) = child_process.stderr.take() {
            let _ = e.read_to_string(&mut stderr);
        }
        if stderr.contains("No tests found") {
            tracing::warn!("No tests found for filter `{}`Test", filter);
            mutation.result = MutationResult::Failed;
            return Ok(());
        }
    }
    if res.success() {
        tracing::info!("Mutant survived for file: {}", mutated_file_path.display());
        mutation.result = MutationResult::Survived;
    } else {
        tracing::info!("Mutant killed for file: {}", mutated_file_path.display());
        mutation.result = MutationResult::Killed;
    }
    Ok(())
}

/// Builds the gradle arguments (without the program) for a command
fn gradle_args(command: &GradleCommand) -> Vec<String> {
    let mut args = vec![];
    if cfg!(windows) {
        args.append(&mut ["/C".into(), "gradlew.bat".into()].to_vec())
    }
    args.push(command.to_string());
    if let GradleCommand::Test(Some(filter)) = command {
        args.append(&mut ["--tests".to_string(), format!("{}Test", filter)].to_vec())
    }
    args.append(&mut ["--parallel".to_string(), "--quiet".to_string()].to_vec());
    args
}

// Builds the gradle command to be ran
fn build_gradle_command(config_path: &PathBuf, command: GradleCommand) -> Result<Child> {
    let mut cmd = if cfg!(unix) {
        Command::new("./gradlew")
    } else if cfg!(windows) {
        Command::new("cmd")
    } else {
        panic!("Unsupported OS");
    };
    cmd.args(gradle_args(&command))
        .current_dir(config_path)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| MutantKrakenError::Error(format!("Failed to run gradle command: {}", e)))
}

#[cfg(test)]
mod test {
    use super::*;
    const KOTLIN_CODE_DIR: &str = "./tests/kotlin-test-projects";

    #[test]
    fn test_args_include_tests_filter_when_present() {
        let args = gradle_args(&GradleCommand::Test(Some("Calculator")));
        let i = args
            .iter()
            .position(|a| a == "--tests")
            .expect("--tests missing");
        assert_eq!(args[i + 1], "CalculatorTest");
        assert!(args.contains(&"test".to_string()));
    }

    /// No `clean` per mutant (it throws away incremental compile), but the
    /// separate assemble step stays so a compile error is BuildFailed, not Killed.
    #[test]
    fn test_mutant_run_commands_have_no_clean_and_assemble_before_test() {
        let tasks: Vec<String> = [
            GradleCommand::Assemble,
            GradleCommand::Test(Some("Calculator")),
        ]
        .iter()
        .map(|c| {
            gradle_args(c)
                .into_iter()
                .find(|a| !a.starts_with('/') && a != "gradlew.bat")
                .unwrap()
        })
        .collect();
        assert_eq!(tasks, ["assemble", "test"]);
    }

    #[test]
    fn test_args_omit_tests_filter_when_absent() {
        let args = gradle_args(&GradleCommand::Test(None));
        assert!(!args.contains(&"--tests".to_string()));
    }
    #[test]
    #[should_panic(expected = "gradlew does not exist at the root of this project")]
    fn test() {
        run(
            &PathBuf::from(KOTLIN_CODE_DIR).join("no-gradle-project"),
            &PathBuf::new(),
            &PathBuf::new(),
            &mut Mutation::new(
                0,
                0,
                "new_op".into(),
                "old_op".into(),
                0,
                crate::mutation_tool::MutationOperators::ArithmeticReplacementOperator,
                "file_name".into(),
            ),
        )
        .unwrap()
    }

    #[test]
    fn run_mutations_should_all_pass() {
        let dir = PathBuf::from(KOTLIN_CODE_DIR)
            .join("mutations")
            .read_dir()
            .unwrap();
        let file_backup = include_str!(
            "../tests/kotlin-test-projects/kotlin-project/src/main/kotlin/Calculator.kt"
        );
        for entry in dir {
            let entry = entry.unwrap().path();
            let mut mutation = Mutation::new(
                0,
                0,
                "new_op".into(),
                "old_op".into(),
                0,
                crate::mutation_tool::MutationOperators::ArithmeticReplacementOperator,
                "file_name".into(),
            );
            run(
                &PathBuf::from(KOTLIN_CODE_DIR).join("kotlin-project"),
                &entry,
                &PathBuf::from(
                    "./tests/kotlin-test-projects/kotlin-project/src/main/kotlin/Calculator.kt",
                ),
                &mut mutation,
            )
            .unwrap();
            // Reset File
            fs::write(
                &PathBuf::from(
                    "./tests/kotlin-test-projects/kotlin-project/src/main/kotlin/Calculator.kt",
                ),
                file_backup,
            )
            .unwrap();
            // Get File Name
            let file_name = entry
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .strip_suffix(".kt")
                .unwrap();
            let expected = match file_name {
                "BuildFails" => MutationResult::BuildFailed,
                "Killed" => MutationResult::Killed,
                "Survived" => MutationResult::Survived,
                _ => unreachable!(),
            };
            assert_eq!(expected, mutation.result, "Failed for: {}", file_name)
        }
    }
}

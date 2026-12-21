use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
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

impl<'a> std::fmt::Display for GradleCommand<'a> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            GradleCommand::Assemble => f.write_str("assemble"),
            GradleCommand::Test(_) => f.write_str("test"),
        }
    }
}

pub fn build_project_success(path: &PathBuf) -> Result<bool> {
    let res = build_gradle_command(path, GradleCommand::Assemble)?
        .wait_with_output()
        .map_err(|e| MutantKrakenError::Error(format!("Failed to run gradle command: {}", e)))?;
    Ok(res.status.success())
}

pub fn project_tests_pass(path: &PathBuf) -> Result<bool> {
    let res = build_gradle_command(path, GradleCommand::Test(None))?
        .wait_with_output()
        .map_err(|e| MutantKrakenError::Error(format!("Failed to run gradle command: {}", e)))?;
    Ok(res.status.success())
}

/// Run the gradle commands, assemble and test
/// This will check to see if there is a gradlew file in the root of the directory.
/// `test_timeout` bounds the test run; on expiry the whole gradle process group is killed.
pub fn run(
    config_path: &PathBuf,
    mutated_file_path: &PathBuf,
    original_file_path: &PathBuf,
    mutation: &mut Mutation,
    test_timeout: Duration,
) -> Result<()> {
    // Check to see if gradlew exists in the root of the directory
    if !config_path.join("gradlew").exists() {
        return Err(MutantKrakenError::Error(
            "gradlew does not exist at the root of this project".into(),
        ));
    }
    // Validate the file name before running Gradle. A non-.kt path is a tool error, not a
    // compile failure: the caller maps any Err to BuildFailed, so mark it Failed here instead.
    let Some(filter) = original_file_path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".kt"))
    else {
        tracing::error!(
            "Not a .kt file, skipping mutation: {}",
            original_file_path.display()
        );
        mutation.result = MutationResult::Failed;
        return Ok(());
    };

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

    // Drop results of the previous mutant so only this run's XML is classified.
    let results_dir = test_results_dir(config_path);
    let _ = fs::remove_dir_all(&results_dir);

    let child_process = build_gradle_command(config_path, GradleCommand::Test(Some(filter)))?;
    tracing::debug!("Running test for mutation: {}", mutated_file_path.display());
    // The timeout is here because of infinite loops that mutations can cause.
    let (status, stderr) = match wait_drained(child_process, test_timeout) {
        Ok(Finished::Exited { status, stderr }) => (status, stderr),
        Ok(Finished::TimedOut) => {
            tracing::error!("Test timed out for: {}", mutated_file_path.display());
            mutation.result = MutationResult::Timeout;
            return Ok(());
        }
        Err(e) => {
            tracing::error!("Test failed: {}", e);
            mutation.result = MutationResult::Failed;
            return Ok(());
        }
    };

    let failing = failing_tests(&results_dir);
    mutation.result = classify(status.success(), &failing);
    if mutation.result == MutationResult::Killed {
        mutation.killed_by = failing.clone();
    }
    match mutation.result {
        MutationResult::Survived => {
            tracing::info!("Mutant survived for file: {}", mutated_file_path.display())
        }
        MutationResult::Killed => tracing::info!(
            "Mutant killed for file: {} (failing: {})",
            mutated_file_path.display(),
            failing.join(", ")
        ),
        _ => tracing::warn!(
            "Gradle exited with {} but no test failed for filter `{}Test` (build/daemon error, OOM or no tests found); marked Failed. stderr: {}",
            status,
            filter,
            stderr
        ),
    }
    Ok(())
}

/// Exit 0 is Survived. A non-zero exit is Killed only if a test actually failed;
/// any other non-zero exit (OOM, daemon crash, "No tests found") is Failed.
fn classify(success: bool, failing_tests: &[String]) -> MutationResult {
    if success {
        MutationResult::Survived
    } else if failing_tests.is_empty() {
        MutationResult::Failed
    } else {
        MutationResult::Killed
    }
}

fn test_results_dir(project: &Path) -> PathBuf {
    project.join("build").join("test-results").join("test")
}

/// Names (`class.test`) of the test cases that have a `<failure>` or `<error>` in the
/// JUnit XML files of `dir`.
fn failing_tests(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return vec![];
    };
    let mut failing = vec![];
    for path in entries.flatten().map(|e| e.path()) {
        if path.extension().and_then(|e| e.to_str()) == Some("xml") {
            if let Ok(xml) = fs::read_to_string(&path) {
                failing.extend(failing_tests_in_xml(&xml));
            }
        }
    }
    failing
}

// shortcut: plain text scan, not an XML parser; fine for Gradle's fixed JUnit XML layout.
fn failing_tests_in_xml(xml: &str) -> Vec<String> {
    let mut failing = vec![];
    for chunk in xml.split("<testcase").skip(1) {
        let Some(head_end) = chunk.find('>') else {
            continue;
        };
        let head = &chunk[..head_end];
        if head.ends_with('/') {
            continue; // self-closing: the test passed
        }
        let body = &chunk[head_end..chunk.find("</testcase>").unwrap_or(chunk.len())];
        if body.contains("<failure") || body.contains("<error") {
            let name = xml_attr(head, "name").unwrap_or_default();
            failing.push(match xml_attr(head, "classname") {
                Some(class) => format!("{}.{}", class, name),
                None => name,
            });
        }
    }
    failing
}

fn xml_attr(head: &str, attr: &str) -> Option<String> {
    let key = format!(" {}=\"", attr);
    let from = head.find(&key)? + key.len();
    let value = &head[from..from + head[from..].find('"')?];
    Some(
        value
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

enum Finished {
    Exited { status: ExitStatus, stderr: String },
    TimedOut,
}

/// Waits for `child` for at most `timeout`, reading stdout and stderr in threads so a
/// chatty child never blocks on a full pipe. On timeout the whole process group is killed.
fn wait_drained(mut child: Child, timeout: Duration) -> std::io::Result<Finished> {
    let out = drain(child.stdout.take(), 0);
    let err = drain(child.stderr.take(), 64 * 1024);
    match child.wait_timeout(timeout) {
        Ok(Some(status)) => {
            // A leaked grandchild may keep the pipe open, so do not wait for EOF forever.
            let stderr = err.recv_timeout(Duration::from_secs(5)).unwrap_or_default();
            let _ = out.recv_timeout(Duration::from_secs(5));
            Ok(Finished::Exited {
                status,
                stderr: String::from_utf8_lossy(&stderr).into_owned(),
            })
        }
        Ok(None) => {
            kill_process_tree(&mut child);
            Ok(Finished::TimedOut)
        }
        Err(e) => {
            kill_process_tree(&mut child);
            Err(e)
        }
    }
}

/// Reads `r` to EOF on a thread and sends back the first `keep` bytes.
fn drain<R: Read + Send + 'static>(r: Option<R>, keep: usize) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut kept = Vec::new();
        if let Some(mut r) = r {
            let mut buf = [0u8; 8192];
            while let Ok(n) = r.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let take = n.min(keep.saturating_sub(kept.len()));
                kept.extend_from_slice(&buf[..take]);
            }
        }
        let _ = tx.send(kept);
    });
    rx
}

/// Kills the child and everything it started (wrapper, daemon, test JVM), then reaps it.
fn kill_process_tree(child: &mut Child) {
    #[cfg(unix)]
    {
        // The child leads its own process group (see `spawn_in_group`), so pgid == pid.
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Spawns `cmd` with piped output, as the leader of a new process group on Unix so the
/// whole tree can be killed later. On Windows `taskkill /T` walks the tree instead.
fn spawn_in_group(cmd: &mut Command) -> std::io::Result<Child> {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(cmd, 0);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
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
        return Err(MutantKrakenError::Error("Unsupported OS".into()));
    };
    spawn_in_group(cmd.args(gradle_args(&command)).current_dir(config_path))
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
            Duration::from_secs(120),
        )
        .unwrap()
    }

    fn copy_dir(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let dest = to.join(e.file_name());
            if e.path().is_dir() {
                copy_dir(&e.path(), &dest);
            } else {
                // fs::copy keeps the permissions, so gradlew stays executable
                fs::copy(e.path(), dest).unwrap();
            }
        }
    }

    #[test]
    fn run_mutations_should_all_pass() {
        let dir = PathBuf::from(KOTLIN_CODE_DIR)
            .join("mutations")
            .read_dir()
            .unwrap();
        // Run in a temp copy so the checked-in fixture stays clean
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("kotlin-project");
        copy_dir(
            &PathBuf::from(KOTLIN_CODE_DIR).join("kotlin-project"),
            &project,
        );
        let calculator = project.join("src/main/kotlin/Calculator.kt");
        let file_backup = fs::read_to_string(&calculator).unwrap();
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
                &project,
                &entry,
                &calculator,
                &mut mutation,
                Duration::from_secs(120),
            )
            .unwrap();
            // Reset File
            fs::write(&calculator, &file_backup).unwrap();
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

    const FAILED_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuite name="CalculatorTest" tests="3" skipped="0" failures="1" errors="1">
  <testcase name="adds" classname="CalculatorTest" time="0.001"/>
  <testcase name="subtracts &amp; more" classname="CalculatorTest" time="0.002">
    <failure message="expected: &lt;1&gt;" type="AssertionError">trace</failure>
  </testcase>
  <testcase name="divides" classname="CalculatorTest" time="0.003">
    <error message="boom" type="ArithmeticException">trace</error>
  </testcase>
  <system-out><![CDATA[<failure not a real one>]]></system-out>
</testsuite>"#;

    #[test]
    fn test_xml_names_failing_tests_only() {
        assert_eq!(
            failing_tests_in_xml(FAILED_XML),
            ["CalculatorTest.subtracts & more", "CalculatorTest.divides"]
        );
    }

    #[test]
    fn test_xml_all_passing_has_no_failures() {
        let xml = r#"<testsuite><testcase name="a" classname="C"/><testcase name="b" classname="C"></testcase></testsuite>"#;
        assert!(failing_tests_in_xml(xml).is_empty());
    }

    #[test]
    fn test_classify() {
        let one = vec!["C.t".to_string()];
        // exit 0 -> Survived, whatever the XML says
        assert_eq!(classify(true, &[]), MutationResult::Survived);
        // non-zero with a failing test -> Killed
        assert_eq!(classify(false, &one), MutationResult::Killed);
        // non-zero without a failing test (OOM, daemon crash, no tests found) -> Failed
        assert_eq!(classify(false, &[]), MutationResult::Failed);
    }

    #[test]
    fn test_killed_mutant_keeps_failing_test_names() {
        let failing = failing_tests_in_xml(FAILED_XML);
        let mut m = Mutation::new(
            0,
            1,
            "-".to_string(),
            "+".to_string(),
            1,
            crate::mutation_tool::MutationOperators::ArithmeticReplacementOperator,
            "A.kt".to_string(),
        );
        m.result = classify(false, &failing);
        if m.result == MutationResult::Killed {
            m.killed_by = failing;
        }
        assert_eq!(
            m.killed_by,
            ["CalculatorTest.subtracts & more", "CalculatorTest.divides"]
        );
    }

    #[test]
    fn test_failing_tests_reads_xml_dir_and_missing_dir() {
        let dir = std::env::temp_dir().join(format!("mk-junit-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("TEST-CalculatorTest.xml"), FAILED_XML).unwrap();
        fs::write(
            dir.join("ignored.txt"),
            "<testcase name=\"x\"><failure/></testcase>",
        )
        .unwrap();
        assert_eq!(failing_tests(&dir).len(), 2);
        fs::remove_dir_all(&dir).unwrap();
        assert!(failing_tests(&dir).is_empty());
    }

    #[cfg(unix)]
    fn sh(script: &str) -> Child {
        spawn_in_group(Command::new("sh").args(["-c", script])).unwrap()
    }

    /// A child writing 300 KB to each pipe used to block forever (pipe buffer ~64 KB).
    #[cfg(unix)]
    #[test]
    fn test_pipe_drain_child_writing_more_than_128kb_finishes() {
        let child = sh("head -c 300000 /dev/zero >&2; head -c 300000 /dev/zero; exit 3");
        match wait_drained(child, Duration::from_secs(20)).unwrap() {
            Finished::Exited { status, stderr } => {
                assert_eq!(status.code(), Some(3));
                assert_eq!(stderr.len(), 64 * 1024); // kept the head only
            }
            Finished::TimedOut => panic!("a chatty child must not time out"),
        }
    }

    /// Timeout must kill the grandchild too, not only the direct child.
    #[cfg(unix)]
    #[test]
    fn test_timeout_kills_whole_process_group() {
        let pid_file = std::env::temp_dir().join(format!("mk-pid-{}", std::process::id()));
        let child = sh(&format!(
            "sleep 60 & echo $! > {}; wait",
            pid_file.display()
        ));
        let res = wait_drained(child, Duration::from_millis(1500)).unwrap();
        assert!(matches!(res, Finished::TimedOut));
        let pid = fs::read_to_string(&pid_file).unwrap().trim().to_string();
        fs::remove_file(&pid_file).unwrap();
        thread::sleep(Duration::from_millis(300));
        let alive = Command::new("kill")
            .args(["-0", &pid])
            .output()
            .unwrap()
            .status
            .success();
        assert!(!alive, "grandchild sleep {} survived the timeout", pid);
    }
}

#[cfg(test)]
mod tool_error_tests {
    use super::*;
    use crate::mutation_tool::MutationOperators;

    #[test]
    fn non_kt_file_is_failed_not_build_failed() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("gradlew"), "").unwrap();
        let mutated = dir.path().join("mutated.txt");
        let original = dir.path().join("Calculator.txt");
        fs::write(&mutated, "x").unwrap();
        fs::write(&original, "y").unwrap();
        let mut mutation = Mutation::new(
            0,
            1,
            "+".into(),
            "-".into(),
            1,
            MutationOperators::ArithmeticReplacementOperator,
            "Calculator.txt".into(),
        );
        let res = run(
            &dir.path().to_path_buf(),
            &mutated,
            &original,
            &mut mutation,
            Duration::from_secs(1),
        );
        assert!(res.is_ok());
        assert_eq!(mutation.result, MutationResult::Failed);
        // Rejected before the mutated file was copied over the original.
        assert_eq!(fs::read_to_string(&original).unwrap(), "y");
    }
}

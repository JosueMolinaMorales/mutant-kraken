use assert_cmd::prelude::*;
use mutant_kraken::{config::MutantKrakenConfig, mutation_tool::MutationOperators};
use std::{fs, path::Path, process::Command};

#[test]
fn test_tool_runs_correctly() {
    // Set the config
    let mut config = MutantKrakenConfig::default();
    config.general.operators = vec![
        MutationOperators::ArithmeticReplacementOperator,
        MutationOperators::AssignmentReplacementOperator,
    ];
    // Run in a temp copy so the checkout stays clean and parallel runs don't collide
    let tmp = tempfile::tempdir().unwrap();
    let demo = tmp.path().join("demo");
    copy_dir(Path::new("tests/kotlin-test-projects/demo"), &demo);
    // Create or replace the config file
    fs::write(
        demo.join("mutantkraken.config.json"),
        serde_json::to_string(&config).unwrap(),
    )
    .unwrap();

    let mut cmd = Command::cargo_bin("mutant-kraken").expect("Could not find mutant-kraken binary");

    // Create command
    cmd.arg("mutate").arg(&demo);

    // Assert that the command runs successfully
    cmd.assert().success();

    let dir_path = demo.join("mutant-kraken-dist");
    // Assert that mutant-kraken-dist was created
    assert!(dir_path.exists());
    // Assert that the backups directory was created and that the backup file exists
    let backup_path = dir_path.join("backups");
    assert!(backup_path.exists());
    // Get the files in the backups directory
    // Backups mirror the project layout (keyed by relative path), so count recursively
    let backup_files = count_files(&backup_path);
    // Get the files in the mutations directory
    let real_files = fs::read_dir(demo.join("src/main/kotlin")).unwrap();
    // Assert that the number of files in the backups directory is the same as the number of files in the mutations directory
    assert_eq!(backup_files, real_files.count());

    // Assert that the logs directory was created and that the log file exists
    let log_path = dir_path.join("logs");
    assert!(log_path.exists());
    assert!(log_path.join("mutant-kraken.log").exists());
    // Assert that the mutations directory was created and that the mutations file exists
    let mutations_path = dir_path.join("mutations");
    assert!(mutations_path.exists());
    let mutation_files = fs::read_dir(mutations_path).unwrap();
    assert!(mutation_files.count() > 0);
    // Assert that the output.csv file was created
    let output_path = dir_path.join("output.csv");
    assert!(output_path.exists());
    // Assert that the report.html file was created
    let report_path = dir_path.join("report.html");
    assert!(report_path.exists());
}

fn count_files(dir: &Path) -> usize {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| if p.is_dir() { count_files(&p) } else { 1 })
        .sum()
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

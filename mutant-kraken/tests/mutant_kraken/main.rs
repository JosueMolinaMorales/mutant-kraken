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
    // Assert that the SARIF report was created and parses
    let sarif: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir_path.join("mutation-report.sarif")).unwrap())
            .unwrap();
    assert_eq!(sarif["version"], "2.1.0");
}

/// Same seed, same project: mutations.json must be byte-identical across runs, even though
/// HashMap order changes per process. (Dry run, so no Gradle. output.csv, report.html and
/// mutation-report.json use the same sorted list.)
#[test]
fn test_same_seed_gives_same_mutations_json() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("edge-cases");
    copy_dir(Path::new("tests/kotlin-test-projects/edge-cases"), &project);
    let run = || {
        Command::cargo_bin("mutant-kraken")
            .expect("Could not find mutant-kraken binary")
            .args(["mutate", "--dry-run", "--seed", "7"])
            .arg(&project)
            .assert()
            .success();
        fs::read(project.join("mutant-kraken-dist/mutations/mutations.json")).unwrap()
    };
    let first = run();
    assert!(!first.is_empty());
    for _ in 0..4 {
        assert_eq!(first, run());
    }
}

/// Edge cases: same-named files, a test helper, a sealed `when`, an infinite loop,
/// an inline function and a default argument. Uses the fixture's own config
/// (3 operators, 30 s per-mutant timeout) to stay fast.
#[test]
fn test_edge_cases_fixture() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("edge-cases");
    copy_dir(Path::new("tests/kotlin-test-projects/edge-cases"), &project);

    Command::cargo_bin("mutant-kraken")
        .expect("Could not find mutant-kraken binary")
        .arg("mutate")
        .arg(&project)
        .assert()
        .success();

    let dist = project.join("mutant-kraken-dist");

    // Rows of output.csv as (file path with `/` separators, result)
    let mut reader = csv::Reader::from_path(dist.join("output.csv")).unwrap();
    let rows: Vec<(String, String)> = reader
        .records()
        .map(|r| {
            let r = r.unwrap();
            (r[1].replace('\\', "/"), r[6].to_string())
        })
        .collect();
    // Results of the mutants in files whose path ends with `suffix`
    let in_file = |suffix: &str| -> Vec<String> {
        rows.iter()
            .filter(|(f, _)| f.ends_with(suffix))
            .map(|(_, r)| r.clone())
            .collect()
    };

    // Both Util.kt files got mutants and their own backup
    assert!(!in_file("src/main/kotlin/a/Util.kt").is_empty());
    assert!(!in_file("src/main/kotlin/b/Util.kt").is_empty());
    assert!(dist.join("backups/src/main/kotlin/a/Util.kt").is_file());
    assert!(dist.join("backups/src/main/kotlin/b/Util.kt").is_file());
    assert_eq!(count_files(&dist.join("backups")), 5);

    // Nothing under src/test is mutated, in output.csv or mutations.json
    assert!(rows.iter().all(|(f, _)| !f.contains("/src/test/")));
    let mutations: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dist.join("mutations/mutations.json")).unwrap())
            .unwrap();
    let files: Vec<String> = mutations
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.replace('\\', "/"))
        .collect();
    assert_eq!(files.len(), 5, "mutated files: {files:?}");
    assert!(files.iter().all(|f| !f.contains("/src/test/")));

    // The loop mutants hit the per-mutant timeout
    assert!(in_file("Loops.kt").contains(&"Timeout".to_string()));

    // Removing a `when` branch of the sealed class breaks the build: BuildFailed
    assert!(in_file("Shapes.kt").contains(&"BuildFailed".to_string()));

    // Inline function and default argument files are mutated
    assert!(!in_file("Inline.kt").is_empty());

    // No tool errors
    assert!(rows.iter().all(|(_, r)| r != "Failed"), "rows: {rows:?}");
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

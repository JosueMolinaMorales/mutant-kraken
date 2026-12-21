//! Writes `mutation-report.json` in the Stryker mutation-testing-report-schema format
//! (<https://github.com/stryker-mutator/mutation-testing-elements/tree/master/packages/report-schema>).
//! The file can be opened with the mutation-testing-elements HTML viewer or uploaded to the
//! Stryker dashboard.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Value};

use crate::error::{MutantKrakenError, Result};
use crate::mutation_tool::{Mutation, MutationResult};

const SCHEMA_VERSION: &str = "2";
// Stryker's default colour bands, used when no --threshold / general.threshold is set.
const THRESHOLD_HIGH: u32 = 80;
const THRESHOLD_LOW: u32 = 60;

/// Report thresholds `(high, low)`. With a user threshold, `low` is that value (rounded) so
/// the viewer shows a score below it as failing, and `high` is at least `low`.
pub fn thresholds(user: Option<f64>) -> (u32, u32) {
    match user {
        None => (THRESHOLD_HIGH, THRESHOLD_LOW),
        Some(t) => {
            let low = t.round().clamp(0.0, 100.0) as u32;
            (THRESHOLD_HIGH.max(low), low)
        }
    }
}

fn status(result: &MutationResult) -> &'static str {
    match result {
        MutationResult::Killed => "Killed",
        MutationResult::Survived => "Survived",
        MutationResult::Timeout => "Timeout",
        MutationResult::BuildFailed => "CompileError",
        MutationResult::Failed => "RuntimeError",
        MutationResult::InProgress => "Pending",
    }
}

/// Converts a byte offset into a 1-based `{line, column}`. Lines break at `\n` only, so the
/// `\r` of a CRLF ending stays at the end of its line. The column counts chars, not bytes.
pub(crate) fn position(source: &str, byte: usize) -> Value {
    let mut byte = byte.min(source.len());
    while !source.is_char_boundary(byte) {
        byte -= 1;
    }
    let before = &source[..byte];
    let line = before.matches('\n').count() + 1;
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let column = before[line_start..].chars().count() + 1;
    json!({ "line": line, "column": column })
}

fn mutant_json(source: &str, m: &Mutation) -> Value {
    let mut v = json!({
        "id": m.id,
        "mutatorName": m.mutation_type.to_string(),
        "replacement": m.new_op,
        "location": {
            "start": position(source, m.start_byte),
            "end": position(source, m.end_byte),
        },
        "status": status(&m.result),
    });
    if !m.killed_by.is_empty() {
        v["killedBy"] = json!(m.killed_by);
    }
    v
}

/// Builds the report. `read` returns the original text of a file by the path stored in the
/// mutation. Files that cannot be read are left out.
pub(crate) fn build_report(
    project_root: &Path,
    mutations: &[Mutation],
    (high, low): (u32, u32),
    read: impl Fn(&str) -> Option<String>,
) -> Value {
    let mut by_file: BTreeMap<&str, Vec<&Mutation>> = BTreeMap::new();
    for m in mutations {
        by_file.entry(m.file_name.as_str()).or_default().push(m);
    }
    let mut files = serde_json::Map::new();
    for (path, ms) in by_file {
        let Some(source) = read(path) else {
            tracing::warn!("Stryker report: cannot read {path}, skipping it");
            continue;
        };
        let rel = Path::new(path)
            .strip_prefix(project_root)
            .unwrap_or(Path::new(path))
            .to_string_lossy()
            .replace('\\', "/");
        let mutants: Vec<Value> = ms.iter().map(|m| mutant_json(&source, m)).collect();
        files.insert(
            rel,
            json!({ "language": "kotlin", "source": source, "mutants": mutants }),
        );
    }
    json!({
        "schemaVersion": SCHEMA_VERSION,
        "thresholds": { "high": high, "low": low },
        "files": files,
    })
}

/// The report for a finished run, reading the sources from disk. `mutation-report.json` and
/// `report.html` are both written from this one value.
pub fn report_for_run(
    project_root: &Path,
    mutations: &[Mutation],
    threshold: Option<f64>,
) -> Value {
    build_report(project_root, mutations, thresholds(threshold), |p| {
        std::fs::read_to_string(p).ok()
    })
}

/// Writes `<output_dir>/mutation-report.json`.
pub fn write_report(output_dir: &Path, report: &Value) -> Result<()> {
    let text = serde_json::to_string_pretty(report).map_err(|e| {
        MutantKrakenError::Error(format!("Error while building Stryker report: {e}"))
    })?;
    std::fs::write(output_dir.join("mutation-report.json"), text).map_err(|e| {
        MutantKrakenError::Error(format!("Error while writing mutation-report.json: {e}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mutation_tool::MutationOperators;

    fn mutation(start: usize, end: usize, new_op: &str, result: MutationResult) -> Mutation {
        let mut m = Mutation::new(
            start,
            end,
            new_op.to_string(),
            "x".to_string(),
            1,
            MutationOperators::ArithmeticReplacementOperator,
            "/proj/src/A.kt".to_string(),
        );
        m.result = result;
        m
    }

    // Line 1 ends in CRLF. Line 2 has a 2-byte char (é) before the operator.
    const SRC: &str = "val a = 1\r\nval é = a + 2\r\n";

    #[test]
    fn locations_and_statuses() {
        let plus = SRC.find('+').unwrap();
        let use_a = SRC.find("= a").unwrap() + 2;
        let all = [
            (MutationResult::Killed, "Killed"),
            (MutationResult::Survived, "Survived"),
            (MutationResult::Timeout, "Timeout"),
            (MutationResult::BuildFailed, "CompileError"),
            (MutationResult::Failed, "RuntimeError"),
            (MutationResult::InProgress, "Pending"),
        ];
        let mut ms = vec![mutation(plus, plus + 1, "-", MutationResult::Killed)];
        ms.push(mutation(0, 3, "var", MutationResult::Survived));
        ms.push(mutation(use_a, use_a + 1, "b", MutationResult::Timeout));
        ms.extend(all.iter().map(|(r, _)| mutation(0, 1, "q", r.clone())));
        let report = build_report(Path::new("/proj"), &ms, thresholds(None), |_| {
            Some(SRC.to_string())
        });

        let file = &report["files"]["src/A.kt"];
        assert_eq!(file["language"], "kotlin");
        assert_eq!(file["source"], SRC);
        let mutants = file["mutants"].as_array().unwrap();
        assert_eq!(mutants.len(), ms.len());

        // `+` is on line 2; "val é = a " is 10 chars, so column 11. Bytes would give 12.
        let p = mutants.iter().find(|m| m["replacement"] == "-").unwrap();
        assert_eq!(p["status"], "Killed");
        assert_eq!(p["mutatorName"], "ArithmeticReplacementOperator");
        assert_eq!(p["location"]["start"], json!({"line": 2, "column": 11}));
        assert_eq!(p["location"]["end"], json!({"line": 2, "column": 12}));
        assert_eq!(p["id"].as_str().unwrap().len(), 12);

        let first = mutants.iter().find(|m| m["replacement"] == "var").unwrap();
        assert_eq!(first["location"]["start"], json!({"line": 1, "column": 1}));
        assert_eq!(first["location"]["end"], json!({"line": 1, "column": 4}));

        // The `a` after `=` on line 2 sits at char column 9.
        let b = mutants.iter().find(|m| m["replacement"] == "b").unwrap();
        assert_eq!(b["location"]["start"], json!({"line": 2, "column": 9}));

        let q: Vec<_> = mutants.iter().filter(|m| m["replacement"] == "q").collect();
        for (m, (_, want)) in q.iter().zip(all.iter()) {
            assert_eq!(m["status"], *want);
        }
    }

    #[test]
    fn killed_by_is_written_only_when_set() {
        let mut killed = mutation(0, 1, "-", MutationResult::Killed);
        killed.killed_by = vec!["CalcTest.adds".to_string(), "CalcTest.subs".to_string()];
        let survived = mutation(0, 1, "+", MutationResult::Survived);
        let r = build_report(
            Path::new("/proj"),
            &[killed, survived],
            thresholds(None),
            |_| Some(SRC.to_string()),
        );
        let ms = r["files"]["src/A.kt"]["mutants"].as_array().unwrap();
        let k = ms.iter().find(|m| m["replacement"] == "-").unwrap();
        assert_eq!(k["killedBy"], json!(["CalcTest.adds", "CalcTest.subs"]));
        let s = ms.iter().find(|m| m["replacement"] == "+").unwrap();
        assert!(s.get("killedBy").is_none());
    }

    #[test]
    fn end_after_crlf_is_next_line() {
        // End of line 1 incl. CRLF is the start of line 2.
        assert_eq!(position(SRC, 11), json!({"line": 2, "column": 1}));
        // A byte inside a char rounds down instead of panicking.
        assert_eq!(position(SRC, SRC.find('é').unwrap() + 1)["column"], 5);
    }

    #[test]
    fn has_required_schema_keys() {
        let plus = SRC.find('+').unwrap();
        let ms = [mutation(plus, plus + 1, "-", MutationResult::Killed)];
        let r = build_report(Path::new("/proj"), &ms, thresholds(None), |_| {
            Some(SRC.to_string())
        });
        // Required by mutation-testing-report-schema.json (schemaVersion 2).
        assert_eq!(r["schemaVersion"], "2");
        assert!(r["thresholds"]["high"].is_u64() && r["thresholds"]["low"].is_u64());
        let f = &r["files"]["src/A.kt"];
        assert!(f["language"].is_string() && f["source"].is_string());
        let m = &f["mutants"][0];
        for k in ["id", "mutatorName", "location", "status"] {
            assert!(!m[k].is_null(), "missing {k}");
        }
        for k in ["start", "end"] {
            assert!(m["location"][k]["line"].as_u64().unwrap() >= 1);
            assert!(m["location"][k]["column"].as_u64().unwrap() >= 1);
        }
    }

    #[test]
    fn unreadable_file_is_skipped() {
        let ms = [mutation(0, 1, "-", MutationResult::Killed)];
        let report = build_report(Path::new("/proj"), &ms, thresholds(None), |_| None);
        assert!(report["files"].as_object().unwrap().is_empty());
    }

    #[test]
    fn thresholds_follow_user_value() {
        assert_eq!(thresholds(None), (80, 60));
        assert_eq!(thresholds(Some(70.4)), (80, 70));
        assert_eq!(thresholds(Some(90.0)), (90, 90));
        assert_eq!(thresholds(Some(0.0)), (80, 0));
    }
}

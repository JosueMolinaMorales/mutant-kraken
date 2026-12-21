//! Writes `mutation-report.sarif` (SARIF 2.1.0) so surviving mutants show up in GitHub code
//! scanning and as pull request annotations. Only Survived (warning) and Timeout (note)
//! mutants are reported. Killed, BuildFailed and Failed ones are not findings.
//! Spec: <https://docs.oasis-open.org/sarif/sarif/v2.1.0/sarif-v2.1.0.html>

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Value};

use crate::error::{MutantKrakenError, Result};
use crate::mutation_tool::{Mutation, MutationOperators, MutationResult};
use crate::stryker::position;

const SCHEMA: &str = "https://json.schemastore.org/sarif-2.1.0.json";
const REPO: &str = "https://github.com/JosueMolinaMorales/mutant-kraken";
const FINGERPRINT_KEY: &str = "mutantKrakenId/v1";

/// Every operator with what a surviving mutant of that kind means. The match is exhaustive,
/// so a new operator will not compile until it gets a rule here (and in `ALL`).
fn describe(op: &MutationOperators) -> (&'static str, &'static str) {
    use MutationOperators::*;
    match op {
        ArithmeticReplacementOperator => ("Arithmetic operator replaced", "An arithmetic operator (+, -, *, /, %) was swapped for another and no test failed. The result of this calculation is not checked by any test."),
        UnaryRemovalOperator => ("Unary operator removed", "A unary operator (such as ! or -) was removed and no test failed. No test depends on this sign or negation."),
        LogicalReplacementOperator => ("Logical operator replaced", "A logical operator (&& or ||) was swapped and no test failed. No test covers the case where the two sides of this condition differ."),
        RelationalReplacementOperator => ("Relational operator replaced", "A comparison (<, <=, >, >=, ==, !=) was changed and no test failed. Boundary values of this comparison are not tested."),
        AssignmentReplacementOperator => ("Assignment operator replaced", "An assignment operator (=, +=, -=, ...) was swapped and no test failed. The value stored here is not checked by any test."),
        UnaryReplacementOperator => ("Unary operator replaced", "A unary operator (++ or --, or a sign) was swapped and no test failed. No test depends on the direction of this change."),
        NotNullAssertionOperator => ("Not-null assertion replaced", "A not-null assertion (!!) was changed and no test failed. No test covers the null case of this value."),
        ElvisRemoveOperator => ("Elvis operator removed", "An elvis operator (?:) and its fallback were removed and no test failed. The fallback value is never needed by any test."),
        ElvisLiteralChangeOperator => ("Elvis fallback literal changed", "The literal after an elvis operator (?:) was changed and no test failed. No test checks the fallback value."),
        LiteralChangeOperator => ("Literal changed", "A literal value (number, string or boolean) was changed and no test failed. No test checks this exact value."),
        ExceptionChangeOperator => ("Thrown exception changed", "The type of an exception that is thrown was changed and no test failed. No test checks which exception is thrown here."),
        WhenRemoveBranchOperator => ("When branch removed", "A branch of a `when` was removed and no test failed. No test takes this branch."),
        RemoveLabelOperator => ("Label removed", "A label on break, continue or return was removed and no test failed. No test depends on which loop or function this jumps out of."),
        FunctionalBinaryReplacementOperator => ("Collection call replaced (first/last, find/findLast)", "A call such as first() or find() was swapped for its opposite (last(), findLast()) and no test failed. No test depends on which element is picked."),
        FunctionalReplacementOperator => ("Collection call replaced (any/all/none, forEach/map/filter)", "A call such as any(), all() or forEach() was swapped for a sibling and no test failed. No test depends on how this collection is processed."),
    }
}

const ALL: [MutationOperators; 15] = {
    use MutationOperators::*;
    [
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
};

fn rules() -> Vec<Value> {
    ALL.iter()
        .map(|op| {
            let (short, help) = describe(op);
            json!({
                "id": op.to_string(),
                "name": op.to_string(),
                "shortDescription": { "text": short },
                "fullDescription": { "text": help },
                "help": { "text": help },
                "defaultConfiguration": { "level": "warning" },
            })
        })
        .collect()
}

fn change(m: &Mutation) -> String {
    if m.new_op.is_empty() {
        format!("Removing `{}`", m.old_op)
    } else {
        format!("Changing `{}` to `{}`", m.old_op, m.new_op)
    }
}

fn result_json(rel: &str, source: &str, m: &Mutation) -> Option<Value> {
    let (level, what) = match m.result {
        MutationResult::Survived => ("warning", "did not fail any test."),
        MutationResult::Timeout => ("note", "made the tests time out."),
        _ => return None,
    };
    let (s, e) = (position(source, m.start_byte), position(source, m.end_byte));
    let rule_index = ALL.iter().position(|o| *o == m.mutation_type)?;
    Some(json!({
        "ruleId": m.mutation_type.to_string(),
        "ruleIndex": rule_index,
        "level": level,
        "message": { "text": format!("{} here {} (mutant {})", change(m), what, m.id) },
        "locations": [{
            "physicalLocation": {
                "artifactLocation": { "uri": rel, "uriBaseId": "%SRCROOT%" },
                "region": {
                    "startLine": s["line"],
                    "startColumn": s["column"],
                    "endLine": e["line"],
                    "endColumn": e["column"],
                },
            },
        }],
        "partialFingerprints": { FINGERPRINT_KEY: m.id },
    }))
}

/// Builds the log. `read` returns the original text of a file by the path stored in the
/// mutation. Files that cannot be read are left out.
pub(crate) fn build_sarif(
    project_root: &Path,
    mutations: &[Mutation],
    read: impl Fn(&str) -> Option<String>,
) -> Value {
    let mut by_file: BTreeMap<&str, Vec<&Mutation>> = BTreeMap::new();
    for m in mutations {
        if matches!(m.result, MutationResult::Survived | MutationResult::Timeout) {
            by_file.entry(m.file_name.as_str()).or_default().push(m);
        }
    }
    let mut results = Vec::new();
    for (path, mut ms) in by_file {
        let Some(source) = read(path) else {
            tracing::warn!("SARIF report: cannot read {path}, skipping it");
            continue;
        };
        let rel = Path::new(path)
            .strip_prefix(project_root)
            .unwrap_or(Path::new(path))
            .to_string_lossy()
            .replace('\\', "/");
        ms.sort_by(|a, b| (a.start_byte, &a.id).cmp(&(b.start_byte, &b.id)));
        results.extend(ms.into_iter().filter_map(|m| result_json(&rel, &source, m)));
    }
    json!({
        "$schema": SCHEMA,
        "version": "2.1.0",
        "runs": [{
            "tool": { "driver": {
                "name": "mutant-kraken",
                "version": env!("CARGO_PKG_VERSION"),
                "informationUri": REPO,
                "rules": rules(),
            } },
            "results": results,
        }],
    })
}

/// Writes `<output_dir>/mutation-report.sarif`, reading the sources from disk.
pub fn write_sarif(output_dir: &Path, project_root: &Path, mutations: &[Mutation]) -> Result<()> {
    let log = build_sarif(project_root, mutations, |p| std::fs::read_to_string(p).ok());
    let text = serde_json::to_string_pretty(&log)
        .map_err(|e| MutantKrakenError::Error(format!("Error while building SARIF: {e}")))?;
    std::fs::write(output_dir.join("mutation-report.sarif"), text).map_err(|e| {
        MutantKrakenError::Error(format!("Error while writing mutation-report.sarif: {e}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Line 1 ends in CRLF. Line 2 has a 2-byte char (é) before the operator.
    const SRC: &str = "val a = 1\r\nval é = a + 2\r\n";

    fn mutation(start: usize, end: usize, new_op: &str, result: MutationResult) -> Mutation {
        let mut m = Mutation::new(
            start,
            end,
            new_op.to_string(),
            "+".to_string(),
            2,
            MutationOperators::ArithmeticReplacementOperator,
            "/proj/src/A.kt".to_string(),
        );
        m.result = result;
        m
    }

    fn log(ms: &[Mutation]) -> Value {
        build_sarif(Path::new("/proj"), ms, |_| Some(SRC.to_string()))
    }

    #[test]
    fn shape_and_rules() {
        let l = log(&[]);
        assert_eq!(l["version"], "2.1.0");
        assert!(l["$schema"].as_str().unwrap().ends_with("sarif-2.1.0.json"));
        let d = &l["runs"][0]["tool"]["driver"];
        assert_eq!(d["name"], "mutant-kraken");
        assert_eq!(d["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(d["informationUri"], REPO);
        let rules = d["rules"].as_array().unwrap();
        assert_eq!(rules.len(), ALL.len());
        for (r, op) in rules.iter().zip(ALL.iter()) {
            assert_eq!(r["id"], op.to_string());
            assert!(r["shortDescription"]["text"].is_string());
            assert!(r["help"]["text"].is_string());
        }
        assert!(l["runs"][0]["results"].as_array().unwrap().is_empty());
    }

    #[test]
    fn survivor_has_region_message_and_fingerprint() {
        let plus = SRC.find('+').unwrap();
        let m = mutation(plus, plus + 1, "-", MutationResult::Survived);
        let l = log(std::slice::from_ref(&m));
        let results = l["runs"][0]["results"].as_array().unwrap();
        assert_eq!(results.len(), 1);
        let r = &results[0];
        assert_eq!(r["ruleId"], "ArithmeticReplacementOperator");
        assert_eq!(r["ruleIndex"], 0);
        assert_eq!(r["level"], "warning");
        let text = r["message"]["text"].as_str().unwrap();
        assert!(text.starts_with("Changing `+` to `-` here did not fail any test."));
        assert!(text.contains(&m.id));
        let loc = &r["locations"][0]["physicalLocation"];
        assert_eq!(loc["artifactLocation"]["uri"], "src/A.kt");
        assert_eq!(loc["artifactLocation"]["uriBaseId"], "%SRCROOT%");
        // CRLF on line 1 and the 2-byte é: char column 11, not byte column 12.
        assert_eq!(
            loc["region"],
            json!({"startLine": 2, "startColumn": 11, "endLine": 2, "endColumn": 12})
        );
        assert_eq!(r["partialFingerprints"][FINGERPRINT_KEY], m.id);
    }

    #[test]
    fn only_survived_and_timeout_are_reported() {
        let ms: Vec<Mutation> = [
            MutationResult::Killed,
            MutationResult::Survived,
            MutationResult::Timeout,
            MutationResult::BuildFailed,
            MutationResult::Failed,
            MutationResult::InProgress,
        ]
        .into_iter()
        .enumerate()
        .map(|(i, r)| mutation(i, i + 1, "-", r))
        .collect();
        let l = log(&ms);
        let levels: Vec<&str> = l["runs"][0]["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["level"].as_str().unwrap())
            .collect();
        assert_eq!(levels, ["warning", "note"]);
    }

    #[test]
    fn removal_message_and_unreadable_file() {
        let m = mutation(0, 1, "", MutationResult::Survived);
        let l = log(std::slice::from_ref(&m));
        let text = l["runs"][0]["results"][0]["message"]["text"]
            .as_str()
            .unwrap();
        assert!(text.starts_with("Removing `+` here"));
        let l = build_sarif(Path::new("/proj"), &[m], |_| None);
        assert!(l["runs"][0]["results"].as_array().unwrap().is_empty());
    }
}

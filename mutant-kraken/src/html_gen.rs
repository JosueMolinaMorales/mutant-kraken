//! Writes `report.html`: one file, no network. The page itself is `assets/report.html`; this
//! module only puts the run's data into it. The data is the same Stryker report value that
//! `mutation-report.json` is written from, plus a `run` block, so the two can never disagree.

use std::{
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::{json, Value};

use crate::error::{MutantKrakenError, Result};

const TEMPLATE: &str = include_str!("../assets/report.html");
const MARKER: &str = "/*DATA*/";

/// What the page shows about the run itself.
#[derive(Debug, Clone)]
pub struct RunInfo {
    pub seed: u64,
    /// The threshold in force (`--threshold`, else `general.threshold`).
    pub threshold: Option<f64>,
    /// Score colour bands `(high, low)`.
    pub bands: (u32, u32),
    pub started_at: SystemTime,
    pub duration: Duration,
    pub project: String,
    pub version: &'static str,
    /// Mutation score of the run, `None` when nothing was scorable.
    pub score: Option<f32>,
    /// The command to repeat this run, built from the user's own arguments.
    pub command: String,
}

impl RunInfo {
    fn to_json(&self) -> Value {
        json!({
            "project": self.project,
            "version": self.version,
            "seed": self.seed,
            "startedAt": format_utc(self.started_at),
            "durationMs": self.duration.as_millis() as u64,
            "threshold": self.threshold,
            "bands": { "high": self.bands.0, "low": self.bands.1 },
            "score": self.score,
            "command": self.command,
        })
    }
}

/// Last segment of the path the user gave. For `.` or `..` it is the real folder name.
pub fn project_name(path_arg: &str) -> String {
    let p = Path::new(path_arg);
    let name = match p.file_name() {
        Some(n) => Some(n.to_os_string()),
        None => p
            .canonicalize()
            .ok()
            .and_then(|c| c.file_name().map(|n| n.to_os_string())),
    };
    name.map_or_else(
        || path_arg.to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The command to repeat the run, from the user's own path argument (never an absolute path
/// the user did not type). `cli_threshold` is only the `--threshold` flag: a threshold from
/// the config file is read again by the rerun.
pub fn rerun_command(path_arg: &str, seed: u64, cli_threshold: Option<f64>) -> String {
    let mut command = format!(
        "mutant-kraken mutate {} --seed {seed}",
        shell_quote(path_arg)
    );
    if let Some(t) = cli_threshold {
        command.push_str(&format!(" --threshold {t}"));
    }
    command
}

/// Quotes a path for a POSIX shell only when it needs it.
fn shell_quote(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-./~+:@%=,".contains(c));
    if plain {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// `2026-12-21 14:53 UTC`. Days since the epoch to a calendar date (Howard Hinnant's
/// `civil_from_days`), so no date crate is needed.
fn format_utc(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        rem / 3600,
        rem % 3600 / 60
    )
}

/// The page as text. `</` becomes `<\/` and `<!--` becomes `<\u0021--` in the JSON, so source
/// code that contains `</script>` or `<!--` cannot end or confuse the data block.
pub fn render(report: &Value, run: &RunInfo) -> String {
    let data = json!({ "run": run.to_json(), "report": report });
    let data = data
        .to_string()
        .replace("</", "<\\/")
        .replace("<!--", "<\\u0021--");
    TEMPLATE.replacen(MARKER, &data, 1)
}

/// Writes `<dir>/report.html`.
pub fn build_html_page(report: &Value, run: &RunInfo, dir: &Path) -> Result<()> {
    std::fs::write(dir.join("report.html"), render(report, run))
        .map_err(|e| MutantKrakenError::Error(format!("Error while writing report.html: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mutation_tool::{
        mutation_score, Mutation, MutationOperators, MutationResult, MutationResult::*,
    };
    use crate::stryker::{build_report, thresholds};

    // 2025-12-21 14:13:00 UTC
    const SECS: u64 = 1766326380;
    const SRC: &str = "fun f(a: Int) = a + 1 // </script><!-- x\n";

    fn mutation(start: usize, end: usize, new_op: &str, result: MutationResult) -> Mutation {
        let mut m = Mutation::new(
            start,
            end,
            new_op.to_string(),
            "+".to_string(),
            1,
            MutationOperators::ArithmeticReplacementOperator,
            "/proj/src/A.kt".to_string(),
        );
        m.result = result;
        m
    }

    fn run_info(score: Option<f32>) -> RunInfo {
        RunInfo {
            seed: 42,
            threshold: Some(80.0),
            bands: thresholds(Some(80.0)),
            started_at: UNIX_EPOCH + Duration::from_secs(SECS),
            duration: Duration::from_millis(61_500),
            project: project_name("some dir/proj"),
            version: env!("CARGO_PKG_VERSION"),
            score,
            command: rerun_command("some dir/proj", 42, Some(80.0)),
        }
    }

    /// Page for 4 mutants of `SRC`. Returns the page, the mutants and the score.
    fn page() -> (String, Vec<Mutation>, Option<f32>) {
        let plus = SRC.find('+').unwrap();
        let ms = vec![
            mutation(plus, plus + 1, "-", Killed),
            mutation(plus, plus + 1, "*", Survived),
            mutation(plus, plus + 1, "/", Timeout),
            mutation(plus, plus + 1, "%", BuildFailed),
        ];
        let report = build_report(Path::new("/proj"), &ms, thresholds(Some(80.0)), |_| {
            Some(SRC.to_string())
        });
        let score = mutation_score(ms.iter().map(|m| &m.result));
        (render(&report, &run_info(score)), ms, score)
    }

    /// The JSON inside `<script id="data">`, read back the way a browser would.
    fn embedded(html: &str) -> Value {
        let open = r#"<script type="application/json" id="data">"#;
        let start = html.find(open).unwrap() + open.len();
        let end = start + html[start..].find("</script>").unwrap();
        serde_json::from_str(&html[start..end]).expect("embedded data is valid JSON")
    }

    #[test]
    fn embedded_json_parses_back() {
        let (html, _, _) = page();
        assert!(!html.contains(MARKER));
        let d = embedded(&html);
        assert_eq!(d["run"]["seed"], 42);
        assert_eq!(d["run"]["project"], "proj");
        assert_eq!(d["run"]["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(d["run"]["startedAt"], "2025-12-21 14:13 UTC");
        assert_eq!(d["run"]["durationMs"], 61_500);
        assert_eq!(d["run"]["threshold"], 80.0);
        assert_eq!(d["run"]["bands"], json!({"high": 80, "low": 80}));
        assert_eq!(
            d["run"]["command"],
            "mutant-kraken mutate 'some dir/proj' --seed 42 --threshold 80"
        );
        assert_eq!(d["report"]["files"]["src/A.kt"]["source"], SRC);
    }

    #[test]
    fn script_end_tag_in_source_is_escaped() {
        let (html, _, _) = page();
        // The only `</script>` left is the one that closes each script element.
        assert_eq!(html.matches("</script>").count(), 2);
        assert!(!html.contains("<!--"));
        assert!(html.contains(r"<\/script>"));
    }

    #[test]
    fn counts_and_score_match_mutation_score() {
        let (html, ms, score) = page();
        let d = embedded(&html);
        let mutants = d["report"]["files"]["src/A.kt"]["mutants"]
            .as_array()
            .unwrap();
        assert_eq!(mutants.len(), ms.len());
        let results: Vec<MutationResult> = mutants
            .iter()
            .map(|m| match m["status"].as_str().unwrap() {
                "Killed" => Killed,
                "Survived" => Survived,
                "Timeout" => Timeout,
                "CompileError" => BuildFailed,
                other => panic!("unexpected status {other}"),
            })
            .collect();
        // 2 caught, 1 survived, 1 build failed left out: 2 of 3.
        assert_eq!(results.iter().filter(|r| **r == Survived).count(), 1);
        assert_eq!(mutation_score(&results), score);
        assert_eq!(d["run"]["score"], json!(score));
    }

    #[test]
    fn page_works_without_killed_by() {
        let (html, _, _) = page();
        let d = embedded(&html);
        for m in d["report"]["files"]["src/A.kt"]["mutants"]
            .as_array()
            .unwrap()
        {
            assert!(m.get("killedBy").is_none());
        }
        // The page says so, and reads `killedBy` when a report has it.
        assert!(html.contains("A test failed."));
        assert!(html.contains("a.killedBy"));
    }

    #[test]
    fn no_score_is_null() {
        let report = build_report(Path::new("/proj"), &[], thresholds(None), |_| None);
        let d = embedded(&render(&report, &run_info(None)));
        assert!(d["run"]["score"].is_null());
    }

    #[test]
    fn utc_dates() {
        assert_eq!(format_utc(UNIX_EPOCH), "1970-01-01 00:00 UTC");
        // 2024-02-29 23:59:59
        assert_eq!(
            format_utc(UNIX_EPOCH + Duration::from_secs(1_709_251_199)),
            "2024-02-29 23:59 UTC"
        );
    }

    #[test]
    fn project_and_command() {
        assert_eq!(project_name("a/b/proj/"), "proj");
        assert_eq!(shell_quote("."), ".");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }
}

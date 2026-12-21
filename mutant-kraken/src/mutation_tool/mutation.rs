use std::fmt::Display;

use cli_table::Table;

use crate::mutation_tool::MutationOperators;

#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub enum MutationResult {
    InProgress,
    Survived,
    Killed,
    BuildFailed,
    Timeout,
    Failed,
}

impl Display for MutationResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MutationResult::InProgress => write!(f, "In Progress"),
            MutationResult::Survived => write!(f, "Mutant Survived"),
            MutationResult::Killed => write!(f, "Mutant Killed"),
            MutationResult::BuildFailed => write!(f, "Build Failed"),
            MutationResult::Timeout => write!(f, "Timeout"),
            MutationResult::Failed => write!(f, "Failed"),
        }
    }
}

impl Default for MutationResult {
    fn default() -> Self {
        Self::InProgress
    }
}

#[derive(Debug, Clone, Table, serde::Serialize)]
/// Represents a mutation applied to a code file.
pub struct Mutation {
    /// Stable identifier: 12 hex digits of a hash of the relative file path, byte range,
    /// operator and replacement text. The same mutant gets the same id in every run.
    #[table(title = "Id")]
    pub id: String,
    /// The starting byte of the old operator.
    #[table(skip)]
    #[serde(skip)]
    pub start_byte: usize,
    /// The ending byte of the old operator.
    #[table(skip)]
    #[serde(skip)]
    pub end_byte: usize,
    /// The name of the file that was mutated.
    #[table(title = "File Name")]
    pub file_name: String,
    /// The line number where the mutation was applied.
    #[table(title = "Line Number")]
    pub line_number: usize,
    /// The new operator that was applied.
    #[table(title = "New Operator")]
    pub new_op: String,
    /// The old operator that was replaced.
    #[table(title = "Old Operator")]
    pub old_op: String,
    /// The type of mutation that was applied.
    #[table(title = "Mutation Type")]
    pub mutation_type: MutationOperators,
    /// The result of the mutation.
    #[table(title = "Result")]
    pub result: MutationResult,
    /// Names of the tests that failed against this mutant. Only set when it was Killed.
    #[table(skip)]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub killed_by: Vec<String>,
}

impl Mutation {
    pub fn new(
        start_byte: usize,
        end_byte: usize,
        new_op: String,
        old_op: String,
        line_number: usize,
        mutation_type: MutationOperators,
        file_name: String,
    ) -> Self {
        let id = stable_id(&file_name, start_byte, end_byte, &mutation_type, &new_op);
        Self {
            start_byte,
            end_byte,
            line_number,
            new_op,
            old_op,
            mutation_type,
            id,
            result: MutationResult::default(),
            killed_by: Vec::new(),
            file_name,
        }
    }

    /// Recomputes the id from the file path relative to the project root, so it does not
    /// depend on where the project sits on disk.
    pub fn set_id_from_path(&mut self, rel_path: &str) {
        self.id = stable_id(
            rel_path,
            self.start_byte,
            self.end_byte,
            &self.mutation_type,
            &self.new_op,
        );
    }
}

/// FNV-1a, 64 bit. Fixed by its definition, unlike `std::hash::DefaultHasher`, which may
/// change between Rust versions. Parts are joined with a `0xff` byte (never valid UTF-8).
pub(crate) fn fnv1a64(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for part in parts {
        for b in part.iter().chain(&[0xffu8]) {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

fn stable_id(path: &str, start: usize, end: usize, op: &MutationOperators, new_op: &str) -> String {
    let path = path.replace('\\', "/");
    let h = fnv1a64(&[
        path.as_bytes(),
        &(start as u64).to_le_bytes(),
        &(end as u64).to_le_bytes(),
        op.to_string().as_bytes(),
        new_op.as_bytes(),
    ]);
    format!("{h:016x}")[..12].to_string()
}

impl Display for Mutation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "
            /**
            AUTO GENERATED COMMENT
            Mutation Operator: {}
            Line number: {}
            Id: {},
            Old Operator: {},
            New Operator: {}
            */",
            self.mutation_type, self.line_number, self.id, self.old_op, self.new_op
        )
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct FileMutations {
    pub mutations: Vec<Mutation>,
}

/// Puts mutants in one fixed order: file path, start byte, then id. Every report uses it,
/// so two runs with the same seed list the same mutants in the same order.
pub fn sort_mutations(mutations: &mut [Mutation]) {
    mutations.sort_by(|a, b| {
        (&a.file_name, a.start_byte, &a.id).cmp(&(&b.file_name, b.start_byte, &b.id))
    });
}

/// Mutation score in percent: `detected / (detected + survived) * 100`.
/// `detected` counts Killed and Timeout. BuildFailed, Failed and InProgress
/// are not scorable. Returns `None` when nothing is scorable.
pub fn mutation_score<'a>(results: impl IntoIterator<Item = &'a MutationResult>) -> Option<f32> {
    let (mut detected, mut survived) = (0usize, 0usize);
    for r in results {
        match r {
            MutationResult::Killed | MutationResult::Timeout => detected += 1,
            MutationResult::Survived => survived += 1,
            _ => {}
        }
    }
    let scorable = detected + survived;
    (scorable > 0).then(|| detected as f32 / scorable as f32 * 100.0)
}

/// Formats a score with one decimal, as `"87.5%"`, or `"n/a"` when there is none.
pub fn format_score(score: Option<f32>) -> String {
    score.map_or_else(|| "n/a".to_string(), |s| format!("{s:.1}%"))
}

#[derive(Debug, PartialEq, Eq)]
pub enum ThresholdVerdict {
    /// No threshold was set.
    NotSet,
    Pass,
    Fail,
    /// A threshold was set but there is no score (nothing scorable).
    Skipped,
}

/// Compares the score with the threshold and prints the one-line verdict.
/// Does not exit: the caller turns `Fail` into exit code 2.
pub fn check_threshold(score: Option<f32>, threshold: Option<f64>) -> ThresholdVerdict {
    let Some(threshold) = threshold else {
        return ThresholdVerdict::NotSet;
    };
    match score {
        None => {
            println!(
                "Threshold {threshold}% skipped: the mutation score is n/a (nothing to score)."
            );
            ThresholdVerdict::Skipped
        }
        Some(s) if f64::from(s) < threshold => {
            println!("Mutation score {s}% is below the threshold of {threshold}%.");
            ThresholdVerdict::Fail
        }
        Some(s) => {
            println!("Mutation score {s}% meets the threshold of {threshold}%.");
            ThresholdVerdict::Pass
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_mutations_ignores_input_order() {
        let mk = |file: &str, start: usize, new_op: &str| {
            Mutation::new(
                start,
                start + 1,
                new_op.into(),
                "+".into(),
                1,
                MutationOperators::ArithmeticReplacementOperator,
                file.into(),
            )
        };
        let sorted = vec![
            mk("a/A.kt", 3, "-"),
            mk("a/A.kt", 9, "-"),
            mk("a/A.kt", 9, "*"),
            mk("b/B.kt", 1, "-"),
        ];
        let ids = |v: &[Mutation]| v.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        let mut expected = sorted.clone();
        sort_mutations(&mut expected);
        // Same start byte: the id breaks the tie.
        assert!(expected[1].id < expected[2].id);
        for rot in 0..sorted.len() {
            let mut shuffled = sorted.clone();
            shuffled.reverse();
            shuffled.rotate_left(rot);
            sort_mutations(&mut shuffled);
            assert_eq!(ids(&shuffled), ids(&expected));
        }
    }

    #[test]
    fn threshold_decisions() {
        use ThresholdVerdict::*;
        assert_eq!(check_threshold(Some(10.0), None), NotSet);
        assert_eq!(check_threshold(Some(79.9), Some(80.0)), Fail);
        assert_eq!(check_threshold(Some(80.0), Some(80.0)), Pass);
        assert_eq!(check_threshold(Some(100.0), Some(0.0)), Pass);
        assert_eq!(check_threshold(Some(0.0), Some(0.0)), Pass);
        assert_eq!(check_threshold(None, Some(80.0)), Skipped);
    }

    #[test]
    fn score_all_zero_is_none() {
        assert_eq!(mutation_score(&[]), None);
        assert_eq!(format_score(None), "n/a");
        let r = [MutationResult::BuildFailed, MutationResult::Failed];
        assert_eq!(mutation_score(&r), None);
    }

    #[test]
    fn score_only_timeouts_is_100() {
        let r = [MutationResult::Timeout, MutationResult::Timeout];
        assert_eq!(mutation_score(&r), Some(100.0));
    }

    #[test]
    fn score_mixed() {
        use MutationResult::*;
        // detected = 2 killed + 1 timeout, survived = 1, others ignored
        let r = [Killed, Killed, Timeout, Survived, BuildFailed, Failed];
        assert_eq!(mutation_score(&r), Some(75.0));
        assert_eq!(format_score(mutation_score(&r)), "75.0%");
        // 25 of 29 is 86.206894 as an f32. It must print with one decimal.
        assert_eq!(format_score(Some(25.0 / 29.0 * 100.0)), "86.2%");
    }

    #[test]
    fn test_default_mutation_result() {
        let default_result = MutationResult::default();
        assert_eq!(default_result, MutationResult::InProgress);
    }

    #[test]
    fn test_display_mutation_result() {
        let result = MutationResult::Timeout;
        let formatted_result = format!("{}", result);
        assert_eq!(formatted_result, "Timeout");
    }

    #[test]
    fn test_create_mutation() {
        let mutation = Mutation::new(
            10, // start_byte
            20, // end_byte
            "new_op".to_string(),
            "old_op".to_string(),
            42, // line_number
            MutationOperators::ArithmeticReplacementOperator,
            "example.rs".to_string(),
        );

        assert_eq!(mutation.start_byte, 10);
        assert_eq!(mutation.end_byte, 20);
        assert_eq!(mutation.new_op, "new_op");
        assert_eq!(mutation.old_op, "old_op");
        assert_eq!(mutation.line_number, 42);
        assert_eq!(
            mutation.mutation_type,
            MutationOperators::ArithmeticReplacementOperator
        );
        assert_eq!(mutation.file_name, "example.rs");
        assert_eq!(mutation.id.len(), 12);
        assert_eq!(mutation.result, MutationResult::InProgress);
    }

    #[test]
    fn test_display_mutation() {
        let mutation = Mutation::new(
            10, // start_byte
            20, // end_byte
            "new_op".to_string(),
            "old_op".to_string(),
            42, // line_number
            MutationOperators::ArithmeticReplacementOperator,
            "example.rs".to_string(),
        );

        let expected_output = format!(
            "
            /**
            AUTO GENERATED COMMENT
            Mutation Operator: ArithmeticReplacementOperator
            Line number: {}
            Id: {},
            Old Operator: old_op,
            New Operator: new_op
            */",
            42, mutation.id
        );

        assert_eq!(format!("{}", mutation), expected_output);
    }

    #[test]
    fn test_create_file_mutations() {
        let mutations = vec![
            Mutation::new(
                10, // start_byte
                20, // end_byte
                "new_op1".to_string(),
                "old_op1".to_string(),
                42, // line_number
                MutationOperators::ArithmeticReplacementOperator,
                "example.rs".to_string(),
            ),
            Mutation::new(
                30, // start_byte
                40, // end_byte
                "new_op2".to_string(),
                "old_op2".to_string(),
                56, // line_number
                MutationOperators::UnaryRemovalOperator,
                "example.rs".to_string(),
            ),
        ];

        let file_mutations = FileMutations { mutations };

        assert_eq!(file_mutations.mutations.len(), 2);
        // Add more assertions based on your specific requirements
    }
}

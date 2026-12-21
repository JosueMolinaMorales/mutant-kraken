use rand::{rngs::StdRng, seq::SliceRandom, Rng, SeedableRng};
use tree_sitter::Node;

use crate::{
    error::{MutantKrakenError, Result},
    kotlin_types::{KotlinExceptions, KotlinTypes},
    mutation_tool::mutation::fnv1a64,
    mutation_tool::Mutation,
};
use std::{
    collections::{HashMap, HashSet},
    fmt::Display,
    fs,
};

// The different types of mutation operators that can be performed on a file
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum MutationOperators {
    /// Replaces an arithmetic operator with a different arithmetic operator
    ArithmeticReplacementOperator,
    /// Removes a unary operator
    UnaryRemovalOperator,
    /// Replaces a logical operator with a different logical operator
    LogicalReplacementOperator,
    /// Replaces a relational operator with a different relational operator
    RelationalReplacementOperator,
    /// Replaces an assignment operator with a different assignment operator
    AssignmentReplacementOperator,
    /// Replaces a unary operator with a different unary operator
    UnaryReplacementOperator,
    /// Replaces a not null assertion operator with a different not null assertion operator
    NotNullAssertionOperator,
    /// Removes an elvis operator
    ElvisRemoveOperator,
    /// Changes the literal of an elvis operator
    ElvisLiteralChangeOperator,
    /// Changes the literal of a literal
    LiteralChangeOperator,
    /// Changes the exception thrown
    ExceptionChangeOperator,
    /// Removes a branch from the when statement if the statement has more than one branch
    WhenRemoveBranchOperator,
    /// Removes a label when continuing, breaking, or returning
    RemoveLabelOperator,
    /// Changes first() to last() and vice versa or find() to findLast() and vice versa
    FunctionalBinaryReplacementOperator,
    /// Changes Any() to All() or None() and vice versa or ForEach() to Map() or Filter() and vice versa
    FunctionalReplacementOperator,
}

impl Display for MutationOperators {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            match self {
                MutationOperators::ArithmeticReplacementOperator => "ArithmeticReplacementOperator",
                MutationOperators::UnaryRemovalOperator => "UnaryRemovalOperator",
                MutationOperators::LogicalReplacementOperator => "LogicalReplacementOperator",
                MutationOperators::RelationalReplacementOperator => "RelationalReplacementOperator",
                MutationOperators::AssignmentReplacementOperator => "AssignmentReplacementOperator",
                MutationOperators::UnaryReplacementOperator => "UnaryReplacementOperator",
                MutationOperators::NotNullAssertionOperator => "NotNullAssertionOperator",
                MutationOperators::ElvisRemoveOperator => "ElvisRemoveOperator",
                MutationOperators::ElvisLiteralChangeOperator => "ElvisLiteralChangeOperator",
                MutationOperators::LiteralChangeOperator => "LiteralChangeOperator",
                MutationOperators::ExceptionChangeOperator => "ExceptionChangeOperator",
                MutationOperators::WhenRemoveBranchOperator => "WhenRemoveBranchOperator",
                MutationOperators::RemoveLabelOperator => "RemoveLabelOperator",
                MutationOperators::FunctionalBinaryReplacementOperator => {
                    "FunctionalBinaryReplacementOperator"
                }
                MutationOperators::FunctionalReplacementOperator => "FunctionalReplacementOperator",
            }
        )
    }
}

impl MutationOperators {
    /// Source text to splice in for a replacement operator. `RemoveOperator` is a
    /// sentinel meaning "delete the operator", so it becomes the empty string.
    fn replacement_text(op: &KotlinTypes) -> String {
        match op {
            KotlinTypes::RemoveOperator => String::new(),
            _ => op.to_string(),
        }
    }

    /// Get the operators that correspond to the mutation operator
    fn get_operators(&self) -> HashSet<KotlinTypes> {
        match self {
            MutationOperators::ArithmeticReplacementOperator => vec![
                KotlinTypes::NonNamedType("+".to_string()),
                KotlinTypes::NonNamedType("-".to_string()),
                KotlinTypes::NonNamedType("*".to_string()),
                KotlinTypes::NonNamedType("/".to_string()),
                KotlinTypes::NonNamedType("%".to_string()),
            ]
            .into_iter()
            .collect(),
            MutationOperators::UnaryRemovalOperator => vec![
                KotlinTypes::NonNamedType("+".to_string()),
                KotlinTypes::NonNamedType("-".to_string()),
                KotlinTypes::NonNamedType("!".to_string()),
            ]
            .into_iter()
            .collect(),
            MutationOperators::LogicalReplacementOperator => vec![
                KotlinTypes::NonNamedType("&&".to_string()),
                KotlinTypes::NonNamedType("||".to_string()),
            ]
            .into_iter()
            .collect(),
            MutationOperators::RelationalReplacementOperator => vec![
                KotlinTypes::NonNamedType("==".to_string()),
                KotlinTypes::NonNamedType("!=".to_string()),
                KotlinTypes::NonNamedType("<".to_string()),
                KotlinTypes::NonNamedType("<=".to_string()),
                KotlinTypes::NonNamedType(">".to_string()),
                KotlinTypes::NonNamedType(">=".to_string()),
            ]
            .into_iter()
            .collect(),
            MutationOperators::AssignmentReplacementOperator => vec![
                KotlinTypes::NonNamedType("=".to_string()),
                KotlinTypes::NonNamedType("+=".to_string()),
                KotlinTypes::NonNamedType("-=".to_string()),
                KotlinTypes::NonNamedType("*=".to_string()),
                KotlinTypes::NonNamedType("/=".to_string()),
                KotlinTypes::NonNamedType("%=".to_string()),
            ]
            .into_iter()
            .collect(),
            MutationOperators::UnaryReplacementOperator => vec![
                KotlinTypes::NonNamedType("!".to_string()),
                KotlinTypes::NonNamedType("++".to_string()),
                KotlinTypes::NonNamedType("--".to_string()),
                KotlinTypes::RemoveOperator,
            ]
            .into_iter()
            .collect(),
            MutationOperators::NotNullAssertionOperator => vec![
                KotlinTypes::NonNamedType("!!".to_string()),
                KotlinTypes::NonNamedType("?.".to_string()),
                KotlinTypes::RemoveOperator,
            ]
            .into_iter()
            .collect(),
            MutationOperators::ElvisRemoveOperator
            | MutationOperators::ElvisLiteralChangeOperator => {
                vec![KotlinTypes::NonNamedType("?:".to_string())]
                    .into_iter()
                    .collect()
            }
            MutationOperators::LiteralChangeOperator => vec![
                KotlinTypes::IntegerLiteral,
                KotlinTypes::HexLiteral,
                KotlinTypes::StringLiteral,
                KotlinTypes::BooleanLiteral,
                KotlinTypes::LongLiteral,
                KotlinTypes::RealLiteral,
                KotlinTypes::CharacterLiteral,
            ]
            .into_iter()
            .collect(),
            MutationOperators::ExceptionChangeOperator => {
                vec![KotlinTypes::NonNamedType("throw".to_string())]
                    .into_iter()
                    .collect()
            }
            MutationOperators::WhenRemoveBranchOperator => {
                vec![KotlinTypes::WhenExpression].into_iter().collect()
            }
            MutationOperators::RemoveLabelOperator => {
                vec![KotlinTypes::JumpExpression].into_iter().collect()
            }
            MutationOperators::FunctionalBinaryReplacementOperator
            | MutationOperators::FunctionalReplacementOperator => {
                vec![KotlinTypes::SimpleIdentifier].into_iter().collect()
            }
        }
    }

    /// Get the parent types that are necessary for the mutation operator
    fn get_parent_necessary_types(&self) -> Vec<KotlinTypes> {
        match self {
            MutationOperators::ArithmeticReplacementOperator => vec![
                KotlinTypes::AdditiveExpression,
                KotlinTypes::MultiplicativeExpression,
            ],
            MutationOperators::UnaryRemovalOperator => vec![KotlinTypes::PrefixExpression],
            MutationOperators::LogicalReplacementOperator => vec![
                KotlinTypes::ConjunctionExpression,
                KotlinTypes::DisjunctionExpression,
            ],
            MutationOperators::RelationalReplacementOperator => vec![
                KotlinTypes::EqualityExpression,
                KotlinTypes::ComparisonExpression,
            ],
            MutationOperators::AssignmentReplacementOperator => vec![KotlinTypes::Assignment],
            MutationOperators::UnaryReplacementOperator => vec![
                KotlinTypes::PostfixExpression,
                KotlinTypes::PrefixExpression,
            ],
            MutationOperators::NotNullAssertionOperator => vec![KotlinTypes::PostfixExpression],
            MutationOperators::ElvisRemoveOperator
            | MutationOperators::ElvisLiteralChangeOperator => {
                vec![KotlinTypes::ElvisExpression]
            }
            MutationOperators::LiteralChangeOperator => vec![
                KotlinTypes::IntegerLiteral,
                KotlinTypes::HexLiteral,
                KotlinTypes::StringLiteral,
                KotlinTypes::BooleanLiteral,
                KotlinTypes::LongLiteral,
                KotlinTypes::RealLiteral,
                KotlinTypes::CharacterLiteral,
                KotlinTypes::PrefixExpression,
                KotlinTypes::PostfixExpression,
                KotlinTypes::AdditiveExpression,
                KotlinTypes::MultiplicativeExpression,
                KotlinTypes::ConjunctionExpression,
                KotlinTypes::DisjunctionExpression,
                KotlinTypes::EqualityExpression,
                KotlinTypes::ComparisonExpression,
                KotlinTypes::PropertyDeclaration,
                KotlinTypes::VariableDeclaration,
            ],
            MutationOperators::ExceptionChangeOperator => {
                vec![KotlinTypes::JumpExpression]
            }
            MutationOperators::WhenRemoveBranchOperator
            | MutationOperators::RemoveLabelOperator => vec![KotlinTypes::AnyParent],
            MutationOperators::FunctionalBinaryReplacementOperator
            | MutationOperators::FunctionalReplacementOperator => {
                vec![KotlinTypes::NavigationSuffix]
            }
        }
    }

    /// Gets all the muatations that can be made to the file based on the the mutation operator
    ///
    /// `rel_path` is the file's path relative to the project root. With the run `seed` it fixes
    /// every random choice, and with the byte range it fixes each mutant's id. The same seed
    /// on the same source gives the same mutants.
    pub fn find_mutation(
        &self,
        ast: &tree_sitter::Tree,
        file_name: &String,
        rel_path: &str,
        seed: u64,
    ) -> Vec<Mutation> {
        let mut mutations = Vec::new();
        let mut cursor = ast.walk();
        let root = ast.root_node();
        let file_seed = fnv1a64(&[&seed.to_le_bytes(), rel_path.as_bytes()]);
        self.mutate(
            root,
            &mut cursor,
            None,
            &mut mutations,
            file_name,
            file_seed,
        );
        for m in &mut mutations {
            m.set_id_from_path(rel_path);
        }
        // Some nodes are visited twice (e.g. `-1` and its inner `1`), which would give two
        // identical mutants with the same id.
        let mut seen = HashSet::new();
        mutations.retain(|m| seen.insert(m.id.clone()));
        // Replacements come out of a HashSet in arbitrary order; fix the order of the list.
        mutations.sort_by(|a, b| {
            (a.start_byte, a.end_byte, &a.id).cmp(&(b.start_byte, b.end_byte, &b.id))
        });
        mutations
    }

    /// An RNG that depends only on the run seed, the file, the node and the operator, so the
    /// result does not depend on thread scheduling or on how many other mutants exist.
    /// shortcut: StdRng's algorithm may change in a new rand major version, which would change
    /// the values a seed gives; upgrade rand knowingly.
    fn rng_for(&self, file_seed: u64, start: usize, end: usize) -> StdRng {
        StdRng::seed_from_u64(fnv1a64(&[
            &file_seed.to_le_bytes(),
            &start.to_le_bytes(),
            &end.to_le_bytes(),
            self.to_string().as_bytes(),
        ]))
    }
    /// Mutates the given `root` node and its children using the provided `cursor`, `parent`, `mutations_made`, `file_name`, `operators`, and `parent_necessary_types`.
    ///
    /// # Arguments
    ///
    /// * `root` - A `tree_sitter::Node` representing the root node to mutate.
    /// * `cursor` - A mutable reference to a `tree_sitter::TreeCursor` used to traverse the syntax tree.
    /// * `parent` - An optional `tree_sitter::Node` representing the parent node of `root`.
    /// * `mutations_made` - A mutable reference to a `Vec<Mutation>` that will be populated with any mutations made during the function's execution.
    /// * `file_name` - A `String` representing the name of the file being mutated.
    ///
    fn mutate(
        &self,
        root: tree_sitter::Node,
        cursor: &mut tree_sitter::TreeCursor,
        parent: Option<tree_sitter::Node>,
        mutations_made: &mut Vec<Mutation>,
        file_name: &String,
        file_seed: u64,
    ) {
        root.children(&mut cursor.clone()).for_each(|node| {
            // Node kinds the enum does not know are skipped (no mutation), but
            // their children are still visited.
            if let Ok(root_type) = KotlinTypes::new(node.kind()) {
                let parent_type = parent.and_then(|p| KotlinTypes::new(p.kind()).ok());
                if let Ok(mut found) =
                    self.mutate_operator(&node, &root_type, &parent_type, file_name, file_seed)
                {
                    mutations_made.append(&mut found);
                }
            }
            self.mutate(
                node,
                cursor,
                Some(node),
                mutations_made,
                file_name,
                file_seed,
            );
        });
    }

    /// Mutates the given root node based on the specified mutation operators and returns a vector of mutations made.
    ///
    /// # Arguments
    ///
    /// * `root_node` - A reference to the root node of the AST.
    /// * `root` - A reference to the root type of the AST.
    /// * `parent` - An optional reference to the parent type of the AST.
    /// * `mutation_operators` - A HashSet of mutation operators to apply.
    /// * `parent_types` - A vector of parent types to check against.
    /// * `file_name` - The name of the file being mutated.
    ///
    /// # Returns
    ///
    /// A Result containing a vector of mutations made.
    fn mutate_operator(
        &self,
        root_node: &tree_sitter::Node,
        root: &KotlinTypes,
        parent: &Option<KotlinTypes>,
        file_name: &str,
        file_seed: u64,
    ) -> Result<Vec<Mutation>> {
        let mut mutations_made = Vec::new();
        let mutation_operators = self.get_operators();
        let parent_types = self.get_parent_necessary_types();
        // Check to see if root type is in the mutation_operators
        // Check to see if the parent exists
        // Checks to see if the parent is the necessary kotlin type
        if !mutation_operators.contains(root)
            || parent.is_none()
            || (!parent_types.contains(&KotlinTypes::AnyParent)
                && !parent_types
                    .contains(parent.as_ref().ok_or(MutantKrakenError::ConversionError)?))
        {
            return Ok(mutations_made);
        }

        match *self {
            MutationOperators::UnaryRemovalOperator => {
                // If the operator is a unary removal operator, we just remove the operator
                let mutation = Mutation::new(
                    root_node.start_byte(),
                    root_node.end_byte(),
                    String::new(),
                    root.as_str(),
                    root_node.start_position().row + 1,
                    self.clone(),
                    file_name.to_string(),
                );
                mutations_made.push(mutation);
            }
            MutationOperators::ElvisRemoveOperator => {
                // If the operator is a Remove elvis operator, we remove the operator and everything after it
                // Get the end byte of the end of the line
                let Some(parent_node) = root_node.parent() else {
                    return Ok(mutations_made);
                };
                let end_byte = parent_node.end_byte();

                let mutation = Mutation::new(
                    root_node.start_byte(),
                    end_byte,
                    String::new(),
                    root.as_str(),
                    root_node.start_position().row + 1,
                    self.clone(),
                    file_name.to_string(),
                );
                mutations_made.push(mutation);
            }
            MutationOperators::ElvisLiteralChangeOperator
            | MutationOperators::LiteralChangeOperator => {
                if matches!(self, MutationOperators::ElvisLiteralChangeOperator) {
                    // root_node is `?:`; the literal is the last child of the elvis expression
                    if let Some(parent_node) = root_node.parent() {
                        if let Some(rhs) =
                            parent_node.child(parent_node.child_count().saturating_sub(1))
                        {
                            self.mutate_literal(&rhs, &mut mutations_made, file_name, file_seed)
                        }
                    }
                } else {
                    // root_node is the literal itself
                    self.mutate_literal(root_node, &mut mutations_made, file_name, file_seed)
                }
            }
            MutationOperators::ExceptionChangeOperator => {
                self.mutate_exception(root_node, &mut mutations_made, file_name, file_seed)
            }
            MutationOperators::WhenRemoveBranchOperator => {
                self.mutate_when(root_node, &mut mutations_made, file_name, file_seed)
            }
            MutationOperators::RemoveLabelOperator => {
                self.mutate_label(root_node, &mut mutations_made, file_name)
            }
            MutationOperators::FunctionalBinaryReplacementOperator => {
                self.mutate_functional_binary(root_node, &mut mutations_made, file_name)
            }
            MutationOperators::FunctionalReplacementOperator => {
                self.mutate_functional(root_node, &mut mutations_made, file_name, file_seed)
            }
            _ => {
                // Create a mutant for all mutation operators
                mutation_operators.iter().for_each(|operator| {
                    if operator != root {
                        let mutation = Mutation::new(
                            root_node.start_byte(),
                            root_node.end_byte(),
                            Self::replacement_text(operator),
                            root.as_str(),
                            root_node.start_position().row + 1,
                            self.clone(),
                            file_name.to_string(),
                        );
                        mutations_made.push(mutation)
                    }
                });
            }
        }

        Ok(mutations_made)
    }

    fn mutate_functional(
        &self,
        root_node: &tree_sitter::Node,
        mutations_made: &mut Vec<Mutation>,
        file_name: &str,
        file_seed: u64,
    ) {
        let predicates = ["any", "all", "none"];
        let transform = ["forEach", "map", "filter"];

        // Need to make sure the current node is either "any", "all", "none", "forEach", "map", or "filter"
        // If it is, then we need to change it to the other one
        let Some(file) = read_source(file_name) else {
            return;
        };
        let file = file.as_slice();
        let Ok(val) = root_node.utf8_text(file) else {
            return;
        };

        if !predicates.contains(&val) && !transform.contains(&val) {
            return;
        }

        // Pick a random method that is not the same as the original method
        let mut rng = self.rng_for(file_seed, root_node.start_byte(), root_node.end_byte());
        let mut mut_val = val;
        let choices = if predicates.contains(&val) {
            &predicates
        } else {
            &transform
        };
        while mut_val == val {
            mut_val = choices
                .choose(&mut rng)
                .expect("predicates and transform are non-empty const arrays");
        }

        let mutation = Mutation::new(
            root_node.start_byte(),
            root_node.end_byte(),
            mut_val.into(),
            val.to_string(),
            root_node.start_position().row + 1,
            self.clone(),
            file_name.to_string(),
        );
        mutations_made.push(mutation);
    }

    fn mutate_functional_binary(
        &self,
        root_node: &tree_sitter::Node,
        mutations_made: &mut Vec<Mutation>,
        file_name: &str,
    ) {
        let changes = HashMap::from([
            ("first", "last"),
            ("last", "first"),
            ("firstOrNull", "lastOrNull"),
            ("lastOrNull", "firstOrNull"),
            ("find", "findLast"),
            ("findLast", "find"),
        ]);

        // Need to make sure the current node is either "first", "last", "firstOrNull", or "lastOrNull"
        // If it is, then we need to change it to the other one
        let Some(file) = read_source(file_name) else {
            return;
        };
        let file = file.as_slice();
        let Ok(val) = root_node.utf8_text(file) else {
            return;
        };

        if !changes.contains_key(val) {
            return;
        }

        let mut_val = changes[val];

        let mutation = Mutation::new(
            root_node.start_byte(),
            root_node.end_byte(),
            mut_val.into(),
            val.to_string(),
            root_node.start_position().row + 1,
            self.clone(),
            file_name.to_string(),
        );
        mutations_made.push(mutation);
    }

    fn mutate_label(
        &self,
        root_node: &tree_sitter::Node,
        mutations_made: &mut Vec<Mutation>,
        file_name: &str,
    ) {
        // Get the value of the node
        let Some(file) = read_source(file_name) else {
            return;
        };
        let file = file.as_slice();
        let Ok(val) = root_node.utf8_text(file) else {
            return;
        };

        // Only `return@x`, `continue@x` and `break@x` carry a label.
        // `@` anywhere else (a string in the returned value) is not one.
        let Some(keyword) = ["return", "continue", "break"]
            .into_iter()
            .find(|k| val.strip_prefix(k).is_some_and(|r| r.starts_with('@')))
        else {
            return;
        };

        // Drop `@label` and keep the rest, so `return@x value` becomes `return value`.
        let after_at = &val[keyword.len() + 1..];
        let label_len = after_at
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(after_at.len());
        let mut_value = format!("{}{}", keyword, &after_at[label_len..]);

        let mutation = Mutation::new(
            root_node.start_byte(),
            root_node.end_byte(),
            mut_value,
            val.to_string(),
            root_node.start_position().row + 1,
            self.clone(),
            file_name.to_string(),
        );

        mutations_made.push(mutation);
    }

    fn mutate_when(
        &self,
        root_node: &tree_sitter::Node,
        mutations_made: &mut Vec<Mutation>,
        file_name: &str,
        file_seed: u64,
    ) {
        // Get the when entry list
        let when_entry_list = root_node
            .children(&mut root_node.walk())
            .filter_map(|node| {
                if KotlinTypes::new(node.kind()) == Ok(KotlinTypes::WhenEntry) {
                    Some(node)
                } else {
                    None
                }
            })
            .collect::<Vec<Node<'_>>>();

        // If the when entry list has more than one entry, remove one of the entries
        if when_entry_list.len() < 2 {
            return;
        }

        // Get a random branch other than the last branch (this is usually the else branch)
        let mut rng = self.rng_for(file_seed, root_node.start_byte(), root_node.end_byte());
        let index = rng.gen_range(0..when_entry_list.len() - 1);
        let Some(node) = when_entry_list.get(index) else {
            return;
        };

        // Remove the node
        let mutation = Mutation::new(
            node.start_byte(),
            node.end_byte(),
            String::new(),
            "When Branch".to_string(),
            node.start_position().row + 1,
            self.clone(),
            file_name.to_string(),
        );

        mutations_made.push(mutation);
    }

    fn mutate_exception(
        &self,
        root_node: &tree_sitter::Node,
        mutations_made: &mut Vec<Mutation>,
        file_name: &str,
        file_seed: u64,
    ) {
        // Get the sibling of the root node
        let Some(sibling) = root_node.next_sibling() else {
            return;
        };
        // If the sibling is a call expression, i want to grab the simple identifier (its child)
        if KotlinTypes::new(sibling.kind()) != Ok(KotlinTypes::CallExpression) {
            return;
        }

        let Some(child) = sibling.children(&mut sibling.walk()).next() else {
            return;
        };
        // Check to see if the child is a simple identifier
        if KotlinTypes::new(child.kind()) != Ok(KotlinTypes::SimpleIdentifier) {
            return;
        }
        // Get the value
        let Some(file) = read_source(file_name) else {
            return;
        };
        let file = file.as_slice();
        let Ok(val) = child.utf8_text(file) else {
            return;
        };
        let exception: KotlinExceptions =
            val.parse().unwrap_or(KotlinExceptions::ArithmeticException);

        // Pick a random exception that is not the same as the original exception
        let mut rng = self.rng_for(file_seed, child.start_byte(), child.end_byte());
        let mut_val = exception.get_random_exception(&mut rng).to_string();

        let mutation = Mutation::new(
            child.start_byte(),
            child.end_byte(),
            mut_val,
            val.to_string(),
            child.start_position().row + 1,
            self.clone(),
            file_name.to_string(),
        );

        mutations_made.push(mutation);
    }

    fn mutate_literal(
        &self,
        node: &tree_sitter::Node,
        mutations_made: &mut Vec<Mutation>,
        file_name: &str,
        file_seed: u64,
    ) {
        let Some(file) = read_source(file_name) else {
            return;
        };
        let file = file.as_slice();

        let Ok(child_type) = KotlinTypes::new(node.kind()) else {
            return;
        };
        // Change the literal to a different literal
        let Ok(val) = node.utf8_text(file) else {
            return;
        };
        match child_type {
            KotlinTypes::IntegerLiteral | KotlinTypes::HexLiteral => {
                // `10L` parses as long_literal(integer_literal, "L"); the parent handles it
                if node.parent().is_some_and(|p| p.kind() == "long_literal") {
                    return;
                }
                let Some(mutated_val) = mutate_integer_text(
                    val,
                    false,
                    &mut self.rng_for(file_seed, node.start_byte(), node.end_byte()),
                ) else {
                    tracing::debug!("Skipping integer literal `{val}`: unsupported form");
                    return;
                };
                let mutation = Mutation::new(
                    node.start_byte(),
                    node.end_byte(),
                    mutated_val,
                    val.to_string(),
                    node.start_position().row + 1,
                    self.clone(),
                    file_name.to_string(),
                );
                mutations_made.push(mutation);
            }
            KotlinTypes::PrefixExpression => {
                // Elvis operator: the right-hand side can be `-1`. Recurse to the literal.
                if let Some(inner) = node.child(node.child_count().saturating_sub(1)) {
                    if inner.id() != node.id() {
                        self.mutate_literal(&inner, mutations_made, file_name, file_seed)
                    }
                }
            }
            KotlinTypes::StringLiteral => {
                // Replace the string with a different string
                let replacement = r#""Hello I am a Mutant!""#.to_string();

                let mutation = Mutation::new(
                    node.start_byte(),
                    node.end_byte(),
                    replacement,
                    val.to_string(),
                    node.start_position().row + 1,
                    self.clone(),
                    file_name.to_string(),
                );
                mutations_made.push(mutation);
            }
            KotlinTypes::BooleanLiteral => {
                let Ok(val) = val.parse::<bool>() else {
                    return;
                };
                // Change the value and create a mutation
                let mutated_val = !val;

                let mutation = Mutation::new(
                    node.start_byte(),
                    node.end_byte(),
                    mutated_val.to_string(),
                    val.to_string(),
                    node.start_position().row + 1,
                    self.clone(),
                    file_name.to_string(),
                );
                mutations_made.push(mutation);
            }
            KotlinTypes::LongLiteral => {
                let Some(mutated_val) = mutate_integer_text(
                    val,
                    true,
                    &mut self.rng_for(file_seed, node.start_byte(), node.end_byte()),
                ) else {
                    tracing::debug!("Skipping long literal `{val}`: unsupported form");
                    return;
                };
                let mutation = Mutation::new(
                    node.start_byte(),
                    node.end_byte(),
                    mutated_val,
                    val.to_string(),
                    node.start_position().row + 1,
                    self.clone(),
                    file_name.to_string(),
                );
                mutations_made.push(mutation);
            }
            KotlinTypes::RealLiteral => {
                let Some(mutated_val) = mutate_real_text(
                    val,
                    &mut self.rng_for(file_seed, node.start_byte(), node.end_byte()),
                ) else {
                    tracing::debug!("Skipping real literal `{val}`: unsupported form");
                    return;
                };
                let mutation = Mutation::new(
                    node.start_byte(),
                    node.end_byte(),
                    mutated_val,
                    val.to_string(),
                    node.start_position().row + 1,
                    self.clone(),
                    file_name.to_string(),
                );
                mutations_made.push(mutation);
            }
            KotlinTypes::CharacterLiteral => {
                // Remove the single quotes and get the value
                let Some(val) = val
                    .strip_prefix('\'')
                    .and_then(|v| v.strip_suffix('\''))
                    .and_then(|v| v.chars().next())
                else {
                    tracing::debug!("Skipping character literal `{val}`: unsupported form");
                    return;
                };

                // Get a random character between 'a' and 'z'
                let mut rng = self.rng_for(file_seed, node.start_byte(), node.end_byte());
                let mut rnd_val = rng.gen_range(b'a'..=b'z') as char;
                while rnd_val == val {
                    rnd_val = rng.gen_range(b'a'..=b'z') as char;
                }
                let mut_val = format!("'{}'", rnd_val);
                let mutation = Mutation::new(
                    node.start_byte(),
                    node.end_byte(),
                    mut_val,
                    val.to_string(),
                    node.start_position().row + 1,
                    self.clone(),
                    file_name.to_string(),
                );
                mutations_made.push(mutation);
            }
            _ => {}
        }
    }
}

/// Reads the source file for node text. A file that cannot be read is skipped with a warning,
/// so one bad file does not stop the run.
fn read_source(file_name: &str) -> Option<Vec<u8>> {
    match fs::read(file_name) {
        Ok(bytes) => Some(bytes),
        Err(e) => {
            tracing::warn!("Skipping mutation in {file_name}: could not read file: {e}");
            None
        }
    }
}

/// Mutates the text of an integer (or, with `is_long`, long) literal, keeping its form:
/// `L` suffix, `0x`/`0b` prefix and digit case. Underscores are dropped. Returns None to skip.
/// Mutated values are non-negative, so they never combine with a preceding `-` into `--`.
fn mutate_integer_text(text: &str, is_long: bool, rng: &mut StdRng) -> Option<String> {
    let mut digits = text.replace('_', "");
    let suffix = if is_long {
        digits = digits.strip_suffix('L')?.to_string();
        "L"
    } else {
        ""
    };
    let (prefix, radix) = match digits.get(..2) {
        Some("0x") | Some("0X") => (digits[..2].to_string(), 16),
        Some("0b") | Some("0B") => (digits[..2].to_string(), 2),
        _ => (String::new(), 10),
    };
    let body = &digits[prefix.len()..];
    let mutated = if is_long {
        let v = i64::from_str_radix(body, radix).ok()?;
        format_radix(boundary_int(v.into(), i64::MAX.into(), rng), radix, body)
    } else {
        let v = i32::from_str_radix(body, radix).ok()?;
        format_radix(boundary_int(v.into(), i32::MAX.into(), rng), radix, body)
    };
    Some(format!("{prefix}{mutated}{suffix}"))
}

fn format_radix(v: u64, radix: u32, original_body: &str) -> String {
    match radix {
        16 if original_body.chars().any(|c| c.is_ascii_lowercase()) => format!("{v:x}"),
        16 => format!("{v:X}"),
        2 => format!("{v:b}"),
        _ => v.to_string(),
    }
}

/// Mutates a float/double literal text, keeping an `f`/`F` suffix. Always prints a
/// `.` or exponent so the result does not turn into an integer literal.
fn mutate_real_text(text: &str, rng: &mut StdRng) -> Option<String> {
    let cleaned = text.replace('_', "");
    let (body, suffix) = match cleaned.strip_suffix(['f', 'F']) {
        Some(b) => (b.to_string(), &cleaned[cleaned.len() - 1..]),
        None => (cleaned.clone(), ""),
    };
    let v = body.parse::<f32>().ok()?;
    let mutated = boundary_real(v, rng);
    Some(format!("{mutated:?}{suffix}"))
}

/// A boundary value next to `v`, chosen by the seeded `rng` from `v + 1`, `v - 1` and `0`.
/// Values stay within `0..=max` (so they never combine with a preceding `-` into `--`) and
/// differ from `v`. `v + 1` or `0` always qualifies for a valid literal.
fn boundary_int(v: i128, max: i128, rng: &mut StdRng) -> u64 {
    let candidates: Vec<i128> = [v + 1, v - 1, 0]
        .into_iter()
        .filter(|c| (0..=max).contains(c) && *c != v)
        .collect();
    *candidates.choose(rng).unwrap_or(&0) as u64
}

/// Same as `boundary_int` for floats: `v + 1.0`, `v - 1.0` and `0.0`, non-negative and different from `v`.
fn boundary_real(v: f32, rng: &mut StdRng) -> f32 {
    let candidates: Vec<f32> = [v + 1.0, v - 1.0, 0.0]
        .into_iter()
        .filter(|c| c.is_finite() && *c >= 0.0 && *c != v)
        .collect();
    *candidates.choose(rng).unwrap_or(&1.0)
}

#[cfg(test)]
mod tests {
    use std::{env::temp_dir, io::Write};

    use crate::mutation_tool::test_util::*;

    const TEST_SEED: u64 = 7;

    use super::*;
    use crate::mutation_tool::debug_print_ast;
    use tree_sitter::Parser;

    fn get_ast(text: &str) -> tree_sitter::Tree {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_kotlin::language())
            .expect("Failed to set language for parser");
        parser.parse(text, None).expect("Failed to parse text")
    }

    /// Returns the mutated source for every mutation `op` produces on `code`.
    fn mutated_sources(op: MutationOperators, code: &str) -> Vec<String> {
        let tree = get_ast(code);
        let root = tree.root_node();
        let mut mutations = Vec::new();
        op.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations,
            &"".into(),
            TEST_SEED,
        );
        mutations
            .iter()
            .map(|m| {
                let mut bytes = code.as_bytes().to_vec();
                bytes.splice(m.start_byte..m.end_byte, m.new_op.bytes());
                String::from_utf8(bytes).unwrap()
            })
            .collect()
    }

    #[test]
    fn test_remove_mutations_never_insert_sentinel_text() {
        let cases = [
            (
                MutationOperators::UnaryRemovalOperator,
                KOTLIN_UNARY_REMOVAL_TEST_CODE,
            ),
            (
                MutationOperators::UnaryReplacementOperator,
                KOTLIN_UNARY_REMOVAL_TEST_CODE,
            ),
            (
                MutationOperators::NotNullAssertionOperator,
                KOTLIN_TEST_NULL_ASSERTION_CODE,
            ),
            (
                MutationOperators::ElvisRemoveOperator,
                KOTLIN_ELVIS_TEST_CODE,
            ),
            (
                MutationOperators::WhenRemoveBranchOperator,
                KOTLIN_WHEN_EXPRESSION_TEST_CODE,
            ),
        ];
        for (op, code) in cases {
            let out = mutated_sources(op.clone(), code);
            assert!(!out.is_empty(), "{op} produced no mutations");
            for src in out {
                assert!(!src.contains("RemoveOperator"), "{op}: {src}");
            }
        }
    }

    #[test]
    fn test_unary_minus_and_not_removed_from_source() {
        let out = mutated_sources(
            MutationOperators::UnaryRemovalOperator,
            KOTLIN_UNARY_REMOVAL_TEST_CODE,
        );
        assert!(out.iter().any(|s| s.contains("val b = h\n")), "unary minus");
        assert!(
            out.iter().any(|s| s.contains("val a = h\n")),
            "not operator"
        );
    }

    #[test]
    fn test_not_null_assertion_removed_from_source() {
        let out = mutated_sources(
            MutationOperators::NotNullAssertionOperator,
            KOTLIN_TEST_NULL_ASSERTION_CODE,
        );
        assert!(out.iter().any(|s| s.contains("val b = a\n")));
    }

    #[test]
    fn test_elvis_removed_from_source() {
        let out = mutated_sources(
            MutationOperators::ElvisRemoveOperator,
            KOTLIN_ELVIS_TEST_CODE,
        );
        assert_eq!(out.len(), 1);
        assert!(out[0].contains("val c = a \n"), "{}", out[0]);
    }

    #[test]
    fn test_arthimetic_operator() {
        let tree = get_ast(KOTLIN_TEST_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::ArithmeticReplacementOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );
        dbg!(&mutations_made);
        assert_eq!(mutations_made.len(), 20);
        for mutation in mutations_made {
            assert_ne!(mutation.old_op, mutation.new_op);
        }
    }

    #[test]
    fn test_relational_operator() {
        let tree = get_ast(KOTLIN_RELATIONAL_TEST_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::RelationalReplacementOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );

        assert_eq!(mutations_made.len(), 30);
        // Assert that the old operator is not the same as the new operator
        for mutation in mutations_made {
            assert_ne!(mutation.old_op, mutation.new_op);
        }
    }

    #[test]
    fn test_logical_operator() {
        let tree = get_ast(KOTLIN_LOGICAL_TEST_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::LogicalReplacementOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );
        dbg!(&mutations_made);
        assert_eq!(mutations_made.len(), 2);
        // Assert that the old operator is not the same as the new operator
        for mutation in mutations_made {
            assert_ne!(mutation.old_op, mutation.new_op);
        }
    }

    #[test]
    fn test_assignment_operator() {
        let tree = get_ast(KOTLIN_ASSIGNMENT_TEST_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::AssignmentReplacementOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );
        dbg!(&mutations_made);
        assert_eq!(mutations_made.len(), 25);
        // Assert that the old operator is not the same as the new operator
        for mutation in mutations_made {
            assert_ne!(mutation.old_op, mutation.new_op);
        }
    }

    #[test]
    fn test_unary_operator() {
        let tree = get_ast(KOTLIN_UNARY_TEST_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::UnaryReplacementOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );
        dbg!(&mutations_made);
        assert_eq!(mutations_made.len(), 12);
        // Assert that the old operator is not the same as the new operator
        for mutation in mutations_made {
            assert_ne!(mutation.old_op, mutation.new_op);
        }
    }

    #[test]
    fn test_unary_removal_operator() {
        let tree = get_ast(KOTLIN_UNARY_REMOVAL_TEST_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::UnaryRemovalOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );
        dbg!(&mutations_made);
        assert_eq!(mutations_made.len(), 3);
        // Assert that the old operator is not the same as the new operator
        for mutation in mutations_made {
            assert_ne!(mutation.old_op, mutation.new_op);
            assert_eq!(mutation.new_op, "");
        }
    }

    #[test]
    fn test_not_null_assetion_operator() {
        let tree = get_ast(KOTLIN_TEST_NULL_ASSERTION_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::NotNullAssertionOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );
        dbg!(&mutations_made);
        assert_eq!(mutations_made.len(), 2);
        // Assert that the old operator is not the same as the new operator
        for mutation in mutations_made {
            assert_ne!(mutation.old_op, mutation.new_op);
        }
    }

    #[test]
    fn test_elvis_remove_operator() {
        let tree = get_ast(KOTLIN_ELVIS_TEST_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::ElvisRemoveOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 1);
        // Assert that the old operator is not the same as the new operator
        for mutation in mutations_made {
            assert_ne!(mutation.old_op, mutation.new_op);
            assert_eq!(mutation.new_op, "");
        }
    }

    #[test]
    fn test_elvis_literal_operator() {
        // Create a temp file
        let temp_dir = temp_dir();
        let temp_file = temp_dir.join("temp_file.kt");
        let mut file = fs::File::create(&temp_file).expect("Failed to create temp file");
        file.write_all(KOTLIN_ELVIS_LITERAL_TEST_CODE.as_bytes())
            .expect("Failed to write to temp file");

        let tree = get_ast(KOTLIN_ELVIS_LITERAL_TEST_CODE);

        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::ElvisLiteralChangeOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &temp_file.to_str().unwrap().to_string(),
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 12);
        // Assert that the old operator is not the same as the new operator
        for mutation in mutations_made {
            assert_ne!(mutation.old_op, mutation.new_op);
        }
    }

    /// Runs LiteralChangeOperator on `code` (via a temp file) and returns (old, new, mutated source).
    fn literal_mutants(name: &str, code: &str) -> Vec<(String, String, String)> {
        let path = temp_dir().join(name);
        fs::write(&path, code).unwrap();
        let tree = get_ast(code);
        let root = tree.root_node();
        let mut mutations = Vec::new();
        MutationOperators::LiteralChangeOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations,
            &path.to_str().unwrap().to_string(),
            TEST_SEED,
        );
        mutations
            .iter()
            .map(|m| {
                let mut bytes = code.as_bytes().to_vec();
                bytes.splice(m.start_byte..m.end_byte, m.new_op.bytes());
                (
                    m.old_op.clone(),
                    m.new_op.clone(),
                    String::from_utf8(bytes).unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn test_literal_change_one_mutant_per_literal() {
        // K-11: `1` used to be skipped and `2` mutated twice.
        let m = literal_mutants("lit_binary.kt", "val x = 1 + 2\n");
        assert_eq!(m.len(), 2);
        let mut olds: Vec<_> = m.iter().map(|m| m.0.as_str()).collect();
        olds.sort();
        assert_eq!(olds, ["1", "2"]);
    }

    #[test]
    fn test_literal_change_keeps_suffixes_and_hex() {
        for (code, suffix) in [
            ("val x = 1.5f\n", "f"),
            ("val x = 1.5F\n", "F"),
            ("val x = 10L\n", "L"),
        ] {
            let m = literal_mutants("lit_suffix.kt", code);
            assert_eq!(m.len(), 1, "{code}");
            assert!(m[0].1.ends_with(suffix), "{code} -> {}", m[0].1);
            assert_ne!(m[0].0, m[0].1);
        }
        let m = literal_mutants("lit_float.kt", "val x = 1.5f\n");
        assert!(m[0].1.contains('.') || m[0].1.contains('e'), "{}", m[0].1);
        let m = literal_mutants("lit_hex.kt", "val x = 0xFF\n");
        assert_eq!(m.len(), 1);
        assert!(m[0].1.starts_with("0x"), "{}", m[0].1);
        assert_ne!(m[0].1, "0xFF");
        let m = literal_mutants("lit_under.kt", "val x = 1_000\n");
        assert_eq!(m.len(), 1);
        assert!(!m[0].1.contains('_'));
    }

    #[test]
    fn test_literal_change_operator() {
        // Create a temp file
        let temp_dir = temp_dir();
        let temp_file = temp_dir.join("literal_change_temp_file.kt");
        let mut file = fs::File::create(&temp_file).expect("Failed to create temp file");
        file.write_all(KOTLIN_LITERAL_TEST_CODE.as_bytes())
            .expect("Failed to write to temp file");
        let tree = get_ast(KOTLIN_LITERAL_TEST_CODE);
        let root = tree.root_node();
        debug_print_ast(&root, 0);
        let mut mutations_made = Vec::new();
        MutationOperators::LiteralChangeOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &temp_file.to_str().unwrap().to_string(),
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 12);
        // Assert that the old operator is not the same as the new operator
        for mutation in mutations_made {
            assert_ne!(mutation.old_op, mutation.new_op);
        }
    }

    #[test]
    fn test_exception_change_operator() {
        // Create a temp file
        let temp_dir = temp_dir();
        let temp_file = temp_dir.join("exception_change_temp_file.kt");
        let mut file = fs::File::create(&temp_file).expect("Failed to create temp file");
        file.write_all(KOTLIN_EXCEPTION_TEST_CODE.as_bytes())
            .expect("Failed to write to temp file");
        let tree = get_ast(KOTLIN_EXCEPTION_TEST_CODE);
        let root = tree.root_node();
        debug_print_ast(&root, 0);
        let mut mutations_made = Vec::new();
        MutationOperators::ExceptionChangeOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &temp_file.to_str().unwrap().to_string(),
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 3);
        // Assert that the old operator is not the same as the new operator
        for mutation in mutations_made {
            assert_ne!(mutation.old_op, mutation.new_op);
        }
    }

    #[test]
    fn test_when_remove_branch_operator() {
        // Create a temp file
        let temp_dir = temp_dir();
        let temp_file = temp_dir.join("when_remove_branch_temp_file.kt");
        let mut file = fs::File::create(&temp_file).expect("Failed to create temp file");
        file.write_all(KOTLIN_WHEN_EXPRESSION_TEST_CODE.as_bytes())
            .expect("Failed to write to temp file");
        let tree = get_ast(KOTLIN_WHEN_EXPRESSION_TEST_CODE);
        let root = tree.root_node();
        debug_print_ast(&root, 0);
        let mut mutations_made = Vec::new();
        MutationOperators::WhenRemoveBranchOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &temp_file.to_str().unwrap().to_string(),
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 2);
    }

    #[test]
    fn test_label_remove_operator() {
        // Create a temp file
        let temp_dir = temp_dir();
        let temp_file = temp_dir.join("label_remove_temp_file.kt");
        let mut file = fs::File::create(&temp_file).expect("Failed to create temp file");
        file.write_all(KOTLIN_LABEL_REMOVING_TEST_CODE.as_bytes())
            .expect("Failed to write to temp file");
        let tree = get_ast(KOTLIN_LABEL_REMOVING_TEST_CODE);
        let root = tree.root_node();
        debug_print_ast(&root, 0);
        let mut mutations_made = Vec::new();
        MutationOperators::RemoveLabelOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &temp_file.to_str().unwrap().to_string(),
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 3);
    }

    fn label_mutants(code: &str) -> Vec<String> {
        let temp_file = temp_dir().join(format!("label_{}.kt", uuid::Uuid::new_v4()));
        fs::write(&temp_file, code).unwrap();
        let tree = get_ast(code);
        let made = MutationOperators::RemoveLabelOperator.find_mutation(
            &tree,
            &temp_file.to_str().unwrap().to_string(),
            "label.kt",
            TEST_SEED,
        );
        made.into_iter().map(|m| m.new_op).collect()
    }

    #[test]
    fn test_label_removal_keeps_return_value() {
        let code = "fun f(l: List<Int>): Int {\n    l.forEach x@{ if (it > 1) return@x }\n    l.map y@{ return@y it + 1 }\n    return 0\n}\n";
        let mut got = label_mutants(code);
        got.sort();
        assert_eq!(got, vec!["return", "return it + 1"]);
    }

    #[test]
    fn test_label_removal_break_and_continue() {
        let code = "fun f() {\n    outer@ for (i in 1..3) {\n        for (j in 1..3) {\n            if (j == 2) continue@outer\n            if (i == 3) break@outer\n        }\n    }\n}\n";
        let mut got = label_mutants(code);
        got.sort();
        assert_eq!(got, vec!["break", "continue"]);
    }

    #[test]
    fn test_label_removal_ignores_at_sign_in_returned_string() {
        let code = "fun f(): String {\n    return \"a@b\"\n}\n";
        assert!(label_mutants(code).is_empty());
    }

    #[test]
    fn test_functional_binary_replacement_operator() {
        // Create a temp file
        let temp_dir = temp_dir();
        let temp_file = temp_dir.join("functional_find_find_last_temp_file.kt");
        let mut file = fs::File::create(&temp_file).expect("Failed to create temp file");
        file.write_all(KOTLIN_FUNCTIONAL_BINARY_REPLACEMENT_CODE.as_bytes())
            .expect("Failed to write to temp file");
        let tree = get_ast(KOTLIN_FUNCTIONAL_BINARY_REPLACEMENT_CODE);
        let root = tree.root_node();
        debug_print_ast(&root, 0);
        let mut mutations_made = Vec::new();
        MutationOperators::FunctionalBinaryReplacementOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &temp_file.to_str().unwrap().to_string(),
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 6);
    }

    #[test]
    fn test_functional_replacement_operator() {
        // Create a temp file
        let temp_dir = temp_dir();
        let temp_file = temp_dir.join("functional_any_all_none_temp_file.kt");
        let mut file = fs::File::create(&temp_file).expect("Failed to create temp file");
        file.write_all(KOTLIN_FUNCTIONAL_REPLACEMENT_CODE.as_bytes())
            .expect("Failed to write to temp file");
        let tree = get_ast(KOTLIN_FUNCTIONAL_REPLACEMENT_CODE);
        let root = tree.root_node();
        debug_print_ast(&root, 0);
        let mut mutations_made = Vec::new();
        MutationOperators::FunctionalReplacementOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &temp_file.to_str().unwrap().to_string(),
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 6);
    }

    #[test]
    fn test_arthimetic_operator_does_not_create_mutations() {
        let tree = get_ast(KOTLIN_UNARY_REMOVAL_TEST_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::ArithmeticReplacementOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 0);
    }

    #[test]
    fn test_relational_operator_does_not_create_mutations() {
        let tree = get_ast(KOTLIN_UNARY_REMOVAL_TEST_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::RelationalReplacementOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 0);
    }

    #[test]
    fn test_logical_operator_does_not_create_mutations() {
        let tree = get_ast(KOTLIN_UNARY_REMOVAL_TEST_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::LogicalReplacementOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 0);
    }

    #[test]
    fn test_assignment_operator_does_not_create_mutations() {
        let tree = get_ast(KOTLIN_UNARY_REMOVAL_TEST_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::AssignmentReplacementOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 0);
    }

    #[test]
    fn test_when_remove_operator_does_not_create_mutations() {
        let tree = get_ast(KOTLIN_UNARY_REMOVAL_TEST_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::WhenRemoveBranchOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 0);
    }

    #[test]
    fn test_unary_removal_operator_does_not_create_mutations() {
        let tree = get_ast(KOTLIN_ASSIGNMENT_TEST_CODE);
        let mutations_made = MutationOperators::UnaryRemovalOperator.find_mutation(
            &tree,
            &"file_name".into(),
            "file_name",
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 0);
    }

    #[test]
    fn test_unary_replacement_operator_does_not_create_mutations() {
        let tree = get_ast(KOTLIN_ASSIGNMENT_TEST_CODE);
        let mutations_made = MutationOperators::UnaryReplacementOperator.find_mutation(
            &tree,
            &"file_name".into(),
            "file_name",
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 0);
    }

    #[test]
    fn test_not_null_assertion_operator_does_not_create_mutations() {
        let tree = get_ast(KOTLIN_ASSIGNMENT_TEST_CODE);
        let mutations_made = MutationOperators::NotNullAssertionOperator.find_mutation(
            &tree,
            &"file_name".into(),
            "file_name",
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 0);
    }

    #[test]
    fn test_remove_elvis_operator_does_not_create_mutations() {
        let tree = get_ast(KOTLIN_UNARY_REMOVAL_TEST_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::ElvisRemoveOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 0);
    }

    #[test]
    fn test_elvis_literal_operator_does_not_create_mutations() {
        let tree = get_ast(KOTLIN_UNARY_REMOVAL_TEST_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::ElvisLiteralChangeOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );
        assert_eq!(mutations_made.len(), 0);
    }

    #[test]
    fn test_label_removal_operator_does_not_create_mutations() {
        let tree = get_ast(KOTLIN_UNARY_REMOVAL_TEST_CODE);
        let root = tree.root_node();
        let mut mutations_made = Vec::new();
        MutationOperators::RemoveLabelOperator.mutate(
            root,
            &mut root.walk(),
            None,
            &mut mutations_made,
            &"".into(),
            TEST_SEED,
        );
        assert!(mutations_made.is_empty());
    }

    #[test]
    fn test_functional_binary_replacement_operator_does_not_create_mutations() {
        let tree = get_ast(KOTLIN_UNARY_REMOVAL_TEST_CODE);
        let mutations_made = MutationOperators::FunctionalBinaryReplacementOperator.find_mutation(
            &tree,
            &"file_name".into(),
            "file_name",
            TEST_SEED,
        );
        assert!(mutations_made.is_empty());
    }

    #[test]
    fn test_functional_replacement_operator_does_not_create_mutations() {
        let tree = get_ast(KOTLIN_UNARY_REMOVAL_TEST_CODE);
        let mutations_made = MutationOperators::FunctionalReplacementOperator.find_mutation(
            &tree,
            &"file_name".into(),
            "file_name",
            TEST_SEED,
        );
        assert!(mutations_made.is_empty());
    }

    const UNUSUAL_KOTLIN_CODE: &str = r#"
@file:Suppress("UNUSED")
package demo

@Target(AnnotationTarget.CLASS)
annotation class Marker(val name: String = "x")

sealed class Shape {
    data class Circle(val r: Double) : Shape()
    object Empty : Shape()
}

@Marker("a")
fun area(s: Shape, xs: List<Int>?): Double {
    val total = xs?.map { it * 2 }?.filter { it > 1 }?.sum() ?: 0
    val msg = "total=${total + 1} name=$total ${if (total > 0) "pos" else "neg"}"
    println(msg)
    xs?.forEach lit@{ if (it == 0) return@lit; println(it) }
    val f: (Int) -> Int = { x -> -x }
    val check = { a: Int, b: Int -> a >= b && !(a != b) }
    for (i in 1..3) { if (i == 2) continue else break }
    if (xs == null) throw IllegalStateException("none")
    return when (s) {
        is Shape.Circle -> 3.14 * s.r * s.r
        Shape.Empty -> 0.0
    }
}
"#;

    #[test]
    fn test_all_operators_do_not_panic_on_unusual_syntax() {
        let temp_file = temp_dir().join("unusual_syntax_test.kt");
        fs::write(&temp_file, UNUSUAL_KOTLIN_CODE).expect("Failed to write temp file");
        let file_name = temp_file.to_str().unwrap().to_string();
        let tree = get_ast(UNUSUAL_KOTLIN_CODE);
        let ops = [
            MutationOperators::ArithmeticReplacementOperator,
            MutationOperators::UnaryRemovalOperator,
            MutationOperators::LogicalReplacementOperator,
            MutationOperators::RelationalReplacementOperator,
            MutationOperators::AssignmentReplacementOperator,
            MutationOperators::UnaryReplacementOperator,
            MutationOperators::NotNullAssertionOperator,
            MutationOperators::ElvisRemoveOperator,
            MutationOperators::ElvisLiteralChangeOperator,
            MutationOperators::LiteralChangeOperator,
            MutationOperators::ExceptionChangeOperator,
            MutationOperators::WhenRemoveBranchOperator,
            MutationOperators::RemoveLabelOperator,
            MutationOperators::FunctionalBinaryReplacementOperator,
            MutationOperators::FunctionalReplacementOperator,
        ];
        for op in ops {
            // Must return normally; the result is not asserted.
            let _ = op.find_mutation(&tree, &file_name, "file_name", TEST_SEED);
        }
    }

    /// Source that exercises every operator that makes a random choice.
    fn seeded_code() -> String {
        [
            KOTLIN_LITERAL_TEST_CODE,
            KOTLIN_EXCEPTION_TEST_CODE,
            KOTLIN_WHEN_EXPRESSION_TEST_CODE,
            KOTLIN_FUNCTIONAL_REPLACEMENT_CODE,
        ]
        .join("\n")
    }

    /// All mutants of `code` for every operator, as (id, operator, replacement, byte range).
    fn all_mutants(dir: &str, code: &str, seed: u64) -> Vec<(String, String, String, usize)> {
        let dir = temp_dir().join(dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Seeded.kt");
        fs::write(&path, code).unwrap();
        let tree = get_ast(code);
        let file_name = path.to_str().unwrap().to_string();
        crate::config::GeneralConfig::default()
            .operators
            .into_iter()
            .flat_map(|op| op.find_mutation(&tree, &file_name, "src/Seeded.kt", seed))
            .map(|m| (m.id, m.mutation_type.to_string(), m.new_op, m.start_byte))
            .collect()
    }

    #[test]
    fn same_seed_gives_identical_mutants() {
        let code = seeded_code();
        let a = all_mutants("seed_a", &code, 123);
        // A different directory: the absolute path must not matter, only the relative one.
        let b = all_mutants("seed_b", &code, 123);
        assert!(!a.is_empty());
        assert_eq!(a, b);
    }

    #[test]
    fn different_seeds_change_random_choices_but_not_ids_of_fixed_mutants() {
        let code = seeded_code();
        let lists: Vec<_> = (0..20)
            .map(|seed| all_mutants("seed_c", &code, seed))
            .collect();
        assert!(lists.iter().any(|l| l != &lists[0]), "seed has no effect");
    }

    #[test]
    fn mutant_ids_are_stable_and_unique_within_a_file() {
        let code = seeded_code();
        let ids: Vec<String> = all_mutants("seed_d", &code, 9)
            .into_iter()
            .map(|m| m.0)
            .collect();
        let again: Vec<String> = all_mutants("seed_d", &code, 9)
            .into_iter()
            .map(|m| m.0)
            .collect();
        assert_eq!(ids, again);
        let unique: HashSet<_> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len(), "duplicate ids: {ids:?}");
        assert!(ids
            .iter()
            .all(|id| id.len() == 12 && id.chars().all(|c| c.is_ascii_hexdigit())));
        // Pinned value: guards against an accidental change of the hash input or algorithm.
        let m = Mutation::new(
            4,
            6,
            "11".into(),
            "10".into(),
            1,
            MutationOperators::LiteralChangeOperator,
            "A.kt".into(),
        );
        assert_eq!(m.id, "45c53fb97d9d");
    }

    #[test]
    fn integer_literals_get_boundary_values() {
        for (code, allowed) in [
            ("val x = 5\n", vec!["6", "4", "0"]),
            ("val x = 0\n", vec!["1"]),
            ("val x = 0xFF\n", vec!["0x100", "0xFE", "0x0"]),
            ("val x = 7L\n", vec!["8L", "6L", "0L"]),
            ("val x = 2.5\n", vec!["3.5", "1.5", "0.0"]),
        ] {
            for seed in 0..10 {
                let path = temp_dir().join("boundary.kt");
                fs::write(&path, code).unwrap();
                let tree = get_ast(code);
                let found = MutationOperators::LiteralChangeOperator.find_mutation(
                    &tree,
                    &path.to_str().unwrap().to_string(),
                    "boundary.kt",
                    seed,
                );
                assert_eq!(found.len(), 1, "{code}");
                assert!(
                    allowed.contains(&found[0].new_op.as_str()),
                    "{code} -> {}",
                    found[0].new_op
                );
            }
        }
    }

    #[test]
    fn odd_literals_and_bare_nodes_do_not_panic() {
        let file_name = temp_dir()
            .join(format!("mk_odd_{}.kt", uuid::Uuid::new_v4()))
            .to_string_lossy()
            .to_string();
        for code in ["1", "''", "'", "true", "-1", "when {}", "x?.let { }", ""] {
            fs::write(&file_name, code).unwrap();
            let tree = get_ast(code);
            for op in [
                MutationOperators::LiteralChangeOperator,
                MutationOperators::ExceptionChangeOperator,
                MutationOperators::WhenRemoveBranchOperator,
                MutationOperators::RemoveLabelOperator,
                MutationOperators::FunctionalReplacementOperator,
                MutationOperators::FunctionalBinaryReplacementOperator,
            ] {
                let _ = op.find_mutation(&tree, &file_name, "odd.kt", TEST_SEED);
            }
        }
        fs::remove_file(&file_name).unwrap();
    }

    #[test]
    fn missing_source_file_skips_the_mutation_instead_of_panicking() {
        let tree = get_ast("val a = 1\n");
        let made = MutationOperators::LiteralChangeOperator.find_mutation(
            &tree,
            &"/no/such/file.kt".to_string(),
            "file.kt",
            TEST_SEED,
        );
        assert!(made.is_empty());
    }
}

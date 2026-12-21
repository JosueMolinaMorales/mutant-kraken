# Mutant-Kraken Changelog

All notable changes to this project will be documented in this file.

For guidance on how to write a good changelog, see [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

For quick reference:

Types of changes

- **Added** for new features.
- **Changed** for changes in existing functionality.
- **Deprecated** for soon-to-be removed features.
- **Removed** for now removed features.
- **Fixed** for any bug fixes.
- **Security** in case of vulnerabilities.

## [Unreleased]

## [0.2.0] - 2026-12-21 "Trust"

This release makes results correct and repeatable. Many runs from 0.1.x reported wrong
results; re-run your projects after upgrading.

### Added

- `mutate --threshold <0-100>` and `general.threshold`: exit with code 2 when the mutation score is below it. Reports are written first; the check is skipped when the score is n/a.
- `mutate --dry-run`: find and list mutants (count per operator, seed) without running Gradle. Works without a `gradlew`.
- `mutate --seed <u64>` and `general.seed`: runs with the same seed and code give the same mutants. Without one, a random seed is picked and printed.
- Stable mutant ids (12 hex chars, from path, byte range, operator and replacement), shown in all outputs.
- `mutant-kraken-dist/mutation-report.json` in the Stryker mutation-testing-report-schema format (schemaVersion 2). Its `low` threshold follows `--threshold`.
- `general.test_timeout_secs` (default 120): the per-mutant Gradle test timeout.
- `general.build_threads` (default `min(4, CPUs / 2)`): how many Gradle builds run in parallel.
- `ignore.ignore_paths`: path regexes to skip. Test source sets (`src/test`, etc.) are skipped by default.
- Literal mutations use boundary values (`n+1`, `n-1`, `0`).
- `AGENTS.md`: how to build, test and contribute.
- An edge-case Kotlin fixture and e2e test (same-named files, `src/test` helpers, sealed `when`, infinite loop, inline functions).

### Changed

- Gradle no longer runs `clean` before every mutant. The demo run went from about 7 minutes to about 1.
- Each mutant runs only its matching tests (`--tests <File>Test`).
- A mutant is `Killed` only when the JUnit XML shows a failing test. Other non-zero exits (OOM, daemon crash, "No tests found") are `Failed`.
- The mutation score counts timeouts as detected and shows n/a when nothing can be scored.
- The project copy skips build output and caches, and no longer follows symlinks.
- Each file is parsed with its own tree-sitter parser instead of one shared behind a lock.
- CI moved from CircleCI to GitHub Actions; releases run on `v*` tags.
- `mutant-kraken-macros` is used as a workspace path dependency (0.1.2).
- Test fixtures use Gradle 8.11.1, Kotlin 2.0.21 and JVM 17, and run on JDK 17 to 23.
- `assert_cmd` and `predicates` are dev-dependencies only.

### Fixed

- The `--tests` filter was computed but never passed to Gradle.
- Backups were keyed by file name, so same-named files in different folders overwrote each other.
- An ignored directory name in the project's parent path (for example `/home/me/build/app`) hid every file.
- Remove mutations inserted the literal text `RemoveOperator` into the code.
- `config --setup` wrote a template that did not parse; a bad config file is now an error.
- Unknown or missing tree-sitter nodes no longer panic.
- Each literal is mutated once, and `f`/`L` suffixes and hex literals are kept.
- A timed-out mutant now kills the whole Gradle process group, not only `gradlew`.
- Gradle output no longer fills the pipe and shows up as a false `Timeout`.
- Line numbers in output were off by 9.
- Mutated files kept LF only and lost the trailing newline; CRLF and the last newline are now kept.
- A non-`.kt` mutant path was reported as `BuildFailed` instead of a tool error (`Failed`).
- A panic during a mutant skipped restoring the file; setup panics are now errors.
- `KotlinTypes::as_str` was wrong for multi-word node names.

### Security

- Removed the CircleCI badge URL that contained a token.

## [0.1.5] - 2024-07-08

### Fixed

- Fixed the issue where the sha256 was not properly set in the formula for the homebrew package. This was causing the package to not be installed properly. Addressed this by adding a check to the `Update Formula` step in the CI pipeline to ensure that the version is new so that the sha is not overwritten.

## [0.1.4] - 2024-07-01

### Fixed

- Fixed assets not being properly copied to the target directory when building the project.

## [0.1.3] - 2024-07-01

### Security

- Updated `tree-sitter` to 0.22.6
- Updated `tree-sitter-kotlin` to 0.3.6

### Changed

- Changed how the `KotlinTypes` enum is created by utilizing Rust's Procedural macros
- Updated the structure of the project by created a workspace and moving the project into a `mutant-kraken` subdirectory
- Updated `config.yml` to use the new structure of the project

### Added

- Added a new crate called `mutant-kraken-macros` which contains the procedural macros used to generate the `KotlinTypes` enum

### Removed

- Removed the `KotlinTypes::LineStringLiteral` variant that was used throughout the project. This type no longer exists in the `kotlin-tree-sitter` AST.

## [0.1.2] - 2024-07-01

### Added

- Added publishing for Linux using homebrew
- Added publishing to cargo crates.io within ci

## [0.1.1-beta] - 2024-09-05

### Fixed

- Fixed bug where tool would crash because of missing kotlin types in the AST. This was caused by the tool being moved to the most recent version of `kotlin-tree-sitter` without updating the AST types in the mutation operators. The version of `kotlin-tree-sitter` has been downgraded to the previous version to fix this issue. Will come back to this issue in a future release.
- Fixed a bug where the tool would crash because of unwrapping a null value while trying to fine `LabelRemoveOperator` mutations. This was cause by a bad condition in an if statement.
- Fixed an issue where string literals were not mutated correctly.

## [0.1.0-beta] - 2024-09-04

Welcome to the first release of Mutant-Kraken! This is a beta release, so please report any issues you find.

### Added

- Initial release of Mutant-Kraken
- 7 new Kotlin-specific mutation operators
- 8 traditional mutation operators
- Ability to configure the tool using a json file
- Updated README with installation and usage instructions
- ... and more!

[![CI](https://github.com/JosueMolinaMorales/mutant-kraken/actions/workflows/ci.yml/badge.svg)](https://github.com/JosueMolinaMorales/mutant-kraken/actions/workflows/ci.yml)

# Mutant Kraken

A kotlin mutation testing tool built in Rust.

```
#################################################################################################################################

 /$$      /$$             /$$                           /$$           /$$   /$$                    /$$
| $$$    /$$$            | $$                          | $$          | $$  /$$/                   | $$
| $$$$  /$$$$ /$$   /$$ /$$$$$$    /$$$$$$  /$$$$$$$  /$$$$$$        | $$ /$$/   /$$$$$$  /$$$$$$ | $$   /$$  /$$$$$$  /$$$$$$$
| $$ $$/$$ $$| $$  | $$|_  $$_/   |____  $$| $$__  $$|_  $$_/        | $$$$$/   /$$__  $$|____  $$| $$  /$$/ /$$__  $$| $$__  $$
| $$  $$$| $$| $$  | $$  | $$      /$$$$$$$| $$  \ $$  | $$          | $$  $$  | $$  \__/ /$$$$$$$| $$$$$$/ | $$$$$$$$| $$  \ $$
| $$\  $ | $$| $$  | $$  | $$ /$$ /$$__  $$| $$  | $$  | $$ /$$      | $$\  $$ | $$      /$$__  $$| $$_  $$ | $$_____/| $$  | $$
| $$ \/  | $$|  $$$$$$/  |  $$$$/|  $$$$$$$| $$  | $$  |  $$$$/      | $$ \  $$| $$     |  $$$$$$$| $$ \  $$|  $$$$$$$| $$  | $$
|__/     |__/ \______/    \___/   \_______/|__/  |__/   \___/        |__/  \__/|__/      \_______/|__/  \__/ \_______/|__/  |__/

#################################################################################################################################
```

## Table of Contents

- [Mutant Kraken](#mutant-kraken)
  - [Table of Contents](#table-of-contents)
  - [Installation](#installation)
  - [Usage](#usage)
    - [Commands](#commands)
  - [How it works](#how-it-works)
    - [Gathering the files](#gathering-the-files)
    - [Gathering Mutations](#gathering-mutations)
    - [Generating Mutations](#generating-mutations)
    - [Running the tests](#running-the-tests)
  - [Operators](#operators)
    - [Arithmetic Replacement Operator](#arithmetic-replacement-operator)
    - [Unary Removal Operator](#unary-removal-operator)
    - [Logical Replacement Operator](#logical-replacement-operator)
    - [Relational Replacement Operator](#relational-replacement-operator)
    - [Assignment Replacement Operator](#assignment-replacement-operator)
    - [Unary Replacement Operator](#unary-replacement-operator)
    - [Not Null Assertion Operator](#not-null-assertion-operator)
    - [Elvis Remove Operator](#elvis-remove-operator)
    - [Elvis Litera Change Operator](#elvis-litera-change-operator)
    - [Literal Change Operator](#literal-change-operator)
    - [Exception Change Operator](#exception-change-operator)
    - [When Remove Branch Operator](#when-remove-branch-operator)
    - [Remove Label Operator](#remove-label-operator)
    - [Functional Binary Replacement Operator](#functional-binary-replacement-operator)
    - [Functional Replacement Operator](#functional-replacement-operator)
  - [Configuration](#configuration)
    - [General Configuration](#general-configuration)
      - [timeout](#timeout)
      - [operators](#operators-1)
    - [Ignore Configuration](#ignore-configuration)
      - [ignore_files](#ignore_files)
      - [ignore_directories](#ignore_directories)
    - [Threading Configuration](#threading-configuration)
      - [max_threads](#max_threads)
    - [Output Configuration](#output-configuration)
      - [disable_end_table](#disable_end_table)
    - [Logging Configuration](#logging-configuration)
      - [log_level](#log_level)
    - [Example JSON](#example-json)
  - [Contributing](#contributing)
  - [Notes](#notes)

## Installation

Mutant Kraken is currently in beta and is not ready for production use.

To install:

1. Ensure you have homebrew installed. If not, install it by running the following command in your terminal:

```bash
/bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)"
```

2. Install the Mutant Kraken tap by running the following command in your terminal:

```bash
brew tap JosueMolinaMorales/mutant-kraken
```

3. Install Mutant Kraken by running the following command in your terminal:

```bash
brew install mutant-kraken
```

4. Verify the installation by running the following command in your terminal:

```bash
mutant-kraken -v
```

You can also install Mutant-Kraken with the Rust toolchain:

```bash
cargo install mutant-kraken
```

This will install Mutant-Kraken in `~/.cargo/bin` by default.

## Usage

Mutant-Kraken is a mutation testing tool for Kotlin. It is currently in Beta. Please expect issues. If you come across any issues, please report them through the issues tab on the GitHub repository.

### Commands

- `mutant-kraken help` or `mutant-kraken -h`: Prints the help menu.
- `mutant-kraken mutate [PATH]`: Runs the mutation testing tool on the path provided, or the current directory if no path is provided.
- `mutant-kraken mutate [PATH] --threshold <0-100>`: Fails the run when the mutation score is below the value. The reports are still written, then the exit code is `2`. If the score is `n/a` (nothing to score), the threshold is skipped and the run does not fail. The config key `general.threshold` does the same; the flag wins over the config.
- `mutant-kraken mutate [PATH] --dry-run`: Lists the mutants and stops. It finds files, gathers mutants (same `--seed`, same ids as a real run), writes `mutant-kraken-dist/mutations/mutations.json` and the mutant files, then prints the number of files, mutants per operator and the seed. No Gradle, no build, no tests, no backups, no `output.csv`, `report.html`, `mutation-report.json` or `mutation-report.sarif`. It needs no `gradlew`. `--threshold` is skipped (a message says so). Exit code `0`.
- `mutant-kraken config`: Displays information about how to setup the config file.
- `mutant-kraken clean`: Removes the mutant-kraken-dist directory

### Exit codes

| Code | Meaning |
|---|---|
| `0` | The run finished (and the score met `--threshold`, if one was set). |
| `2` | The mutation score is below the threshold. |
| other non-zero | A tool error or a crash. |

## How it works

Mutant-Kraken has 5 stages:

1. Gathering the files within the given directory
2. Gathering mutations for each file
3. Generating mutations for each file
4. Running the tests for each mutation

### Gathering the files

In this step, the tool looks at the given path and locates all potential Kotlin files to be mutated. It ignores any files that are not Kotlin files and follows the config that is provided.

If in the config you state that you do not want to mutate any files that end in `Test.kt`, then it will ignore any files that end in `Test.kt`. As well as ignoring any directories, for example the `build` directory

Example mk.config.json file that ignores all files that end in `Test.kt` and ignores the `build` directory:

```json
"ignore": {
        "ignore_files": [
            "^.*Test\\.[^.]*$"
        ],
        "ignore_directories": [
            "build",
        ]
  }
```

### Gathering Mutations

In this step, the tool looks at each file and gathers all the mutations that can be made for each file. It then stores the mutations in a file called `mutations.json` in the `mutant-kraken-dist` directory.

### Generating Mutations

In this step, the tool generates all the mutation files and stores them in the `mutant-kraken-dist/mutations` directory.

### Running the tests

In this step, the tool runs the tests for each mutation and stores the results in the `mutant-kraken-dist/results` directory.

### Outputs

All output goes to `mutant-kraken-dist/` in the project: `output.csv`, `report.html`, `mutation-report.json` and `mutation-report.sarif`.

`report.html` is one file that works offline. It shows the score, the survivors, and the source with each mutant under its line. Press `n` and `p` to walk the survivors.

![The report.html page for the demo project](docs/report.png)

`mutation-report.json` follows the Stryker [mutation-testing-report-schema](https://github.com/stryker-mutator/mutation-testing-elements/tree/master/packages/report-schema) (schemaVersion 2). Files are keyed by path relative to the project root. View it with Stryker's mutation-testing-elements HTML viewer, or upload it to the Stryker dashboard. Result mapping: `Killed`, `Survived` and `Timeout` stay as they are, `BuildFailed` is `CompileError`, `Failed` is `RuntimeError`, `InProgress` is `Pending`.

`mutation-report.sarif` is a SARIF 2.1.0 log for GitHub code scanning. It has one rule per operator and one warning per surviving mutant (a timed-out mutant is a note). Killed mutants are not listed. Paths are relative to the project root, and each result carries the mutant id as a `partialFingerprints` entry so GitHub matches the same mutant across runs. Upload it from GitHub Actions:

```yaml
- run: mutant-kraken mutate .
- uses: github/codeql-action/upload-sarif@v3
  if: always()
  with:
    sarif_file: mutant-kraken-dist/mutation-report.sarif
```

The job needs the `security-events: write` permission. Surviving mutants then show up under Security > Code scanning and as annotations on the pull request.

### Mutation score

```
score = (killed + timeout) / (killed + timeout + survived) * 100
```

Timeouts count as detected, like kills (the Stryker and PIT convention). `BuildFailed`, `Failed` and `InProgress` mutants are left out of the score. If no mutant can be scored, the score prints as `n/a`. The CLI table and the HTML report use the same calculation.

## Operators

### Arithmetic Replacement Operator

Replaces an arithmetic operator with a different arithmetic operator

### Unary Removal Operator

Removes a unary operator

### Logical Replacement Operator

Replaces a logical operator with a different logical operator

### Relational Replacement Operator

Replaces a relational operator with a different relational operator

### Assignment Replacement Operator

Replaces an assignment operator with a different assignment operator

### Unary Replacement Operator

Replaces a unary operator with a different unary operator

### Not Null Assertion Operator

Replaces a not null assertion operator with a different not null assertion operator

### Elvis Remove Operator

Removes an elvis operator

### Elvis Litera Change Operator

Changes the literal of an elvis operator

### Literal Change Operator

Changes the literal of a literal

### Exception Change Operator

Changes the exception thrown

### When Remove Branch Operator

Removes a branch from the when statement if the statement has more than one branch

### Remove Label Operator

Removes a label when continuing, breaking, or returning

### Functional Binary Replacement Operator

Changes first() to last() and vice versa or find() to findLast() and vice versa

### Functional Replacement Operator

Changes Any() to All() or None() and vice versa or ForEach() to Map() or Filter() and vice versa

## Configuration

Mutant-Kraken allows you to configure different aspects of the tool.

Here is a breakdown of what can be configured through the `mutantkraken.config.json` file:

### General Configuration

This configuration is general to the tool.

#### timeout

Timeout expects a number and will stop the program after a certain amount of seconds pass

By default, timeout is not set

#### test_timeout_secs

How many seconds one mutant's Gradle test run may take before it is stopped. On expiry the whole Gradle process tree (wrapper, daemon, test JVM) is killed and the mutant is marked `Timeout`. When not set, the timeout is measured: the pre-flight `gradlew test` run is timed and the limit is `clamp(baseline * 3 + 10 s, 20 s, 120 s)`. The chosen value and whether it was measured or configured are printed and logged. A number you set is used as is.

A mutant is `Killed` only if a test failed (a `<failure>` or `<error>` in `build/test-results/test/*.xml`). Any other non-zero Gradle exit (out of memory, a daemon crash, "No tests found") is marked `Failed`.

#### build_threads

How many Gradle builds run at the same time, each in its own copy of the project. Separate from `max_threads`. Each build is heavy (a JVM and a Gradle daemon), so keep it low. Values below 1 count as 1. Default: `min(4, CPUs / 2)`, at least 1.

#### operators

Operators expects a list of the following string:

- ArithmeticReplacementOperator
- UnaryRemovalOperator
- LogicalReplacementOperator
- RelationalReplacementOperator
- AssignmentReplacementOperator
- UnaryReplacementOperator
- NotNullAssertionOperator
- ElvisRemoveOperator
- ElvisLiteralChangeOperator
- LiteralChangeOperator
- ExceptionChangeOperator
- WhenRemoveBranchOperator
- RemoveLabelOperator
- FunctionalBinaryReplacementOperator
- FunctionalReplacementOperator

By default all operators are enabled

### Ignore Configuration

This configuration allows you to ignore files and directories using regex

#### ignore_files

Accepts a list of regex

By default it ignores all files that do not end in `.kt`

#### ignore_directories

Accepts a list of regex

By default it ignores all build directories

#### ignore_paths

Accepts a list of regex matched against the full file path (using `/` separators)

If omitted, it defaults to ignoring test source sets: `src/test`, `src/testFixtures`, `src/androidTest` and any `src/<name>Test` (for example Kotlin multiplatform `src/commonTest`)

### Threading Configuration

#### max_threads

The maxiumum amount of threads the tools is about to use

By default it is set to 30 threads

### Output Configuration

This allows for configuration of the output displayed for the tool

#### disable_end_table

This expects a boolean where true means not to disable the end table

Defaults to false

### Logging Configuration

Thi allows for configuration of the logging

#### log_level

This expects one of the following values:

- trace
- debug
- info
- warn
- error

Case does not matter. Defaults to `info`.

### Example JSON

```json
{
	"general": {
		"timeout": null,
		"operators": [
			"ArithmeticReplacementOperator",
			"AssignmentReplacementOperator"
		]
	},
	"ignore": {
		"ignore_files": ["^.*Test\\.[^.]*$"],
		"ignore_directories": ["dist", "build", "bin", ".gradle", ".idea", "gradle"]
	},
	"threading": { "max_threads": 30 },
	"output": { "display_end_table": false },
	"logging": { "log_level": "info" }
}
```

## Contributing

If you would like to contribute to Mutant-Kraken, please read the [CONTRIBUTING.md](CONTRIBUTING.md) file.

## Notes

- If you are working in a git repository, it is recommended to add the `mutant-kraken-dist` directory to your `.gitignore` file.

//! Agent skill injection, capability discovery, and ephemeral mock test suite (`pica op ...`).

use std::path::PathBuf;

use clap::{Args, Subcommand, ValueEnum};

/// Arguments of `pica op`.
#[derive(Debug, Args)]
pub struct OpArgs {
    /// Operator / Agent integration action to run.
    #[command(subcommand)]
    pub action: OpAction,
}

/// Built-in mock test suite filter for `pica op test` / `pica op mock`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum OpTestSuite {
    /// Run every built-in skill and Agent review sandbox test.
    #[default]
    All,
    /// Verify the emitted `SKILL.md` contract against the live command registry.
    Skill,
    /// Verify 3-mode Agent review routing, optimistic locking, and staged file ops.
    Review,
}

/// Arguments of `pica skill` (and `pica op skill`).
#[derive(Clone, Debug, Default, Args)]
pub struct SkillArgs {
    /// Emit structured JSON instead of raw Markdown (includes exact version & schema fingerprint).
    #[arg(long)]
    pub json: bool,
    /// Optional target directory to write `SKILL.md` into (e.g. `.claude/skills/pica`).
    #[arg(long, value_name = "DIR")]
    pub install: Option<PathBuf>,
    /// Preview the install target and content metadata without writing files.
    #[arg(long)]
    pub dry_run: bool,
    /// Assert this CLI matches the expected Pica version (e.g. `1.0.4` or `v1.0.4`);
    /// exits non-zero when a cached skill is bound to a different version.
    #[arg(long, value_name = "VERSION")]
    pub expect_version: Option<String>,
}

/// Subcommands under `pica op`.
#[derive(Debug, Subcommand)]
pub enum OpAction {
    /// Emit or install the canonical version-pinned `SKILL.md` for AI Agents
    /// (same source of truth as `pica skill` and `pica --skill`).
    Skill(SkillArgs),
    /// Emit the live machine-readable capability & command schema manifest.
    Capabilities {
        /// Emit formatted JSON (default when piped; pass explicitly for guaranteed JSON).
        #[arg(long)]
        json: bool,
    },
    /// Run the built-in ephemeral mock test suite (or a custom JSON scenario)
    /// without ever mutating real user files on disk.
    #[command(visible_alias = "mock")]
    Test {
        /// Which built-in verification suite to execute (ignored when `--scenario` is set).
        #[arg(long, value_enum, default_value_t = OpTestSuite::All)]
        suite: OpTestSuite,
        /// Optional JSON scenario file path (or `-` to read scenario JSON from stdin).
        #[arg(long, value_name = "FILE")]
        scenario: Option<PathBuf>,
        /// Emit structured JSON test results.
        #[arg(long)]
        json: bool,
    },
}

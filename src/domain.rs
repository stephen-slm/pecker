use std::collections::BTreeSet;
use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, JsonSchema)]
#[serde(transparent)]
pub struct ObjectId(#[schemars(regex(pattern = "^(?:[0-9a-f]{40}|[0-9a-f]{64})$"))] pub String);

impl<'de> Deserialize<'de> for ObjectId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

impl ObjectId {
    pub fn parse(value: impl Into<String>) -> Result<Self, String> {
        let value = value.into();
        let valid_length = matches!(value.len(), 40 | 64);
        let valid_chars = value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase());
        if valid_length && valid_chars {
            Ok(Self(value))
        } else {
            Err(format!("invalid Git object ID: {value}"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum GitPath {
    Utf8(String),
    Encoded { display: String, raw_base64: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RepositorySnapshot {
    pub worktree: String,
    pub object_format: ObjectFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ObjectFormat {
    Sha1,
    Sha256,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "backend", rename_all = "snake_case")]
pub enum VcsSnapshot {
    Git,
    #[serde(rename = "gitbutler")]
    GitButler {
        workspace_ref: String,
        stack_id: String,
        stack_name: String,
        branch_name: String,
        applied: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RevisionRange {
    pub base_ref: String,
    pub base_oid: ObjectId,
    pub head_ref: String,
    pub tip_oid: ObjectId,
    pub merge_base_oid: ObjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ReviewScope {
    AllCommits,
    SelectedCommits { commit_oids: Vec<ObjectId> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Submit,
    Cancel,
    Incomplete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    General,
    File,
    Line,
    Range,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindingIntent {
    Feedback,
    MustFix,
    ShouldFix,
    Question,
    Suggestion,
    Nit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindingCategory {
    Correctness,
    Security,
    Reliability,
    Performance,
    Maintainability,
    Tests,
    Documentation,
    Style,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnchorSource {
    CommitDetail,
    AllCommitsDiff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiffSide {
    Old,
    New,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileIdentity {
    pub old_path: Option<GitPath>,
    pub new_path: Option<GitPath>,
    pub old_blob_oid: Option<ObjectId>,
    pub new_blob_oid: Option<ObjectId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AnchorContext {
    pub before: Vec<String>,
    pub target: Vec<String>,
    pub after: Vec<String>,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Anchor {
    pub source: AnchorSource,
    pub origin_commit_oid: Option<ObjectId>,
    pub origin_change_id: Option<String>,
    pub diff_base_oid: ObjectId,
    pub diff_head_oid: ObjectId,
    pub file: FileIdentity,
    pub side: DiffSide,
    pub start_line: u32,
    pub end_line: u32,
    pub hunk_header: String,
    pub context: AnchorContext,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ThreadAuthor {
    Reviewer,
    Agent,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ThreadMessage {
    pub id: Uuid,
    pub author: ThreadAuthor,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Finding {
    pub id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conversation: Vec<ThreadMessage>,
    pub kind: FindingKind,
    pub intent: FindingIntent,
    pub category: FindingCategory,
    pub title: String,
    pub observation: String,
    pub requested_change: String,
    pub rationale: Option<String>,
    pub acceptance_criteria: Vec<String>,
    pub anchor: Option<Anchor>,
    pub suggested_replacement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<FindingEvidence>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindingConfidence {
    Confirmed,
    Likely,
    Uncertain,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FindingEvidence {
    pub confidence: FindingConfidence,
    pub failure_scenario: String,
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewContext {
    pub request: String,
    pub acceptance_criteria: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CoverageFile {
    pub path: String,
    pub revision_oid: ObjectId,
    pub commit_oid: Option<ObjectId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckOutcome {
    Passed,
    Failed,
    NotRun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewCheck {
    pub description: String,
    pub outcome: CheckOutcome,
    pub evidence: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewCoverage {
    pub viewed_files: Vec<CoverageFile>,
    pub reviewed_files: Vec<CoverageFile>,
    pub checks: Vec<ReviewCheck>,
    pub uncertainties: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewStats {
    pub commits_reviewed: u32,
    pub files_viewed: u32,
    pub files_in_scope: u32,
    pub findings: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Warning {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewResult {
    pub schema_version: u32,
    pub review_id: Uuid,
    pub decision: Decision,
    pub repository: RepositorySnapshot,
    pub vcs: VcsSnapshot,
    pub range: RevisionRange,
    pub scope: ReviewScope,
    pub summary: Option<String>,
    pub findings: Vec<Finding>,
    pub stats: ReviewStats,
    pub warnings: Vec<Warning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ReviewContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage: Option<ReviewCoverage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<crate::rounds::RoundReference>,
}

impl ReviewResult {
    pub fn validate(&self) -> Vec<ValidationIssue> {
        let mut issues = Vec::new();

        if self.schema_version != 1 {
            issues.push(ValidationIssue::new("schema_version", "must be 1"));
        }

        for (index, finding) in self.findings.iter().enumerate() {
            let prefix = format!("findings[{index}]");
            if let Some(evidence) = &finding.evidence {
                if evidence.failure_scenario.trim().is_empty() {
                    issues.push(ValidationIssue::new(
                        format!("{prefix}.evidence.failure_scenario"),
                        "describe the concrete failure scenario",
                    ));
                }
                if evidence.confidence == FindingConfidence::Confirmed
                    && !evidence
                        .sources
                        .iter()
                        .any(|source| !source.trim().is_empty())
                {
                    issues.push(ValidationIssue::new(
                        format!("{prefix}.evidence.sources"),
                        "confirmed findings require supporting evidence",
                    ));
                }
            }
            for (field, value) in [
                ("title", &finding.title),
                ("observation", &finding.observation),
                ("requested_change", &finding.requested_change),
            ] {
                if value.trim().is_empty() {
                    issues.push(ValidationIssue::new(
                        format!("{prefix}.{field}"),
                        "must not be blank",
                    ));
                }
            }

            if matches!(finding.kind, FindingKind::Line | FindingKind::Range)
                && finding.anchor.is_none()
            {
                issues.push(ValidationIssue::new(
                    format!("{prefix}.anchor"),
                    "is required for line and range findings",
                ));
            }

            if let Some(anchor) = &finding.anchor {
                if anchor.start_line > anchor.end_line {
                    issues.push(ValidationIssue::new(
                        format!("{prefix}.anchor"),
                        "start_line must not be after end_line",
                    ));
                }
                if matches!(self.vcs, VcsSnapshot::GitButler { .. })
                    && anchor.origin_commit_oid.is_some()
                    && anchor.origin_change_id.is_none()
                {
                    issues.push(ValidationIssue::new(
                        format!("{prefix}.anchor.origin_change_id"),
                        "is required for attributed GitButler findings",
                    ));
                }
            }
        }

        let attributed_commits: BTreeSet<_> = self
            .findings
            .iter()
            .filter_map(|finding| finding.anchor.as_ref())
            .filter_map(|anchor| anchor.origin_commit_oid.as_ref())
            .collect();
        if attributed_commits.len() > 1
            && self
                .summary
                .as_ref()
                .is_none_or(|summary| summary.trim().is_empty())
        {
            issues.push(ValidationIssue::new(
                "summary",
                "is required when findings span more than one commit",
            ));
        }

        if self.stats.findings as usize != self.findings.len() {
            issues.push(ValidationIssue::new(
                "stats.findings",
                "must equal the number of findings",
            ));
        }

        if let Some(coverage) = &self.coverage {
            for (index, check) in coverage.checks.iter().enumerate() {
                if check.description.trim().is_empty() {
                    issues.push(ValidationIssue::new(
                        format!("coverage.checks[{index}].description"),
                        "must not be blank",
                    ));
                }
                if check.outcome != CheckOutcome::NotRun && check.evidence.trim().is_empty() {
                    issues.push(ValidationIssue::new(
                        format!("coverage.checks[{index}].evidence"),
                        "record the result supporting this outcome",
                    ));
                }
            }
        }

        issues
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ValidationIssue {
    pub path: String,
    pub message: String,
}

impl ValidationIssue {
    fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}

use peeker::domain::*;
use uuid::Uuid;

#[test]
fn valid_gitbutler_payload_round_trips() {
    let result = valid_result();

    assert_eq!(result.validate(), Vec::<ValidationIssue>::new());
    let json = serde_json::to_string_pretty(&result).unwrap();
    let golden = include_str!("fixtures/review-result-v1.json").trim();
    assert_eq!(json, golden);

    let decoded: ReviewResult = serde_json::from_str(golden).unwrap();
    assert_eq!(decoded, result);
}

#[test]
fn payload_quality_gates_report_precise_paths() {
    let mut result = valid_result();
    result.findings[0].requested_change = "  ".to_owned();
    let anchor = result.findings[0].anchor.as_mut().unwrap();
    anchor.start_line = 52;
    anchor.end_line = 48;
    anchor.origin_change_id = None;
    result.stats.findings = 0;

    let paths: Vec<_> = result
        .validate()
        .into_iter()
        .map(|issue| issue.path)
        .collect();

    assert_eq!(
        paths,
        [
            "findings[0].requested_change",
            "findings[0].anchor",
            "findings[0].anchor.origin_change_id",
            "stats.findings",
        ]
    );
}

#[test]
fn checked_in_schema_matches_the_rust_contract() {
    let generated = serde_json::to_string_pretty(&peeker::review_result_schema()).unwrap();
    let checked_in = include_str!("../schema/review-result-v1.schema.json").trim();
    assert_eq!(generated, checked_in);
}

fn valid_result() -> ReviewResult {
    let base = oid('a');
    let tip = oid('b');
    ReviewResult {
        schema_version: 1,
        review_id: Uuid::parse_str("0198d4f1-3c2a-7a42-98a1-a7b3909ee8a2").unwrap(),
        decision: Decision::Submit,
        repository: RepositorySnapshot {
            worktree: "/repo/peeker".to_owned(),
            object_format: ObjectFormat::Sha1,
        },
        vcs: VcsSnapshot::GitButler {
            workspace_ref: "gitbutler/workspace".to_owned(),
            stack_id: "m0".to_owned(),
            stack_name: "retry-stack".to_owned(),
            branch_name: "feature/retry-policy".to_owned(),
            applied: true,
        },
        range: RevisionRange {
            base_ref: "main".to_owned(),
            base_oid: base.clone(),
            head_ref: "feature/retry-policy".to_owned(),
            tip_oid: tip.clone(),
            merge_base_oid: base.clone(),
        },
        scope: ReviewScope::SelectedCommits {
            commit_oids: vec![tip.clone()],
        },
        summary: Some("Cancellation needs correction.".to_owned()),
        findings: vec![Finding {
            id: Uuid::parse_str("0198d4f2-0cb1-7fb3-a020-c198da30ca22").unwrap(),
            kind: FindingKind::Line,
            intent: FindingIntent::MustFix,
            category: FindingCategory::Correctness,
            title: "Preserve task cancellation".to_owned(),
            observation: "Cancellation is retried.".to_owned(),
            requested_change: "Return immediately when cancelled.".to_owned(),
            rationale: Some("Retries delay shutdown.".to_owned()),
            acceptance_criteria: vec!["Cancellation returns without another attempt".to_owned()],
            anchor: Some(Anchor {
                source: AnchorSource::AllCommitsDiff,
                origin_commit_oid: Some(tip.clone()),
                origin_change_id: Some("rty".to_owned()),
                diff_base_oid: base,
                diff_head_oid: tip,
                file: FileIdentity {
                    old_path: Some(GitPath::Utf8("src/client.rs".to_owned())),
                    new_path: Some(GitPath::Utf8("src/client.rs".to_owned())),
                    old_blob_oid: Some(oid('c')),
                    new_blob_oid: Some(oid('d')),
                },
                side: DiffSide::New,
                start_line: 48,
                end_line: 52,
                hunk_header: "@@ -39,8 +42,16 @@ impl Client".to_owned(),
                context: AnchorContext {
                    before: vec!["loop {".to_owned()],
                    target: vec!["self.send().await".to_owned()],
                    after: vec!["sleep(delay).await;".to_owned()],
                    fingerprint: format!("sha256:{}", "e".repeat(64)),
                },
            }),
            suggested_replacement: None,
        }],
        stats: ReviewStats {
            commits_reviewed: 1,
            files_viewed: 1,
            files_in_scope: 1,
            findings: 1,
        },
        warnings: vec![],
    }
}

fn oid(character: char) -> ObjectId {
    ObjectId::parse(character.to_string().repeat(40)).unwrap()
}

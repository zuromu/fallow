//! The root `workspace_diagnostics` of an audit is the complete list of the run,
//! or it is absent and the dead-code section has the complete list (issue #7028).

#![allow(
    clippy::expect_used,
    reason = "tests use expect to keep fixture setup concise"
)]

use std::path::Path;

use serde_json::Value;

use crate::common::{commit_all, git, parse_json, run_fallow_raw_in_dir_with_env};

/// Test files that an analysis cannot read, cannot parse in full or skips. A
/// production walk leaves test files out.
const BAD: [(&str, &[u8]); 3] = [
    ("broken.test.ts", &[0xff, 0xfe, 0x00]),
    ("large.test.ts", &[b' '; 1_100_000]),
    ("syntax.test.ts", b"const = ;"),
];

/// A base commit with one bad file that the head removes and one that the head
/// repairs, and a head commit that adds `files`.
fn repository(files: &[(&str, &[u8])]) -> tempfile::TempDir {
    let project = tempfile::tempdir().expect("temp dir");
    let root = project.path();
    let write = |file: &str, content: &[u8]| {
        std::fs::write(root.join(file), content).expect("write fixture");
    };
    write("package.json", br#"{"name":"audit","main":"index.ts"}"#);
    write("index.ts", b"export const entry = 1;\n");
    write("removed.test.ts", b"const = ;");
    write("repaired.test.ts", b"const = ;");
    git(root, &["init", "-q"]);
    commit_all(root, "base");
    std::fs::remove_file(root.join("removed.test.ts")).expect("remove the file");
    write("repaired.test.ts", b"export {};\n");
    for (file, content) in files {
        write(file, content);
    }
    commit_all(root, "head");
    project
}

/// A repository whose head commit adds `file` to a manifest.
fn small_repository(file: &str, content: &str) -> tempfile::TempDir {
    let project = tempfile::tempdir().expect("temp dir");
    let root = project.path();
    std::fs::write(root.join("package.json"), r#"{"name":"audit"}"#).expect("write manifest");
    git(root, &["init", "-q"]);
    commit_all(root, "base");
    std::fs::write(root.join(file), content).expect("write fixture");
    commit_all(root, "head");
    project
}

fn audit(root: &Path, args: &[&str]) -> Value {
    audit_with_env(root, args, &[])
}

fn audit_with_env(root: &Path, args: &[&str], env: &[(&str, &str)]) -> Value {
    let common = [
        "audit",
        "--base",
        "HEAD~1",
        "--format",
        "json",
        "--quiet",
        "--no-cache",
        "--max-file-size",
        "1",
    ];
    parse_json(&run_fallow_raw_in_dir_with_env(
        root,
        &[&common, args].concat(),
        env,
    ))
}

/// The kind and the path of each entry for a source file, in order.
fn source_entries(list: &Value) -> Vec<(&str, &str)> {
    list.as_array()
        .into_iter()
        .flatten()
        .map(|entry| {
            let text = |key: &str| entry[key].as_str().expect("a string field");
            (text("kind"), text("path"))
        })
        .filter(|(kind, _)| kind.starts_with("source-") || *kind == "skipped-large-file")
        .collect()
}

const READ: (&str, &str) = ("source-read-failure", "broken.test.ts");
const SKIPPED: (&str, &str) = ("skipped-large-file", "large.test.ts");
const PARSED: (&str, &str) = ("source-parse-degraded", "syntax.test.ts");

/// The entries at the root. Each entry of the dead-code section is also there,
/// and no entry is there twice.
fn complete_root(report: &Value) -> &Value {
    let root = &report["workspace_diagnostics"];
    let entries = root.as_array().expect("the root has a list");
    for (index, entry) in entries.iter().enumerate() {
        assert!(!entries[..index].contains(entry), "{entry} twice");
    }
    for entry in report["dead_code"]["workspace_diagnostics"]
        .as_array()
        .into_iter()
        .flatten()
    {
        assert!(entries.contains(entry), "{entry} is only in the section");
    }
    root
}

#[test]
fn the_root_is_the_complete_list_when_another_analysis_adds_an_entry() {
    let project = repository(&BAD);
    let root = project.path();
    for (selection, expected) in [
        (
            &["--production-dead-code"][..],
            &[READ, SKIPPED, PARSED][..],
        ),
        (&["--only", "health"], &[READ, SKIPPED, PARSED]),
        (&["--skip", "dead-code"], &[READ, SKIPPED, PARSED]),
        // The duplication analysis records no read or parse diagnostic.
        (
            &["--production-dead-code", "--production-health"],
            &[SKIPPED],
        ),
        (&["--only", "dupes"], &[SKIPPED]),
    ] {
        let reports = ["1", "3"].map(|threads| {
            let args = [selection, &["--threads", threads]].concat();
            let report = audit(root, &args);
            assert_eq!(source_entries(complete_root(&report)), expected, "{args:?}");
            let section = &report["dead_code"]["workspace_diagnostics"];
            assert!(source_entries(section).is_empty(), "{args:?}: {section}");
            report["workspace_diagnostics"].clone()
        });
        assert_eq!(reports[0], reports[1], "{selection:?}");
    }
}

#[test]
fn the_root_is_absent_when_the_dead_code_section_is_complete() {
    let project = repository(&BAD);
    for selection in [
        &[][..],
        &["--production-dupes"],
        &["--production-health"],
        &["--only", "dead-code"],
    ] {
        for threads in ["1", "3"] {
            let args = [selection, &["--threads", threads]].concat();
            let report = audit(project.path(), &args);
            let stated = source_entries(&report["dead_code"]["workspace_diagnostics"]);
            assert_eq!(stated.len(), BAD.len(), "{args:?}");
            assert!(
                report.get("workspace_diagnostics").is_none(),
                "{args:?}: {}",
                report["workspace_diagnostics"]
            );
        }
    }
}

/// The list that the GitHub Action and the GitLab template of `v3.59.1` read:
/// `.workspace_diagnostics // .dead_code.workspace_diagnostics // []`.
fn released_ci_list(report: &Value) -> &[Value] {
    [
        &report["workspace_diagnostics"],
        &report["dead_code"]["workspace_diagnostics"],
    ]
    .into_iter()
    .find_map(Value::as_array)
    .map_or(&[], Vec::as_slice)
}

#[test]
fn a_released_ci_integration_still_sees_an_empty_dead_code_analysis() {
    // Only the health analysis reads a test file.
    let health_adds = small_repository("only.test.ts", "const = ;");
    let notice_adds = small_repository("README.md", "text");
    for (project, args, env, added) in [
        (
            &health_adds,
            &["--production-dead-code"][..],
            &[][..],
            "source-parse-degraded",
        ),
        (
            &notice_adds,
            &[],
            &[("FALLOW_PRODUCTION", "maybe")],
            "env-value-ignored",
        ),
    ] {
        let report = audit_with_env(project.path(), args, env);
        complete_root(&report);
        let kinds: Vec<_> = released_ci_list(&report)
            .iter()
            .filter(|entry| entry["degrades_analysis"] == true)
            .filter_map(|entry| entry["kind"].as_str())
            .collect();
        assert!(kinds.contains(&added), "{args:?}: {kinds:?}");
        assert!(
            kinds.contains(&"no-source-files-analyzed"),
            "{args:?}: {kinds:?}"
        );
    }
}

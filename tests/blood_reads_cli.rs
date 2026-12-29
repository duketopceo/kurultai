#![cfg(feature = "blood-core")]

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const PHRASE: &str = "KNOWN_PHRASE_KURULTAI_42";

fn bin() -> Command {
    let mut cmd = Command::cargo_bin("kurultai").expect("kurultai binary");
    cmd.env_remove("OPENROUTER_API_KEY");
    cmd.env_remove("KURULTAI_API_KEY");
    cmd
}

fn fixture_config(tmp: &tempfile::TempDir) -> PathBuf {
    let vault = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault");
    let db = tmp.path().join("store.db");
    let cfg_path = tmp.path().join("config.toml");
    let body = format!(
        r#"environment = "dev"

[storage]
path = "{db}"

[embed]
model = "openai/text-embedding-3-large"
dimension = 4

[runtime]
poll_interval_secs = 300

[sources.notes]
kind = "markdown"
enabled = true
root_path = "{vault}"
"#,
        db = db.display(),
        vault = vault.display()
    );
    fs::write(&cfg_path, body).unwrap();
    cfg_path
}

fn write_logging_wrapper(dir: &Path, real_bin: &Path, log: &Path) -> PathBuf {
    let wrapper = dir.join("logging-wrapper.sh");
    let body = format!(
        r#"#!/bin/sh
set -eu
part="{log}.part"
cat > "$part"
tr -d '\n' < "$part" >> "{log}"
printf '\n' >> "{log}"
exec "{real}" < "$part"
"#,
        log = log.display(),
        real = real_bin.display()
    );
    fs::write(&wrapper, body).unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    wrapper
}

fn logged_requests(log: &Path) -> Vec<(String, Value)> {
    let raw = fs::read_to_string(log).unwrap_or_default();
    raw.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let req: Value = serde_json::from_str(line).unwrap_or_else(|e| {
                panic!("logged request JSON: {e}: {line}");
            });
            let op = req["op"].as_str();
            assert!(
                matches!(
                    op,
                    Some(
                        "bloodql"
                            | "fts_sanitize"
                            | "rrf"
                            | "soft_label_boost"
                            | "quality_boost"
                            | "rerank_order"
                    )
                ),
                "unexpected sidecar request: {req}"
            );
            if matches!(op, Some("bloodql" | "fts_sanitize" | "soft_label_boost")) {
                req["query"]
                    .as_str()
                    .unwrap_or_else(|| panic!("missing query in logged request: {req}"));
            }
            (op.expect("op checked above").to_string(), req)
        })
        .collect()
}

fn logged_queries(log: &Path) -> Vec<String> {
    logged_requests(log)
        .into_iter()
        .filter(|(op, _)| op == "bloodql")
        .map(|(_, req)| {
            req["query"]
                .as_str()
                .expect("query checked in logged_requests")
                .to_string()
        })
        .collect()
}

fn logged_fts_queries(log: &Path) -> Vec<String> {
    logged_requests(log)
        .into_iter()
        .filter(|(op, _)| op == "fts_sanitize")
        .map(|(_, req)| {
            req["query"]
                .as_str()
                .expect("query checked in logged_requests")
                .to_string()
        })
        .collect()
}

fn logged_rrf_requests(log: &Path) -> Vec<Value> {
    logged_requests(log)
        .into_iter()
        .filter(|(op, _)| op == "rrf")
        .map(|(_, req)| req)
        .collect()
}

fn logged_ranking_ops(log: &Path) -> Vec<String> {
    logged_requests(log)
        .into_iter()
        .filter(|(op, _)| {
            matches!(
                op.as_str(),
                "soft_label_boost" | "quality_boost" | "rerank_order"
            )
        })
        .map(|(op, _)| op)
        .collect()
}

fn assert_log_empty(log: &Path, context: &str) {
    assert!(
        !log.exists() || fs::read_to_string(log).expect("log read").trim().is_empty(),
        "{context} must not call the Blood sidecar"
    );
}

#[test]
fn cli_search_and_who_knows_use_bloodql_plan_with_feature_gate_fallback() {
    let real_bin = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("blood/kurultai-core");
    assert!(
        real_bin.is_file(),
        "Blood sidecar binary missing at {}; build it with: cd blood && blood build --release -o kurultai-core",
        real_bin.display()
    );

    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config(&tmp);
    let log = tmp.path().join("requests.log");
    let wrapper = write_logging_wrapper(tmp.path(), &real_bin, &log);
    let cfg_arg = cfg.to_str().unwrap();

    // Seed the fixture with the feature off so only the CLI read commands
    // below can produce sidecar traffic.
    bin()
        .args(["--config", cfg_arg, "index", "--full"])
        .env("KURULTAI_FEATURE_BLOOD_CORE", "0")
        .env("KURULTAI_BLOOD_CORE_BIN", &wrapper)
        .assert()
        .success()
        .stdout(predicate::str::contains("notes"));
    assert_log_empty(&log, "feature-off index");

    // Feature off: both CLI read commands stay on Rust and never spawn Blood.
    for args in [
        vec!["--config", cfg_arg, "search", PHRASE, "--limit", "5"],
        vec!["--config", cfg_arg, "who-knows", PHRASE, "--limit", "5"],
    ] {
        bin()
            .args(&args)
            .env("KURULTAI_FEATURE_BLOOD_CORE", "0")
            .env("KURULTAI_BLOOD_CORE_BIN", &wrapper)
            .assert()
            .success()
            .stdout(predicate::str::contains("notes"));
    }
    assert_log_empty(&log, "feature-off CLI read");

    // Feature on: both CLI read commands dispatch the typed BloodQL plan and
    // return the same fixture hits.
    bin()
        .args(["--config", cfg_arg, "search", PHRASE, "--limit", "5"])
        .env("KURULTAI_FEATURE_BLOOD_CORE", "1")
        .env("KURULTAI_BLOOD_CORE_BIN", &wrapper)
        .assert()
        .success()
        .stdout(predicate::str::contains("notes"))
        .stdout(predicate::str::contains(PHRASE));

    bin()
        .args(["--config", cfg_arg, "who-knows", PHRASE, "--limit", "5"])
        .env("KURULTAI_FEATURE_BLOOD_CORE", "1")
        .env("KURULTAI_BLOOD_CORE_BIN", &wrapper)
        .assert()
        .success()
        .stdout(predicate::str::contains("notes"));

    let queries = logged_queries(&log);
    for expected in [
        format!("search \"{PHRASE}\" limit 5 trusted"),
        format!("who_knows \"{PHRASE}\" limit 5 trusted"),
    ] {
        assert!(
            queries.iter().any(|q| q == &expected),
            "missing BloodQL plan request {expected:?}; got {queries:?}"
        );
    }
    let fts_queries = logged_fts_queries(&log);
    assert!(
        !fts_queries.is_empty(),
        "feature-on CLI reads must dispatch fts_sanitize"
    );
    assert!(
        fts_queries.iter().all(|q| q == PHRASE),
        "unexpected fts_sanitize requests: {fts_queries:?}"
    );
    assert!(
        !logged_rrf_requests(&log).is_empty(),
        "feature-on CLI reads must dispatch rrf"
    );

    let ranking_ops = logged_ranking_ops(&log);
    for expected in ["soft_label_boost", "quality_boost"] {
        assert!(
            ranking_ops.iter().any(|op| op == expected),
            "feature-on reads must dispatch {expected}: {ranking_ops:?}"
        );
    }
}

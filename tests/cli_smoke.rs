//! Phase 1 CLI smoke (#5 / #23) — binary against fixture vault.

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};

fn bin() -> Command {
    let mut cmd = Command::cargo_bin("kurultai").expect("kurultai binary");
    // Force FTS-only — ambient API keys must not hit OpenRouter or trip dim mismatch.
    cmd.env_remove("OPENROUTER_API_KEY");
    cmd.env_remove("KURULTAI_API_KEY");
    // Solo CLI smoke: CI's Postgres job sets KURULTAI_FEATURE_HUB=1 for Store tests.
    // The binary inherits that and would then demand DATABASE_URL (which that job
    // does not set — it uses KURULTAI_TEST_DATABASE_URL).
    cmd.env_remove("KURULTAI_FEATURE_HUB");
    // Terminal width and banner overrides must not leak from the developer shell.
    cmd.env_remove("COLUMNS");
    cmd.env_remove("KURULTAI_BANNER");
    cmd
}

fn fixture_config(tmp: &tempfile::TempDir) -> PathBuf {
    fixture_config_with_cli(tmp, None)
}

fn fixture_config_with_cli(tmp: &tempfile::TempDir, cli_banner: Option<&str>) -> PathBuf {
    let vault = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault");
    let db = tmp.path().join("store.db");
    let cfg_path = tmp.path().join("config.toml");
    let cli_section = match cli_banner {
        Some(v) => format!("\n[cli]\nbanner = {v}\n"),
        None => String::new(),
    };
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
{cli_section}"#,
        db = db.display(),
        vault = vault.display(),
        cli_section = cli_section
    );
    fs::write(&cfg_path, body).unwrap();
    cfg_path
}

#[test]
fn status_shows_environment_and_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config(&tmp);
    bin()
        .args(["--config", cfg.to_str().unwrap(), "status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Kurultai status"))
        .stdout(predicate::str::contains(format!(
            "Version: {}",
            env!("CARGO_PKG_VERSION")
        )))
        .stdout(predicate::str::contains("notes"))
        .stdout(predicate::str::contains("Reranker: none"))
        .stdout(predicate::str::contains("Features"))
        .stdout(predicate::str::contains("fts"))
        .stdout(predicate::str::contains("brain_ui"));
}

#[test]
fn help_groups_setup_knowledge_serve() {
    bin()
        .args(["--plain", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Setup"))
        .stdout(predicate::str::contains("init --docs"))
        .stdout(predicate::str::contains("Knowledge"))
        .stdout(predicate::str::contains("Serve"))
        .stdout(predicate::str::contains("Packs"))
        .stdout(predicate::str::contains("Maintenance"))
        .stdout(predicate::str::contains("who-knows"))
        .stdout(predicate::str::contains("127.0.0.1:8421/ui/"));
}

#[test]
fn who_knows_underscore_alias_works() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config(&tmp);
    bin()
        .args(["--config", cfg.to_str().unwrap(), "index", "--full"])
        .assert()
        .success();
    bin()
        .args(["--config", cfg.to_str().unwrap(), "who_knows", "migration"])
        .assert()
        .success();
}

#[test]
fn index_and_search_fixture_phrase() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config(&tmp);
    bin()
        .args(["--config", cfg.to_str().unwrap(), "index", "--full"])
        .assert()
        .success()
        .stdout(predicate::str::contains("notes"))
        .stdout(predicate::str::contains(format!(
            "Kurultai {}",
            env!("CARGO_PKG_VERSION")
        )))
        .stdout(predicate::str::contains(format!(
            "embedded UI {}",
            env!("CARGO_PKG_VERSION")
        )));

    bin()
        .args([
            "--config",
            cfg.to_str().unwrap(),
            "search",
            "KNOWN_PHRASE_KURULTAI_42",
            "--limit",
            "5",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("notes"));
}

#[test]
fn invalid_config_errors_clearly() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = tmp.path().join("bad.toml");
    fs::write(&cfg, "[[[broken").unwrap();
    bin()
        .args(["--config", cfg.to_str().unwrap(), "status"])
        .assert()
        .failure()
        .stderr(
            predicate::str::contains("TOML")
                .or(predicate::str::contains("parse"))
                .or(predicate::str::contains("config"))
                .or(predicate::str::contains("Error")),
        );
}

#[test]
fn cli_ask_extractive_fixture() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config(&tmp);
    bin()
        .args(["--config", cfg.to_str().unwrap(), "index", "--full"])
        .assert()
        .success()
        .stdout(predicate::str::contains("notes"));

    bin()
        .args([
            "--config",
            cfg.to_str().unwrap(),
            "ask",
            "what is KNOWN_PHRASE_KURULTAI_42",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("KNOWN_PHRASE_KURULTAI_42"));
}

fn output_of(cmd: &mut Command) -> String {
    let output = cmd.output().unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

fn banner_bin(columns: &str) -> Command {
    let mut cmd = bin();
    cmd.env("COLUMNS", columns)
        .env_remove("NO_COLOR")
        .env_remove("KURULTAI_PLAIN");
    cmd
}

fn init_banner_cmd(cfg: &Path, home: &Path, columns: &str, plain: bool) -> Command {
    let mut cmd = banner_bin(columns);
    cmd.args(["--config", cfg.to_str().unwrap()]);
    if plain {
        cmd.arg("--plain");
    }
    cmd.args(["init", "--agent", "none", "--no-key"])
        .env("HOME", home);
    cmd
}

fn assert_no_art(stdout: &str) {
    for variant in [
        kurultai::art::ArtVariant::Compact,
        kurultai::art::ArtVariant::Wide,
        kurultai::art::ArtVariant::Plain,
        kurultai::art::ArtVariant::PlainWide,
    ] {
        let art = variant.as_str();
        assert!(!stdout.contains(art), "unexpected banner art: {art}");
    }
    assert!(!stdout.contains(kurultai::art::ART_MARKER_BOX));
    assert!(!stdout.contains(kurultai::art::ART_MARKER_RING));
}

#[test]
fn status_banner_true_shows_compact_art() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = banner_bin("80");
    cmd.args(["--config", cfg.to_str().unwrap(), "status"]);
    let out = output_of(&mut cmd);
    assert!(out.contains("Kurultai status"));
    assert!(out.contains(kurultai::art::YURT_COMPACT));
    assert!(!out.contains(kurultai::art::YURT_WIDE));
    assert!(!out.contains(kurultai::art::YURT_PLAIN));
}

#[test]
fn status_default_non_tty_hides_art() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config(&tmp);
    let mut cmd = banner_bin("80");
    cmd.args(["--config", cfg.to_str().unwrap(), "status"]);
    let out = output_of(&mut cmd);
    assert!(out.contains("Kurultai status"));
    assert_no_art(&out);
}

#[test]
fn status_plain_flag_shows_ascii_art() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = banner_bin("80");
    cmd.args(["--config", cfg.to_str().unwrap(), "--plain", "status"]);
    let out = output_of(&mut cmd);
    assert!(out.contains("Kurultai status"));
    assert!(out.contains(kurultai::art::YURT_PLAIN));
    assert!(!out.contains(kurultai::art::YURT_COMPACT));
    assert!(!out.contains(kurultai::art::YURT_WIDE));
    assert!(!out.contains(kurultai::art::YURT_PLAIN_WIDE));
}

#[test]
fn kurultai_banner_off_overrides_banner_true() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = banner_bin("80");
    cmd.env("KURULTAI_BANNER", "off")
        .args(["--config", cfg.to_str().unwrap(), "status"]);
    let out = output_of(&mut cmd);
    assert!(out.contains("Kurultai status"));
    assert_no_art(&out);

    let mut cmd = banner_bin("80");
    cmd.env("KURULTAI_BANNER", "off")
        .args(["--config", cfg.to_str().unwrap(), "--help"]);
    let out = output_of(&mut cmd);
    assert!(out.contains("init --docs"));
    assert_no_art(&out);
}

#[test]
fn plugin_plain_consumer_stays_art_free_under_banner_true() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = banner_bin("80");
    cmd.env("KURULTAI_BANNER", "off").args([
        "--config",
        cfg.to_str().unwrap(),
        "--plain",
        "status",
    ]);
    let out = output_of(&mut cmd);
    assert!(out.contains("Kurultai status"));
    assert_no_art(&out);
}

#[test]
fn status_no_color_keeps_unicode_art() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = banner_bin("80");
    cmd.env("NO_COLOR", "1")
        .args(["--config", cfg.to_str().unwrap(), "status"]);
    let out = output_of(&mut cmd);
    assert!(out.contains("Kurultai status"));
    assert!(out.contains(kurultai::art::YURT_COMPACT));
    assert!(!out.contains(kurultai::art::YURT_PLAIN));
}

#[test]
fn status_kurultai_plain_env_shows_ascii_art() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = banner_bin("80");
    cmd.env("KURULTAI_PLAIN", "1")
        .args(["--config", cfg.to_str().unwrap(), "status"]);
    let out = output_of(&mut cmd);
    assert!(out.contains("Kurultai status"));
    assert!(out.contains(kurultai::art::YURT_PLAIN));
    assert!(!out.contains(kurultai::art::YURT_COMPACT));
    assert!(!out.contains(kurultai::art::YURT_WIDE));
    assert!(!out.contains(kurultai::art::YURT_PLAIN_WIDE));
}

#[test]
fn status_narrow_terminal_hides_compact_art() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = banner_bin("39");
    cmd.args(["--config", cfg.to_str().unwrap(), "status"]);
    let out = output_of(&mut cmd);
    assert!(out.contains("Kurultai status"));
    assert_no_art(&out);
}

#[test]
fn help_default_non_tty_hides_art() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config(&tmp);
    let mut cmd = banner_bin("120");
    cmd.args(["--config", cfg.to_str().unwrap(), "--help"]);
    let out = output_of(&mut cmd);
    assert!(out.contains("init --docs"));
    assert_no_art(&out);
}

#[test]
fn help_banner_true_uses_wide_art_at_80_columns() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = banner_bin("80");
    cmd.args(["--config", cfg.to_str().unwrap(), "--help"]);
    let out = output_of(&mut cmd);
    assert!(out.contains(kurultai::art::YURT_WIDE));
    assert!(!out.contains(kurultai::art::YURT_COMPACT));
}

#[test]
fn help_banner_true_uses_compact_art_between_40_and_79_columns() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = banner_bin("79");
    cmd.args(["--config", cfg.to_str().unwrap(), "--help"]);
    let out = output_of(&mut cmd);
    assert!(out.contains(kurultai::art::YURT_COMPACT));
    assert!(!out.contains(kurultai::art::YURT_WIDE));
}

#[test]
fn help_banner_true_hides_art_below_40_columns() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = banner_bin("39");
    cmd.args(["--config", cfg.to_str().unwrap(), "--help"]);
    let out = output_of(&mut cmd);
    assert_no_art(&out);
}

#[test]
fn help_plain_flag_uses_ascii_wide_art() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = banner_bin("80");
    cmd.args(["--config", cfg.to_str().unwrap(), "--plain", "--help"]);
    let out = output_of(&mut cmd);
    assert!(out.contains(kurultai::art::YURT_PLAIN_WIDE));
    assert!(!out.contains(kurultai::art::YURT_WIDE));
    assert!(!out.contains(kurultai::art::YURT_COMPACT));
    assert!(!out.contains(kurultai::art::YURT_PLAIN));
}

#[test]
fn help_kurultai_plain_env_uses_ascii_wide_art() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = banner_bin("80");
    cmd.env("KURULTAI_PLAIN", "1")
        .args(["--config", cfg.to_str().unwrap(), "--help"]);
    let out = output_of(&mut cmd);
    assert!(out.contains(kurultai::art::YURT_PLAIN_WIDE));
    assert!(!out.contains(kurultai::art::YURT_WIDE));
}

#[test]
fn mcp_help_never_prints_art() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = banner_bin("80");
    cmd.args(["--config", cfg.to_str().unwrap(), "mcp", "--help"]);
    let out = output_of(&mut cmd);
    assert_no_art(&out);
}

#[test]
fn mcp_help_never_prints_art_with_global_value_flags() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    for args in [
        vec![
            "--config",
            cfg.to_str().unwrap(),
            "--env",
            "dev",
            "--log",
            "info",
            "mcp",
            "--help",
        ],
        vec![
            "--env",
            "dev",
            "--config",
            cfg.to_str().unwrap(),
            "mcp",
            "--help",
        ],
    ] {
        let mut cmd = banner_bin("80");
        cmd.args(args);
        let out = output_of(&mut cmd);
        assert_no_art(&out);
    }
}

#[test]
fn init_default_non_tty_hides_art() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let cfg = tmp.path().join("config.toml");
    let mut cmd = init_banner_cmd(&cfg, &home, "80", false);
    let out = output_of(&mut cmd);
    assert!(out.contains("MCP: skipped"));
    assert_no_art(&out);
}

#[test]
fn init_banner_true_shows_compact_art() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = init_banner_cmd(&cfg, &home, "80", false);
    let out = output_of(&mut cmd);
    assert!(out.contains("MCP: skipped"));
    assert!(out.contains(kurultai::art::YURT_COMPACT));
    assert!(!out.contains(kurultai::art::YURT_WIDE));
}

#[test]
fn init_plain_flag_shows_ascii_art() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = init_banner_cmd(&cfg, &home, "80", true);
    let out = output_of(&mut cmd);
    assert!(out.contains(kurultai::art::YURT_PLAIN));
    assert!(!out.contains(kurultai::art::YURT_COMPACT));
    assert!(!out.contains(kurultai::art::YURT_WIDE));
    assert!(!out.contains(kurultai::art::YURT_PLAIN_WIDE));
}

#[test]
fn cli_who_knows_fixture() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config(&tmp);
    bin()
        .args(["--config", cfg.to_str().unwrap(), "index", "--full"])
        .assert()
        .success()
        .stdout(predicate::str::contains("notes"));

    bin()
        .args([
            "--config",
            cfg.to_str().unwrap(),
            "who-knows",
            "KNOWN_PHRASE_KURULTAI_42",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("notes"));
}

#[test]
fn export_import_replace_preserves_search() {
    let src = tempfile::tempdir().unwrap();
    let cfg = fixture_config(&src);
    bin()
        .args(["--config", cfg.to_str().unwrap(), "index", "--full"])
        .assert()
        .success();

    let pack = src.path().join("brain.kurultai");
    bin()
        .args([
            "--config",
            cfg.to_str().unwrap(),
            "export",
            "-o",
            pack.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Exported"));

    let dest = tempfile::tempdir().unwrap();
    let dest_db = dest.path().join("store.db");
    let dest_cfg = dest.path().join("config.toml");
    let vault = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault");
    fs::write(
        &dest_cfg,
        format!(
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
            db = dest_db.display(),
            vault = vault.display()
        ),
    )
    .unwrap();

    bin()
        .args([
            "--config",
            dest_cfg.to_str().unwrap(),
            "import",
            pack.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Imported"));

    bin()
        .args([
            "--config",
            dest_cfg.to_str().unwrap(),
            "search",
            "KNOWN_PHRASE_KURULTAI_42",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("KNOWN_PHRASE_KURULTAI_42"));
}

#[test]
fn export_import_combine_keeps_both_brains() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let cfg_a = fixture_config(&a);

    // Destination gets its own vault with a unique marker so we can prove
    // combine preserves local atoms alongside imported ones.
    let dest_vault = b.path().join("vault");
    fs::create_dir_all(dest_vault.join("ops")).unwrap();
    fs::write(
        dest_vault.join("ops/local.md"),
        "---\ntags: [local]\n---\n\nDEST_ONLY_MARKER_KURULTAI_99 stays on device B with enough detail for the quality gate.\n",
    )
    .unwrap();
    let dest_db = b.path().join("store.db");
    let cfg_b = b.path().join("config.toml");
    fs::write(
        &cfg_b,
        format!(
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
            db = dest_db.display(),
            vault = dest_vault.display()
        ),
    )
    .unwrap();

    bin()
        .args(["--config", cfg_a.to_str().unwrap(), "index", "--full"])
        .assert()
        .success();

    bin()
        .args(["--config", cfg_b.to_str().unwrap(), "index", "--full"])
        .assert()
        .success();

    let pack = a.path().join("a.kurultai");
    bin()
        .args([
            "--config",
            cfg_a.to_str().unwrap(),
            "export",
            "-o",
            pack.to_str().unwrap(),
        ])
        .assert()
        .success();

    bin()
        .args([
            "--config",
            cfg_b.to_str().unwrap(),
            "import",
            "--combine",
            pack.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("combine"));

    bin()
        .args([
            "--config",
            cfg_b.to_str().unwrap(),
            "search",
            "KNOWN_PHRASE_KURULTAI_42",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("KNOWN_PHRASE_KURULTAI_42"));

    bin()
        .args([
            "--config",
            cfg_b.to_str().unwrap(),
            "search",
            "DEST_ONLY_MARKER_KURULTAI_99",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("DEST_ONLY_MARKER_KURULTAI_99"));
}

#[test]
fn export_import_replace_refuses_nonempty_store() {
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let cfg_src = fixture_config(&src);

    let dest_vault = dest.path().join("vault");
    fs::create_dir_all(dest_vault.join("ops")).unwrap();
    fs::write(
        dest_vault.join("ops/keep.md"),
        "---\ntags: [keep]\n---\n\nDEST_REFUSE_MARKER_KURULTAI_77 must survive a refused replace with enough detail for the quality gate.\n",
    )
    .unwrap();
    let dest_db = dest.path().join("store.db");
    let cfg_dest = dest.path().join("config.toml");
    fs::write(
        &cfg_dest,
        format!(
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
            db = dest_db.display(),
            vault = dest_vault.display()
        ),
    )
    .unwrap();

    bin()
        .args(["--config", cfg_src.to_str().unwrap(), "index", "--full"])
        .assert()
        .success();
    bin()
        .args(["--config", cfg_dest.to_str().unwrap(), "index", "--full"])
        .assert()
        .success();

    let pack = src.path().join("brain.kurultai");
    bin()
        .args([
            "--config",
            cfg_src.to_str().unwrap(),
            "export",
            "-o",
            pack.to_str().unwrap(),
        ])
        .assert()
        .success();

    bin()
        .args([
            "--config",
            cfg_dest.to_str().unwrap(),
            "import",
            pack.to_str().unwrap(),
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--force").or(predicate::str::contains("--combine")));

    bin()
        .args([
            "--config",
            cfg_dest.to_str().unwrap(),
            "search",
            "DEST_REFUSE_MARKER_KURULTAI_77",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("DEST_REFUSE_MARKER_KURULTAI_77"));
}

#[test]
fn init_help_lists_docs_index_and_agent_none() {
    bin()
        .args(["init", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--docs"))
        .stdout(predicate::str::contains("--index"))
        .stdout(predicate::str::contains("none"));
}

#[test]
fn init_docs_agent_none_provisions_tagged_starter() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let cfg = tmp.path().join("config.toml");
    let docs = tmp.path().join("vault");

    bin()
        .args([
            "--plain",
            "init",
            "--docs",
            docs.to_str().unwrap(),
            "--agent",
            "none",
        ])
        .env("HOME", &home)
        .env("KURULTAI_CONFIG", &cfg)
        .assert()
        .success()
        .stdout(predicate::str::contains("Docs folder:"))
        .stdout(predicate::str::contains("welcome.md"))
        .stdout(predicate::str::contains("FTS-only"))
        .stdout(predicate::str::contains("http://127.0.0.1:8421/ui/"))
        .stdout(predicate::str::contains("MCP: skipped"))
        .stdout(predicate::str::contains("kurultai index --full"));

    let welcome = fs::read_to_string(docs.join("welcome.md")).unwrap();
    assert!(welcome.contains("tags:"));
    let raw = fs::read_to_string(&cfg).unwrap();
    assert!(raw.contains("[sources.notes]"));
    assert!(raw.contains("kind = \"markdown\""));
    assert!(!home.join(".cursor/mcp.json").exists());
}

#[test]
fn init_without_docs_points_at_docs_flag() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let cfg = tmp.path().join("config.toml");

    bin()
        .args(["--plain", "init", "--agent", "none"])
        .env("HOME", &home)
        .env("KURULTAI_CONFIG", &cfg)
        .assert()
        .success()
        .stdout(predicate::str::contains("kurultai init --docs"))
        .stdout(predicate::str::contains("MCP: skipped"));

    assert!(cfg.exists());
    let raw = fs::read_to_string(&cfg).unwrap();
    assert!(!raw.contains("[sources.notes]"));
}

#[test]
fn init_docs_does_not_overwrite_existing_note() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let cfg = tmp.path().join("config.toml");
    let docs = tmp.path().join("vault");
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("welcome.md"), "KEEP\n").unwrap();
    fs::write(
        docs.join("already.md"),
        "---\ntitle: Existing\ntags:\n  - notes\n---\n\nkeep me\n",
    )
    .unwrap();

    bin()
        .args([
            "--plain",
            "init",
            "--docs",
            docs.to_str().unwrap(),
            "--agent",
            "none",
        ])
        .env("HOME", &home)
        .env("KURULTAI_CONFIG", &cfg)
        .assert()
        .success()
        .stdout(predicate::str::contains("not overwritten"));

    assert_eq!(
        fs::read_to_string(docs.join("welcome.md")).unwrap(),
        "KEEP\n"
    );
    assert!(fs::read_to_string(docs.join("already.md"))
        .unwrap()
        .contains("keep me"));
}

#[test]
fn init_docs_index_makes_starter_searchable() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let cfg = tmp.path().join("config.toml");
    let docs = tmp.path().join("vault");

    bin()
        .args([
            "--plain",
            "init",
            "--docs",
            docs.to_str().unwrap(),
            "--agent",
            "none",
            "--index",
        ])
        .env("HOME", &home)
        .env("KURULTAI_CONFIG", &cfg)
        .assert()
        .success()
        .stdout(predicate::str::contains("notes"))
        .stdout(predicate::str::contains("Indexed sources"))
        .stdout(predicate::str::contains("indexed 1").or(predicate::str::contains("indexed 2")));

    bin()
        .args(["--plain", "search", "welcome", "--limit", "5"])
        .env("HOME", &home)
        .env("KURULTAI_CONFIG", &cfg)
        .assert()
        .success()
        .stdout(
            predicate::str::contains("welcome")
                .or(predicate::str::contains("Welcome"))
                .or(predicate::str::contains("getting-started")),
        );
}

// ── Track A / A2: `mcp` gained --agent-id / --namespace ──────────────────────

#[test]
fn mcp_help_lists_agent_identity_flags() {
    bin()
        .args(["mcp", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--agent-id"))
        .stdout(predicate::str::contains("--namespace"));
}

#[test]
fn mcp_accepts_no_flags_and_exits_cleanly_on_closed_stdin() {
    // The subcommand changed from a unit variant to a struct variant; bare
    // `kurultai mcp` must still parse and run.
    let tmp = tempfile::TempDir::new().unwrap();
    let cfg = fixture_config_with_cli(&tmp, Some("true"));
    let mut cmd = banner_bin("80");
    cmd.args(["--config", cfg.to_str().unwrap(), "mcp"])
        .write_stdin("");
    let output = cmd.output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_no_art(&stdout);
}

#[test]
fn mcp_accepts_agent_identity_flags() {
    let tmp = tempfile::TempDir::new().unwrap();
    let cfg = fixture_config(&tmp);
    bin()
        .args([
            "--config",
            cfg.to_str().unwrap(),
            "mcp",
            "--agent-id",
            "session-3",
            "--namespace",
            "proj-a",
        ])
        .write_stdin("")
        .assert()
        .success();
}

#[test]
fn daemon_demo_flag_fails_closed_without_config() {
    // --demo resolves KURULTAI_DEMO_CONFIG or ./demo/config.toml; with neither
    // present it must error clearly instead of booting against a real store.
    let tmp = tempfile::TempDir::new().unwrap();
    bin()
        .current_dir(tmp.path())
        .env_remove("KURULTAI_DEMO_CONFIG")
        .args(["daemon", "--demo", "--port", "0"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("demo config not found"));
}

#[test]
fn demo_fixture_config_parses() {
    let cfg = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("demo/config.toml");
    kurultai::config::load_config_from(&cfg).expect("demo/config.toml parses");
}

#[test]
fn dry_run_indexes_nothing_and_reconcile_commands_run() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = fixture_config(&tmp);
    let cfg = cfg.to_str().unwrap();
    bin()
        .args(["--config", cfg, "index", "--full", "--dry-run"])
        .assert()
        .success()
        .stdout(predicate::str::contains("notes [report]"))
        .stdout(predicate::str::contains("absent rows apply would hold: 0"));
    bin()
        .args(["--config", cfg, "status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Atoms:   0"))
        .stdout(predicate::str::contains("notes [report] pending 0"));
    bin()
        .args(["--config", cfg, "index", "--dry-run"])
        .assert()
        .failure();
    bin()
        .args([
            "--config",
            cfg,
            "index",
            "--full",
            "--allow-mass-delete",
            "nope",
        ])
        .assert()
        .failure();
    bin()
        .args([
            "--config",
            cfg,
            "index",
            "--full",
            "--allow-mass-delete",
            "notes",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("reconcile report:"));
    for args in [
        &["reconcile", "archive", "list"][..],
        &["reconcile", "reset-root", "notes"],
        &["reconcile", "clear", "notes"],
    ] {
        bin().args(["--config", cfg]).args(args).assert().success();
    }
    bin()
        .args(["--config", cfg, "reconcile", "archive", "restore", "nope"])
        .assert()
        .failure();
    bin()
        .args(["--config", cfg, "reconcile", "drop-restored", "nope"])
        .assert()
        .failure();
    for command in ["reset-root", "clear"] {
        bin()
            .args(["--config", cfg, "reconcile", command, "ntoes"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("no source named ntoes"));
    }
}

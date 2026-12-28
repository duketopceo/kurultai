//! `deploy/server-001/sync-and-reindex-repos.sh` repo allowlist, run
//! against stub `git`, `docker` and `chown` binaries.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const DOCKER_STUB: &str = r#"#!/usr/bin/env bash
set -u
if [[ "$1" == "ps" ]]; then echo kurultai-personal; exit 0; fi
if [[ "$1" == "restart" ]]; then echo "restart $2" >> "$FAKE_DATA/index.log"; exit 0; fi
shift
[[ "$1" == "-u" ]] && shift 2
shift
case "$1" in
  mkdir) mkdir -p "$FAKE_DATA/.config/kurultai" ;;
  bash) script="${3//\/data\/.config/$FAKE_DATA/.config}"; shift 3; bash -c "$script" "$@" ;;
  kurultai) echo "$*" >> "$FAKE_DATA/index.log" ;;
esac
"#;

const GIT_STUB: &str = r#"#!/usr/bin/env bash
if [[ "$1" == "clone" ]]; then
  echo "$3" >> "$FAKE_DATA/clone.log"
  [[ "$3" == *private* ]] && exit 128
  mkdir -p "$4/.git"
fi
"#;

struct Host {
    dir: tempfile::TempDir,
}

impl Host {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp host");
        let bin = dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(dir.path().join("data")).unwrap();
        for (name, body) in [
            ("docker", DOCKER_STUB),
            ("git", GIT_STUB),
            ("chown", "#!/bin/sh\n"),
        ] {
            let path = bin.join(name);
            fs::write(&path, body).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        Self { dir }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    fn run(&self, list: Option<&str>) -> Output {
        let list_path = self.path("kurultai-repos.list");
        match list {
            Some(body) => fs::write(&list_path, body).unwrap(),
            None => {
                let _ = fs::remove_file(&list_path);
            }
        }
        let path = format!(
            "{}:{}",
            self.path("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        Command::new("bash")
            .arg(script())
            .env("PATH", path)
            .env("HOME", self.dir.path())
            .env("FAKE_DATA", self.path("data"))
            .env("KURULTAI_ENV_FILE", self.path("no.env"))
            .env("KURULTAI_REPOS_DIR", self.path("repos"))
            .env("KURULTAI_REPOS_ORG", "acme")
            .env_remove("KURULTAI_REPOS_LIST")
            .env_remove("KURULTAI_PERSONAL_CONTAINER")
            .output()
            .expect("run sync script")
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.path(rel)).unwrap_or_default()
    }

    fn config(&self) -> toml::Value {
        toml::from_str(&self.read("data/.config/kurultai/config.toml")).expect("config is TOML")
    }

    fn repos_key(&self) -> Option<String> {
        self.config()["sources"]["repos"]
            .get("repos")
            .and_then(|v| v.as_str())
            .map(str::to_string)
    }
}

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("deploy/server-001/sync-and-reindex-repos.sh")
}

fn ok(out: &Output) {
    assert!(
        out.status.success(),
        "script failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn sync_script_passes_bash_syntax_check() {
    let status = Command::new("bash")
        .arg("-n")
        .arg(script())
        .status()
        .expect("bash -n");
    assert!(status.success());
}

#[test]
fn no_list_file_leaves_repos_key_unset() {
    let host = Host::new();
    ok(&host.run(None));
    assert_eq!(host.repos_key(), None);
    assert!(host.read("data/clone.log").contains("acme/kurultai.git"));
    assert!(host.read("data/index.log").contains("index --full"));
}

#[test]
fn two_org_list_writes_and_clones_both_orgs() {
    let host = Host::new();
    ok(&host.run(Some("# mine\nalpha\nother/beta # trailing\n\n")));
    assert_eq!(host.repos_key().as_deref(), Some("acme/alpha,other/beta"));
    let clones = host.read("data/clone.log");
    assert!(clones.contains("github.com/acme/alpha.git"), "{clones}");
    assert!(clones.contains("github.com/other/beta.git"), "{clones}");
    assert!(host.path("repos/other/beta/.git").is_dir());

    ok(&host.run(None));
    assert_eq!(host.repos_key(), None, "removing the list removes the key");
}

#[test]
fn owner_directory_missing_from_list_aborts_before_reindex() {
    let host = Host::new();
    fs::create_dir_all(host.path("repos/forgotten/repo")).unwrap();
    let out = host.run(Some("acme/alpha\n"));
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("forgotten"), "{stderr}");
    assert_eq!(host.read("data/index.log"), "");
    assert_eq!(host.read("data/.config/kurultai/config.toml"), "");
}

#[test]
fn malformed_list_entry_is_rejected() {
    for bad in ["a/b/c", "../escape", "o/..", "bad\"quote", "o/a,o/b"] {
        let host = Host::new();
        let out = host.run(Some(&format!("{bad}\n")));
        assert!(!out.status.success(), "accepted {bad}");
        assert_eq!(host.read("data/clone.log"), "", "{bad}");
        assert_eq!(host.read("data/index.log"), "", "{bad}");
    }
}

#[test]
fn listed_repo_without_a_checkout_aborts_before_reindex() {
    let host = Host::new();
    let out = host.run(Some("acme/alpha\nacme/private-beta\n"));
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("ERROR") && stderr.contains("acme/private-beta"),
        "{stderr}"
    );
    assert_eq!(host.read("data/index.log"), "");
    assert_eq!(host.read("data/.config/kurultai/config.toml"), "");
}

/// The running daemon reads the allowlist at startup, so a changed `repos`
/// line needs a restart before the reindex; an unchanged one does not.
#[test]
fn container_restarts_only_when_the_repos_line_changes() {
    const RESTART: &str = "restart kurultai-personal\n";
    const INDEX: &str = "kurultai index --full\n";
    let host = Host::new();
    let mut expected = String::new();
    for (list, restarts) in [
        (Some("acme/alpha\n"), true),
        (Some("acme/alpha\n"), false),
        (Some("acme/alpha\nacme/beta\n"), true),
        (None, true),
        (None, false),
    ] {
        ok(&host.run(list));
        if restarts {
            expected.push_str(RESTART);
        }
        expected.push_str(INDEX);
        assert_eq!(host.read("data/index.log"), expected, "{list:?}");
    }
}

/// The owner's reconcile mode survives the rewrite of the managed section.
#[test]
fn an_existing_reconcile_line_is_kept() {
    let host = Host::new();
    ok(&host.run(Some("acme/alpha\n")));
    let path = host.path("data/.config/kurultai/config.toml");
    let edited = host.read("data/.config/kurultai/config.toml").replace(
        "kind = \"github\"",
        "kind = \"github\"\nreconcile = \"apply\"",
    );
    fs::write(path, edited).unwrap();

    for list in [Some("acme/alpha\n"), Some("acme/alpha\nacme/beta\n"), None] {
        ok(&host.run(list));
        let sources = &host.config()["sources"];
        assert_eq!(
            sources["repos"]["reconcile"].as_str(),
            Some("apply"),
            "{list:?}"
        );
        assert!(sources["pond"].get("reconcile").is_none());
    }
}

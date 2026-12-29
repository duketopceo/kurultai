#![cfg(feature = "blood-core")]

use kurultai::blood_core::{
    BloodCore, BloodCoreError, BloodQlOp, BloodQlResult, MAX_STDERR_BYTES, MAX_STDOUT_BYTES,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tempfile::tempdir;

fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn process_exists(pid: i32) -> bool {
    let rc = unsafe { libc::kill(pid, 0) };
    if rc == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

async fn wait_for_exit(pid: i32) -> bool {
    for _ in 0..80 {
        if !process_exists(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    !process_exists(pid)
}

struct EnvGuard(&'static str);

impl Drop for EnvGuard {
    fn drop(&mut self) {
        std::env::remove_var(self.0);
    }
}

#[tokio::test]
async fn timeout_kills_process_group_and_reaps_descendants() {
    let dir = tempdir().unwrap();
    let shell_pid = dir.path().join("shell.pid");
    let child_pid = dir.path().join("child.pid");
    let script = write_script(
        dir.path(),
        "hang.sh",
        &format!(
            r#"#!/bin/sh
echo $$ > "{}"
sleep 30 &
echo $! > "{}"
cat >/dev/null
wait
"#,
            shell_pid.display(),
            child_pid.display()
        ),
    );
    let core = BloodCore::new(script).with_timeout(Duration::from_millis(1000));
    let started = Instant::now();
    let err = core
        .plan("search foo limit 5 trusted")
        .await
        .expect_err("hung sidecar must time out");
    assert!(
        matches!(
            err,
            BloodCoreError::TimedOut {
                timeout_ms: 1000,
                ..
            }
        ),
        "unexpected error: {err:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "timeout took too long: {:?}",
        started.elapsed()
    );

    let shell_id: i32 = fs::read_to_string(&shell_pid)
        .expect("shell pid file")
        .trim()
        .parse()
        .expect("shell pid");
    let child_id: i32 = fs::read_to_string(&child_pid)
        .expect("child pid file")
        .trim()
        .parse()
        .expect("child pid");
    assert!(
        wait_for_exit(shell_id).await,
        "sidecar shell process {shell_id} still exists after timeout"
    );
    assert!(
        wait_for_exit(child_id).await,
        "sidecar descendant process {child_id} still exists after timeout"
    );
}

#[tokio::test]
async fn rejects_invalid_binary_paths() {
    let dir = tempdir().unwrap();

    let err = BloodCore::new("relative-kurultai-core")
        .plan("search foo limit 5 trusted")
        .await
        .expect_err("relative path must be rejected");
    assert!(
        matches!(&err, BloodCoreError::InvalidBinary { reason, .. } if reason.contains("absolute")),
        "unexpected error: {err:?}"
    );

    let err = BloodCore::new(dir.path().to_path_buf())
        .plan("search foo limit 5 trusted")
        .await
        .expect_err("directory must be rejected");
    assert!(
        matches!(&err, BloodCoreError::InvalidBinary { reason, .. } if reason.contains("regular file")),
        "unexpected error: {err:?}"
    );

    let nonexec = dir.path().join("not-exec.sh");
    fs::write(&nonexec, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&nonexec, fs::Permissions::from_mode(0o644)).unwrap();
    let err = BloodCore::new(&nonexec)
        .plan("search foo limit 5 trusted")
        .await
        .expect_err("non-executable file must be rejected");
    assert!(
        matches!(&err, BloodCoreError::InvalidBinary { reason, .. } if reason.contains("not executable")),
        "unexpected error: {err:?}"
    );

    let err = BloodCore::new(dir.path().join("missing-binary"))
        .plan("search foo limit 5 trusted")
        .await
        .expect_err("missing absolute path must report unavailable");
    assert!(
        matches!(err, BloodCoreError::Unavailable { .. }),
        "unexpected error: {err:?}"
    );
}

#[tokio::test]
async fn scrubs_inherited_environment_from_sidecar() {
    const SECRET_VAR: &str = "KURULTAI_TEST_SECRET_LEAK";
    let _guard = EnvGuard(SECRET_VAR);
    std::env::set_var(SECRET_VAR, "super-secret-value");

    let dir = tempdir().unwrap();
    let script = write_script(
        dir.path(),
        "env.sh",
        r#"#!/bin/sh
cat >/dev/null
if [ -n "${KURULTAI_TEST_SECRET_LEAK:-}" ]; then
  printf '%s' '{"ok":true,"plan":{"op":"search","query":"leaked","project":null,"limit":5,"trusted_only":true,"tags":[]}}'
else
  printf '%s' '{"ok":true,"plan":{"op":"search","query":"clean","project":null,"limit":5,"trusted_only":true,"tags":[]}}'
fi
"#,
    );
    let parsed = BloodCore::new(script)
        .plan("search foo limit 5 trusted")
        .await
        .expect("plan result");
    match parsed {
        BloodQlResult::Plan(plan) => {
            assert_eq!(plan.op, BloodQlOp::Search);
            assert_eq!(plan.query, "clean");
        }
        other => panic!("expected plan, got {other:?}"),
    }
}

#[tokio::test]
async fn bounds_sidecar_stdout_and_stderr() {
    let dir = tempdir().unwrap();

    let stdout_count = (MAX_STDOUT_BYTES / 1024) + 16;
    let stdout_script = write_script(
        dir.path(),
        "large-stdout.sh",
        &format!(
            "#!/bin/sh\ncat >/dev/null\ndd if=/dev/zero bs=1024 count={stdout_count} 2>/dev/null\n"
        ),
    );
    let err = BloodCore::new(stdout_script)
        .plan("search foo limit 5 trusted")
        .await
        .expect_err("oversized stdout must be rejected");
    assert!(
        matches!(
            err,
            BloodCoreError::OutputLimit {
                stream: "stdout",
                limit
            } if limit == MAX_STDOUT_BYTES
        ),
        "unexpected error: {err:?}"
    );

    let stderr_count = (MAX_STDERR_BYTES / 1024) + 8;
    let stderr_script = write_script(
        dir.path(),
        "large-stderr.sh",
        &format!(
            "#!/bin/sh\ncat >/dev/null\ndd if=/dev/zero bs=1024 count={stderr_count} 2>/dev/null | tr '\\000' 'e' >&2\nexit 1\n"
        ),
    );
    let err = BloodCore::new(stderr_script)
        .plan("search foo limit 5 trusted")
        .await
        .expect_err("oversized stderr must be rejected");
    assert!(
        matches!(
            err,
            BloodCoreError::OutputLimit {
                stream: "stderr",
                limit
            } if limit == MAX_STDERR_BYTES
        ),
        "unexpected error: {err:?}"
    );
}

#[tokio::test]
async fn rejects_empty_malformed_and_non_object_output() {
    let dir = tempdir().unwrap();
    let cases = [
        (
            "empty.sh",
            "#!/bin/sh\ncat >/dev/null\nprintf '%s' ''\n",
            "empty stdout",
        ),
        (
            "invalid.sh",
            "#!/bin/sh\ncat >/dev/null\nprintf '%s' '{'\n",
            "invalid JSON",
        ),
        (
            "array.sh",
            "#!/bin/sh\ncat >/dev/null\nprintf '%s' '[]'\n",
            "not a JSON object",
        ),
    ];
    for (name, body, needle) in cases {
        let script = write_script(dir.path(), name, body);
        let err = BloodCore::new(script)
            .plan("search foo limit 5 trusted")
            .await
            .expect_err("malformed output must be rejected");
        match err {
            BloodCoreError::InvalidOutput(message) => assert!(
                message.contains(needle),
                "expected {needle:?} in {message:?}"
            ),
            other => panic!("unexpected error for {name}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn failed_sidecar_truncates_small_stderr_to_400_chars() {
    let dir = tempdir().unwrap();
    let script = write_script(
        dir.path(),
        "fail.sh",
        "#!/bin/sh\ncat >/dev/null\ni=0\nwhile [ $i -lt 1000 ]; do printf 'e' >&2; i=$((i+1)); done\nexit 7\n",
    );
    let err = BloodCore::new(script)
        .plan("search foo limit 5 trusted")
        .await
        .expect_err("nonzero exit must fail");
    match err {
        BloodCoreError::SidecarFailed {
            code: Some(7),
            stderr,
        } => {
            assert_eq!(stderr.chars().count(), 400);
            assert!(stderr.chars().all(|c| c == 'e'));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

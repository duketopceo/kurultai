#![cfg(feature = "blood-core")]

use kurultai::blood_core::{
    BloodCore, BloodCoreError, DEFAULT_TIMEOUT, MAX_TIMEOUT_MS, TIMEOUT_ENV,
};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tempfile::tempdir;

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvRestore {
    name: &'static str,
    previous: Option<OsString>,
}

impl EnvRestore {
    fn set(name: &'static str, value: &str) -> Self {
        let previous = std::env::var_os(name);
        std::env::set_var(name, value);
        Self { name, previous }
    }

    fn remove(name: &'static str) -> Self {
        let previous = std::env::var_os(name);
        std::env::remove_var(name);
        Self { name, previous }
    }
}

impl Drop for EnvRestore {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => std::env::set_var(self.name, value),
            None => std::env::remove_var(self.name),
        }
    }
}

fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[tokio::test]
async fn timeout_env_configuration_is_bounded_and_applied() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let dir = tempdir().unwrap();
    let script = write_script(
        dir.path(),
        "hang.sh",
        "#!/bin/sh\ncat >/dev/null\nsleep 30\n",
    );
    let script_arg = script.to_string_lossy().into_owned();
    let _bin_guard = EnvRestore::set("KURULTAI_BLOOD_CORE_BIN", &script_arg);
    let _timeout_guard = EnvRestore::remove(TIMEOUT_ENV);

    let defaults = BloodCore::from_env().expect("unset timeout uses default");
    assert_eq!(defaults.timeout(), DEFAULT_TIMEOUT);

    std::env::set_var(TIMEOUT_ENV, "");
    let empty = BloodCore::from_env().expect("empty timeout uses default");
    assert_eq!(empty.timeout(), DEFAULT_TIMEOUT);

    for (raw, expected_ms) in [("1", 1), ("250", 250), ("60000", MAX_TIMEOUT_MS)] {
        std::env::set_var(TIMEOUT_ENV, raw);
        let core = BloodCore::from_env().expect("valid timeout config");
        assert_eq!(
            core.timeout(),
            Duration::from_millis(expected_ms),
            "timeout env {raw:?} was not applied"
        );
    }

    for bad in [
        "0",
        "60001",
        "abc",
        "-1",
        " 250",
        "250 ",
        "+250",
        "1.5",
        "999999999999999999999999999999",
    ] {
        std::env::set_var(TIMEOUT_ENV, bad);
        let err = BloodCore::from_env().expect_err("invalid timeout must be rejected");
        assert!(
            matches!(err, BloodCoreError::InvalidTimeout { .. }),
            "expected InvalidTimeout for {bad:?}, got {err:?}"
        );
    }

    std::env::set_var(TIMEOUT_ENV, "250");
    let core = BloodCore::from_env().expect("valid timeout config");
    let started = Instant::now();
    let err = core
        .plan("search foo limit 5 trusted")
        .await
        .expect_err("hung sidecar must time out with configured timeout");
    assert!(
        matches!(
            err,
            BloodCoreError::TimedOut {
                timeout_ms: 250,
                ..
            }
        ),
        "unexpected error: {err:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "configured timeout took too long: {:?}",
        started.elapsed()
    );
}

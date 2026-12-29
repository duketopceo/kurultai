//! What a full scan of a folder source saw, so that a file that is gone can be
//! told apart from one that was not read (#607).

use crate::error::Result;
use crate::ingest::dump;
use crate::types::{KnowledgeAtom, SourceConfig};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What [`crate::connectors::Connector::scan`] returns.
#[derive(Debug, Default)]
pub struct Scan {
    pub atoms: Vec<KnowledgeAtom>,
    /// `None` for sources that do not list files.
    pub manifest: Option<Manifest>,
    /// Baseline cursor for the next incremental poll, when supported.
    pub cursor: Option<String>,
}

/// What [`crate::connectors::Connector::poll_with_cursor`] returns.
#[derive(Debug, Default)]
pub struct PollResult {
    pub atoms: Vec<KnowledgeAtom>,
    pub cursor: Option<String>,
}

const CURSOR_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FileFingerprint {
    path: String,
    size: u64,
    mtime_secs: i64,
    mtime_nanos: u32,
    ctime_secs: i64,
    ctime_nanos: u32,
}

#[derive(Debug, Serialize, Deserialize)]
struct Cursor {
    version: u32,
    scope: String,
    files: BTreeMap<String, FileFingerprint>,
}

/// Deterministic digest of the source connector config.
pub(crate) fn config_digest(config: &SourceConfig) -> String {
    let mut extra: Vec<(&String, &String)> = config.extra.iter().collect();
    extra.sort_by(|a, b| a.0.cmp(b.0));
    let canonical = serde_json::json!({
        "name": config.name,
        "kind": config.kind,
        "enabled": config.enabled,
        "poll_interval_secs": config.poll_interval_secs,
        "extra": extra,
    });
    crate::hashutil::sha256_hex(&canonical.to_string())
}

fn scope_for(digest: &str, root: &Path) -> Option<String> {
    let identity = RootIdentity::observe(root).ok()?;
    let scope = serde_json::json!({"config": digest, "root": identity});
    Some(crate::hashutil::sha256_hex(&scope.to_string()))
}

fn fingerprint(meta: &std::fs::Metadata, rel: &str) -> Option<FileFingerprint> {
    #[cfg(unix)]
    {
        let (mtime_secs, mtime_nanos, ctime_secs, ctime_nanos) = {
            use std::os::unix::fs::MetadataExt;
            (
                meta.mtime(),
                meta.mtime_nsec() as u32,
                meta.ctime(),
                meta.ctime_nsec() as u32,
            )
        };
        Some(FileFingerprint {
            path: rel.to_string(),
            size: meta.len(),
            mtime_secs,
            mtime_nanos,
            ctime_secs,
            ctime_nanos,
        })
    }
    #[cfg(not(unix))]
    {
        let _ = (meta, rel);
        None
    }
}

pub(crate) struct DumpFile {
    pub path: PathBuf,
    pub rel_path: String,
    pub updated: DateTime<Utc>,
}

pub(crate) struct DumpScan {
    pub changed: Vec<DumpFile>,
    pub unresolved: Vec<PathBuf>,
    pub next_cursor: Option<String>,
}

pub(crate) fn scan_dump_files(
    source: &str,
    root: &Path,
    exclude: &[&str],
    digest: &str,
    cursor: Option<&str>,
) -> Result<DumpScan> {
    let scope = scope_for(digest, root);
    let mut files: Vec<(DumpFile, Option<FileFingerprint>)> = Vec::new();
    let mut present: BTreeMap<String, FileFingerprint> = BTreeMap::new();
    let mut metadata_ok = true;
    let unresolved = dump::walk_dump_files(root, exclude, &mut |path| {
        let meta = std::fs::metadata(path).map_err(|e| {
            crate::error::KurultaiError::connector(source, format!("stat {}: {e}", path.display()))
        })?;
        let mtime = meta.modified().ok();
        let updated = mtime
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| DateTime::from_timestamp(d.as_secs() as i64, 0).unwrap_or_else(Utc::now))
            .unwrap_or_else(Utc::now);
        let rel_path = dump::relative_path(root, path);
        let fp = fingerprint(&meta, &rel_path);
        if let Some(fp) = &fp {
            present.insert(rel_path.clone(), fp.clone());
        } else {
            metadata_ok = false;
        }
        files.push((
            DumpFile {
                path: path.to_path_buf(),
                rel_path,
                updated,
            },
            fp,
        ));
        Ok(())
    })?;

    let scan_all = scope.is_none() || !metadata_ok || cursor.is_none();
    let previous: Option<BTreeMap<String, FileFingerprint>> = if scan_all {
        None
    } else {
        scope.as_ref().and_then(|scope| {
            cursor
                .and_then(|raw| serde_json::from_str::<Cursor>(raw).ok())
                .filter(|c| c.version == CURSOR_VERSION && &c.scope == scope)
                .map(|c| c.files)
        })
    };
    let previous = previous.as_ref();
    let changed = files
        .into_iter()
        .filter_map(|(file, fp)| {
            let is_changed = match (previous, &fp) {
                (Some(prev), Some(fp)) => prev.get(&file.rel_path) != Some(fp),
                _ => true,
            };
            is_changed.then_some(file)
        })
        .collect();

    let next_cursor = match (&scope, metadata_ok) {
        (Some(scope), true) => serde_json::to_string(&Cursor {
            version: CURSOR_VERSION,
            scope: scope.clone(),
            files: present,
        })
        .ok(),
        _ => None,
    };
    Ok(DumpScan {
        changed,
        unresolved,
        next_cursor,
    })
}

/// Paths are relative to the source root and match the `rel_path` metadata of
/// atoms. A file excluded by the source's filters is in neither set.
#[derive(Debug, Clone, Default)]
pub struct Manifest {
    /// Read in full. A file with no content is present and has no atoms.
    pub present_paths: BTreeSet<String>,
    /// There, but not turned into atoms (too large, unreadable as text,
    /// minified, a link that is not followed). Stored atoms of these stay. An
    /// entry may be a directory, so ask [`Manifest::is_skipped`].
    pub skipped_paths: BTreeSet<String>,
    /// `None` when the root could not be identified.
    pub root: Option<RootIdentity>,
    /// Why the two sets may be missing files. Empty for a complete scan.
    pub incomplete: Vec<String>,
    /// Root inode when the walk began, to notice a directory swapped in.
    inode: Option<u64>,
}

fn inode(root: &Path) -> Option<u64> {
    let meta = std::fs::metadata(root).ok()?;
    #[cfg(unix)]
    return Some(std::os::unix::fs::MetadataExt::ino(&meta));
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

/// Which directory on which device a scan walked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RootIdentity {
    pub path: String,
    /// Device id; always 0 off Unix.
    pub device: u64,
}

impl RootIdentity {
    pub fn observe(root: &Path) -> std::io::Result<Self> {
        let path = root.canonicalize()?;
        let meta = std::fs::metadata(&path)?;
        #[cfg(unix)]
        let device = std::os::unix::fs::MetadataExt::dev(&meta);
        #[cfg(not(unix))]
        let device = {
            let _ = meta;
            0
        };
        Ok(Self {
            path: path.to_string_lossy().into_owned(),
            device,
        })
    }
}

/// Why a manifest must not be used to remove anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeletionBlock {
    Incomplete,
    RootUnavailable,
    /// No file seen at all, as from an empty mount point.
    EmptyRoot,
    /// First complete scan of this source: nothing to compare the root with.
    NoBaseline,
    RootChanged {
        baseline: RootIdentity,
        seen: RootIdentity,
    },
    /// The stored baseline could not be read or written.
    BaselineUnavailable,
}

impl Manifest {
    /// Start a manifest for a walk of `root`.
    pub fn begin(root: &Path) -> Self {
        Self {
            root: RootIdentity::observe(root).ok(),
            inode: inode(root),
            ..Default::default()
        }
    }

    /// Close the walk: a root that changed underneath it may have hidden files.
    pub fn finish(&mut self, root: &Path) {
        if RootIdentity::observe(root).ok() != self.root || inode(root) != self.inode {
            self.incomplete
                .push(format!("root changed during scan: {}", root.display()));
        }
    }

    /// Whether `path` is a skipped entry or lies under one.
    pub fn is_skipped(&self, path: &str) -> bool {
        self.skipped_paths.contains(path)
            || path
                .match_indices('/')
                .any(|(i, _)| self.skipped_paths.contains(&path[..i]))
    }

    /// `None` when absences in this manifest can be trusted, given the root
    /// identity recorded by an earlier scan.
    pub fn deletion_block(&self, baseline: Option<&RootIdentity>) -> Option<DeletionBlock> {
        if !self.incomplete.is_empty() {
            return Some(DeletionBlock::Incomplete);
        }
        let Some(seen) = &self.root else {
            return Some(DeletionBlock::RootUnavailable);
        };
        if self.present_paths.is_empty() && self.skipped_paths.is_empty() {
            return Some(DeletionBlock::EmptyRoot);
        }
        match baseline {
            None => Some(DeletionBlock::NoBaseline),
            Some(baseline) if baseline != seen => Some(DeletionBlock::RootChanged {
                baseline: baseline.clone(),
                seen: seen.clone(),
            }),
            Some(_) => None,
        }
    }
}

/// Full scan of a folder of dump files (`markdown` and `json` sources).
pub(crate) fn scan_dump_root(source: &str, root: &Path, digest: &str) -> Result<Scan> {
    let mut atoms = Vec::new();
    let mut manifest = Manifest::begin(root);
    let scan = scan_dump_files(source, root, &[], digest, None)?;
    for file in scan.changed {
        atoms.extend(dump::atomize_path(source, root, &file.path, file.updated)?);
        manifest.present_paths.insert(file.rel_path);
    }
    manifest.incomplete.extend(
        scan.unresolved
            .iter()
            .map(|p| format!("unresolved entry: {}", p.display())),
    );
    manifest.finish(root);

    Ok(Scan {
        atoms,
        manifest: Some(manifest),
        cursor: scan.next_cursor,
    })
}

/// Incremental scan of a folder of dump files using a persisted cursor.
pub(crate) fn poll_dump_root(
    source: &str,
    root: &Path,
    digest: &str,
    cursor: Option<&str>,
) -> Result<PollResult> {
    let scan = scan_dump_files(source, root, &[], digest, cursor)?;
    let mut atoms = Vec::new();
    for file in scan.changed {
        atoms.extend(dump::atomize_path(source, root, &file.path, file.updated)?);
    }
    Ok(PollResult {
        atoms,
        cursor: scan.next_cursor,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, name: &str, body: &str) {
        std::fs::create_dir_all(root).unwrap();
        std::fs::write(root.join(name), body).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_swapped_during_the_walk_is_incomplete() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        std::fs::create_dir(&root).unwrap();
        let mut manifest = Manifest::begin(&root);
        std::fs::rename(&root, dir.path().join("old")).unwrap();
        std::fs::create_dir(&root).unwrap();
        manifest.finish(&root);
        assert_eq!(manifest.incomplete.len(), 1);
    }

    #[test]
    fn cursor_poll_skips_unchanged_and_detects_same_size_change() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        write(&root, "a.md", "alpha operational notes");
        write(&root, "b.md", "bravo operational notes");

        let full = scan_dump_root("notes", &root, "d1").unwrap();
        assert_eq!(full.atoms.len(), 2);
        let cursor = full.cursor.unwrap();

        let noop = poll_dump_root("notes", &root, "d1", Some(&cursor)).unwrap();
        assert!(noop.atoms.is_empty());
        assert_eq!(noop.cursor.as_deref(), Some(cursor.as_str()));

        let old = std::fs::read_to_string(root.join("b.md")).unwrap();
        let new = old.replace("bravo", "brave");
        assert_eq!(old.len(), new.len());
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(root.join("b.md"), new).unwrap();

        let polled = poll_dump_root("notes", &root, "d1", Some(&cursor)).unwrap();
        assert_eq!(polled.atoms.len(), 1);
        assert_eq!(
            polled.atoms[0].metadata.get("rel_path").map(String::as_str),
            Some("b.md")
        );
        assert_ne!(polled.cursor.as_deref(), Some(cursor.as_str()));
    }

    #[cfg(unix)]
    #[test]
    fn cursor_noop_does_not_read_unchanged_file_contents() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        write(&root, "a.md", "alpha operational notes");
        let path = root.join("a.md");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        let mut files = BTreeMap::new();
        files.insert("a.md".to_string(), fingerprint(&meta, "a.md").unwrap());
        let cursor = serde_json::to_string(&Cursor {
            version: CURSOR_VERSION,
            scope: scope_for("d1", &root).unwrap(),
            files,
        })
        .unwrap();

        let result = poll_dump_root("notes", &root, "d1", Some(&cursor));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(result.unwrap().atoms.is_empty());
    }

    #[test]
    fn cursor_deleted_file_ignored_incrementally_and_removed_by_full_scan() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        write(&root, "a.md", "alpha operational notes");
        write(&root, "b.md", "bravo operational notes");
        let cursor = scan_dump_root("notes", &root, "d1")
            .unwrap()
            .cursor
            .unwrap();

        std::fs::remove_file(root.join("b.md")).unwrap();
        let polled = poll_dump_root("notes", &root, "d1", Some(&cursor)).unwrap();
        assert!(polled.atoms.is_empty());

        let full = scan_dump_root("notes", &root, "d1").unwrap();
        assert_eq!(full.atoms.len(), 1);
        assert_eq!(
            full.atoms[0].metadata.get("rel_path").map(String::as_str),
            Some("a.md")
        );
        let manifest = full.manifest.unwrap();
        assert!(manifest.present_paths.contains("a.md"));
        assert!(!manifest.present_paths.contains("b.md"));
    }

    #[test]
    fn corrupt_or_changed_scope_cursor_falls_back_to_full_scan() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        write(&root, "a.md", "alpha operational notes");
        write(&root, "b.md", "bravo operational notes");
        let cursor = scan_dump_root("notes", &root, "d1")
            .unwrap()
            .cursor
            .unwrap();

        let corrupt = poll_dump_root("notes", &root, "d1", Some("{not json")).unwrap();
        assert_eq!(corrupt.atoms.len(), 2);
        assert!(corrupt.cursor.is_some());

        let reconfigured = poll_dump_root("notes", &root, "d2", Some(&cursor)).unwrap();
        assert_eq!(reconfigured.atoms.len(), 2);

        let other_root = dir.path().join("other");
        write(&other_root, "c.md", "charlie operational notes");
        let moved = poll_dump_root("notes", &other_root, "d1", Some(&cursor)).unwrap();
        assert_eq!(moved.atoms.len(), 1);
        assert_eq!(
            moved.atoms[0].metadata.get("rel_path").map(String::as_str),
            Some("c.md")
        );
    }
}

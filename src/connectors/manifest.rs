//! What a full scan of a folder source saw, so that a file that is gone can be
//! told apart from one that was not read (#607).

use crate::error::Result;
use crate::ingest::dump;
use crate::types::KnowledgeAtom;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::SystemTime;

/// What [`crate::connectors::Connector::scan`] returns.
#[derive(Debug, Default)]
pub struct Scan {
    pub atoms: Vec<KnowledgeAtom>,
    /// `None` for sources that do not list files.
    pub manifest: Option<Manifest>,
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

/// Scan of a folder of dump files (`markdown` and `json` sources). `since`
/// leaves unchanged files out of the atoms; only a scan without it has a
/// complete manifest.
pub(crate) fn scan_dump_root(source: &str, root: &Path, since: Option<SystemTime>) -> Result<Scan> {
    let mut atoms = Vec::new();
    let mut manifest = Manifest::begin(root);
    let unresolved = dump::walk_dump_files(root, &[], &mut |path| {
        let meta = std::fs::metadata(path).map_err(|e| {
            crate::error::KurultaiError::connector(source, format!("stat {}: {e}", path.display()))
        })?;
        let mtime = meta.modified().ok();
        if let (Some(since), Some(mtime)) = (since, mtime) {
            if mtime <= since {
                return Ok(());
            }
        }

        let updated = mtime
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| DateTime::from_timestamp(d.as_secs() as i64, 0).unwrap_or_else(Utc::now))
            .unwrap_or_else(Utc::now);

        atoms.extend(dump::atomize_path(source, root, path, updated)?);
        manifest
            .present_paths
            .insert(dump::relative_path(root, path));
        Ok(())
    })?;
    manifest.incomplete.extend(
        unresolved
            .iter()
            .map(|p| format!("unresolved entry: {}", p.display())),
    );
    manifest.finish(root);

    Ok(Scan {
        atoms,
        manifest: Some(manifest),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
}

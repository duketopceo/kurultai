//! Local filesystem code connector (`kind = "github"`).
//!
//! Indexes a checkout on disk (one directory per repo). No GitHub API —
//! name matches the Phase 4 roadmap “GitHub/Code” source.

use crate::connectors::{Connector, Listing, Manifest, Scan};
use crate::error::{KurultaiError, Result};
use crate::hashutil::{atom_id_from_hash, sha256_hex};
use crate::ingest::dump;
use crate::ontology::document::record_document;
use crate::security::validate_readable_path;
use crate::types::{KnowledgeAtom, SourceConfig};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

const MAX_CHUNK_WORDS: usize = 400;
const DEFAULT_MAX_FILE_BYTES: u64 = 256 * 1024;

const DEFAULT_EXTENSIONS: &[&str] = &[
    "rs", "py", "ts", "tsx", "js", "jsx", "go", "java", "c", "cpp", "h", "hpp", "rb", "sh", "md",
    "toml", "yaml", "yml", "json",
];

const SKIP_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "dist",
    "build",
    "out",
    "_next",
    ".next",
    "vendor",
    "__pycache__",
    ".venv",
    "venv",
    ".cargo",
    "coverage",
    ".turbo",
    ".vercel",
    "storybook-static",
];

const HASH_HEURISTIC_EXTENSIONS: &[&str] = &["js", "jsx", "ts", "tsx", "css"];

/// Returns true for files that are clearly compiled/minified output rather than source.
fn is_generated_file(path: &Path) -> bool {
    let path_str = path.to_string_lossy();

    // Hash-stem heuristic: only for web asset extensions to avoid false positives
    // on config files like `my-feature-v2.toml`.
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    let is_web_asset = ext
        .as_deref()
        .is_some_and(|e| HASH_HEURISTIC_EXTENSIONS.contains(&e));

    if is_web_asset {
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            let parts: Vec<&str> = stem.rsplitn(2, '-').collect();
            if parts.len() == 2 {
                let hash = parts[0];
                // Pure alphanum only — dashes/underscores in real names would pass through
                if hash.len() >= 7 && hash.chars().all(|c| c.is_ascii_alphanumeric()) {
                    return true;
                }
            }
            // Pure hash stem (no dash): hex chars only, e.g. `7340adf74ff47ec0.js`
            if stem.len() >= 8 && stem.chars().all(|c| c.is_ascii_hexdigit()) {
                return true;
            }
        }
    }

    // Path-based signals
    path_str.contains("/chunks/")
        || path_str.contains("/static/js/")
        || path_str.contains("/static/css/")
        || path_str.contains("/static/media/")
        || path_str.contains("/__generated__/")
        || path_str.contains("/generated/")
}

/// Returns true when content looks minified: very few newlines relative to byte count.
/// Checks only the first 4 KB to stay O(1).
fn is_minified_content(content: &str) -> bool {
    let byte_end = content.len().min(4096);
    let mut end = byte_end;
    while end > 0 && !content.is_char_boundary(end) {
        end -= 1;
    }
    let sample = &content[..end];
    let newline_count = sample.bytes().filter(|&b| b == b'\n').count();
    newline_count < 3 && content.len() > 500
}

/// Indexes source files from a local repository tree.
///
/// Config: `kind = "github"`, `root_path = "/path/to/checkout"`.
/// Optional: `extensions` (comma list), `max_file_bytes`, and `repos` (comma list
/// of `owner/repo`, matched case-insensitively against `<root>/<owner>/<repo>`;
/// other owner and repo directories are not walked).
pub struct GitHubConnector {
    source_name: String,
    root_path: Option<PathBuf>,
    extensions: HashSet<String>,
    max_file_bytes: u64,
    /// Lowercased `owner/repo` entries; `None` walks every directory.
    repos: Option<HashSet<String>>,
    last_poll: Mutex<Option<SystemTime>>,
    /// Sync list used by the last poll, to notice live edits.
    applied_repos: std::sync::Mutex<Option<Option<HashSet<String>>>>,
}

impl GitHubConnector {
    /// Create a connector with default extensions and file-size limit.
    /// Call [`Connector::init`] with `root_path` before syncing.
    pub fn new() -> Self {
        Self {
            source_name: "github".into(),
            root_path: None,
            extensions: DEFAULT_EXTENSIONS
                .iter()
                .map(|e| (*e).to_string())
                .collect(),
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            repos: None,
            applied_repos: Default::default(),
            last_poll: Mutex::new(None),
        }
    }

    fn resolve_root(config: &SourceConfig) -> Result<String> {
        config.extra.get("root_path").cloned().ok_or_else(|| {
            KurultaiError::connector(&config.name, "root_path required for github source")
        })
    }

    fn parse_extensions(raw: Option<&String>) -> HashSet<String> {
        match raw {
            Some(s) if !s.trim().is_empty() => s
                .split(',')
                .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
                .filter(|e| !e.is_empty())
                .collect(),
            _ => DEFAULT_EXTENSIONS
                .iter()
                .map(|e| (*e).to_string())
                .collect(),
        }
    }

    fn parse_repos(source: &str, raw: Option<&String>) -> Result<Option<HashSet<String>>> {
        let mut repos = HashSet::new();
        let entries = raw.map(String::as_str).unwrap_or_default().split(',');
        for entry in entries.map(str::trim).filter(|e| !e.is_empty()) {
            let is_owner_repo = entry
                .split_once('/')
                .is_some_and(|(o, r)| !o.is_empty() && !r.is_empty() && !r.contains('/'));
            if !is_owner_repo {
                return Err(KurultaiError::connector(
                    source,
                    format!("repos entry '{entry}' must be owner/repo"),
                ));
            }
            repos.insert(entry.to_ascii_lowercase());
        }
        Ok((!repos.is_empty()).then_some(repos))
    }

    pub(crate) fn validate_config(config: &SourceConfig) -> Result<()> {
        let root = Self::resolve_root(config)?;
        validate_readable_path(&root, "github root")?;
        Self::parse_repos(&config.name, config.extra.get("repos"))?;
        Ok(())
    }

    /// The stored override for this source wins over the file's `repos`.
    fn effective_repos(&self) -> Result<Option<HashSet<String>>> {
        let key = format!("{}{}", crate::settings::REPOS_PREFIX, self.source_name);
        match crate::settings::Overrides::global().get(&key) {
            Some(raw) => Self::parse_repos(&self.source_name, Some(&raw)),
            None => Ok(self.repos.clone()),
        }
    }

    fn applied(&self) -> Result<std::sync::MutexGuard<'_, Option<Option<HashSet<String>>>>> {
        self.applied_repos
            .lock()
            .map_err(|e| KurultaiError::connector("github", format!("lock: {e}")))
    }

    async fn sync_atoms(&self, since: Option<SystemTime>, full: bool) -> Result<Scan> {
        let scan_start = SystemTime::now();
        // Coarse FS mtimes (1s) can round edits to at/before scan_start; overlap re-scan.
        let since = since.map(|t| t.checked_sub(Duration::from_secs(2)).unwrap_or(t));
        let source_name = self.source_name.clone();
        let root = self
            .root_path
            .clone()
            .ok_or_else(|| KurultaiError::connector("github", "not initialized"))?;
        let extensions = self.extensions.clone();
        let max_file_bytes = self.max_file_bytes;
        let repos = self.effective_repos()?;

        let scan = tokio::task::spawn_blocking(move || {
            collect_atoms(
                source_name,
                root,
                extensions,
                max_file_bytes,
                repos,
                since,
                full,
            )
        })
        .await
        .map_err(|e| KurultaiError::connector("github", format!("spawn_blocking: {e}")))??;

        *self
            .last_poll
            .lock()
            .map_err(|e| KurultaiError::connector("github", format!("lock: {e}")))? =
            Some(scan_start);
        Ok(scan)
    }
}

impl Default for GitHubConnector {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Connector for GitHubConnector {
    fn name(&self) -> &str {
        "github"
    }

    fn listing(&self) -> Listing {
        Listing::Complete
    }

    async fn init(&mut self, config: &SourceConfig) -> Result<()> {
        self.source_name = config.name.clone();
        let root = Self::resolve_root(config)?;
        let resolved = validate_readable_path(&root, "github root")?;
        self.extensions = Self::parse_extensions(config.extra.get("extensions"));
        self.repos = Self::parse_repos(&config.name, config.extra.get("repos"))?;
        self.max_file_bytes = config
            .extra
            .get("max_file_bytes")
            .and_then(|s| s.parse().ok())
            .unwrap_or(DEFAULT_MAX_FILE_BYTES);
        tracing::debug!(root = %resolved.display(), "github connector initialized");
        self.root_path = Some(resolved);
        Ok(())
    }

    async fn poll(&self) -> Result<Vec<KnowledgeAtom>> {
        let since = *self
            .last_poll
            .lock()
            .map_err(|e| KurultaiError::connector("github", format!("lock: {e}")))?;
        // A changed sync list needs one pass over unchanged files too.
        let repos = self.effective_repos()?;
        let changed = self.applied()?.as_ref().is_some_and(|prev| *prev != repos);
        let since = if changed { None } else { since };
        let atoms = self.sync_atoms(since, false).await?.atoms;
        // Only a successful pass counts, so a failed one is retried in full.
        *self.applied()? = Some(repos);
        Ok(atoms)
    }

    async fn full_sync(&self) -> Result<Vec<KnowledgeAtom>> {
        Ok(self.scan().await?.atoms)
    }

    async fn scan(&self) -> Result<Scan> {
        self.sync_atoms(None, true).await
    }
}

fn collect_atoms(
    source_name: String,
    root: PathBuf,
    extensions: HashSet<String>,
    max_file_bytes: u64,
    repos: Option<HashSet<String>>,
    since: Option<SystemTime>,
    full: bool,
) -> Result<Scan> {
    let mut manifest = Manifest::begin(&root);
    let mut by_source_id: HashMap<String, KnowledgeAtom> = HashMap::new();
    let mut matched_repo = false;
    let mut keep_dir = |dir: &Path| {
        let Some(repos) = &repos else {
            return true;
        };
        let rel = dir.strip_prefix(&root).unwrap_or(dir);
        let parts: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
            .collect();
        match parts.as_slice() {
            [owner] => repos
                .iter()
                .any(|entry| entry.split_once('/').is_some_and(|(o, _)| o == owner)),
            [owner, repo] => {
                let listed = repos.contains(&format!("{owner}/{repo}"));
                matched_repo |= listed;
                listed
            }
            _ => true,
        }
    };
    let mut unfollowed = Vec::new();
    let mut keep_unfollowed = |path: &Path| unfollowed.push(dump::relative_path(&root, path));
    walk_code_files(
        &root,
        &extensions,
        &mut keep_dir,
        &mut keep_unfollowed,
        &mut |path| {
            let rel = dump::relative_path(&root, path);
            let Some((mut file, meta)) = open_regular_nofollow(path)? else {
                manifest.skipped_paths.insert(rel);
                return Ok(());
            };
            let len = meta.len();
            if len > max_file_bytes {
                tracing::debug!(
                    path = %path.display(),
                    len,
                    max = max_file_bytes,
                    "github: skip oversized file"
                );
                manifest.skipped_paths.insert(rel);
                return Ok(());
            }
            let mtime = meta.modified().ok();
            if let (Some(since), Some(mtime)) = (since, mtime) {
                if mtime <= since {
                    return Ok(());
                }
            }

            let mut bytes = Vec::with_capacity(len as usize);
            file.read_to_end(&mut bytes).map_err(|e| {
                KurultaiError::connector("github", format!("read {}: {e}", path.display()))
            })?;
            let text = match String::from_utf8(bytes) {
                Ok(t) => t,
                Err(_) => {
                    tracing::debug!(path = %path.display(), "github: skip non-utf8 file");
                    manifest.skipped_paths.insert(rel);
                    return Ok(());
                }
            };

            let updated = mtime
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|d| DateTime::from_timestamp(d.as_secs() as i64, 0).unwrap_or_else(Utc::now))
                .unwrap_or_else(Utc::now);

            let atoms = file_to_atoms(&source_name, &rel, &text, updated);
            // Content that yields nothing (minified) is skipped; an empty file is not.
            if atoms.is_empty() && !text.trim().is_empty() {
                manifest.skipped_paths.insert(rel);
            } else {
                manifest.present_paths.insert(rel);
            }
            for atom in atoms {
                by_source_id.insert(atom.source_id.clone(), atom);
            }
            Ok(())
        },
    )?;
    manifest.skipped_paths.extend(unfollowed);

    // A full index drops whatever is not returned, so an allowlist that
    // matches nothing is named here rather than reported as an empty set.
    if full && repos.is_some() && !matched_repo {
        return Err(KurultaiError::connector(
            "github",
            format!(
                "repos allowlist matches no directory under {}; refusing full reindex",
                root.display()
            ),
        ));
    }

    manifest.finish(&root);
    Ok(Scan {
        atoms: by_source_id.into_values().collect(),
        manifest: Some(manifest),
        cursor: None,
    })
}

/// Open a regular file without following symlinks. Returns `Ok(None)` to skip.
fn open_regular_nofollow(path: &Path) -> Result<Option<(File, std::fs::Metadata)>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let file = match fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
        {
            Ok(f) => f,
            Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
                tracing::debug!(path = %path.display(), "github: skip symlink");
                return Ok(None);
            }
            Err(e) => {
                return Err(KurultaiError::connector(
                    "github",
                    format!("open {}: {e}", path.display()),
                ));
            }
        };
        let meta = file.metadata().map_err(|e| {
            KurultaiError::connector("github", format!("fstat {}: {e}", path.display()))
        })?;
        if !meta.is_file() {
            return Ok(None);
        }
        Ok(Some((file, meta)))
    }
    #[cfg(not(unix))]
    {
        let meta = fs::symlink_metadata(path).map_err(|e| {
            KurultaiError::connector("github", format!("lstat {}: {e}", path.display()))
        })?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Ok(None);
        }
        let file = File::open(path).map_err(|e| {
            KurultaiError::connector("github", format!("open {}: {e}", path.display()))
        })?;
        Ok(Some((file, meta)))
    }
}

fn should_skip_dir(name: &str) -> bool {
    name.starts_with('.') || SKIP_DIRS.contains(&name)
}

/// `unfollowed` gets every entry in scope that is not walked or visited because
/// it is a link or not a regular file.
fn walk_code_files(
    root: &Path,
    extensions: &HashSet<String>,
    keep_dir: &mut dyn FnMut(&Path) -> bool,
    unfollowed: &mut dyn FnMut(&Path),
    visit: &mut dyn FnMut(&Path) -> Result<()>,
) -> Result<()> {
    let entries = fs::read_dir(root).map_err(|e| {
        KurultaiError::connector("github", format!("read_dir {}: {e}", root.display()))
    })?;
    for entry in entries {
        let entry = entry.map_err(|e| KurultaiError::connector("github", e.to_string()))?;
        let file_type = entry
            .file_type()
            .map_err(|e| KurultaiError::connector("github", e.to_string()))?;
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let in_scope_file = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| extensions.contains(&e.to_ascii_lowercase()))
            && !is_generated_file(&path);
        if file_type.is_symlink() {
            // A link to a directory, or to nothing, may stand where files were.
            let may_be_dir = fs::metadata(&path).map_or(true, |m| m.is_dir());
            if in_scope_file || (may_be_dir && !should_skip_dir(name)) {
                unfollowed(&path);
            }
            continue;
        }
        if file_type.is_dir() {
            if should_skip_dir(name) || !keep_dir(&path) {
                continue;
            }
            walk_code_files(&path, extensions, keep_dir, unfollowed, visit)?;
        } else if in_scope_file {
            if file_type.is_file() {
                visit(&path)?;
            } else {
                unfollowed(&path);
            }
        }
    }
    Ok(())
}

fn file_to_atoms(
    source: &str,
    rel_path: &str,
    text: &str,
    source_updated_at: DateTime<Utc>,
) -> Vec<KnowledgeAtom> {
    let content = text.trim();
    if content.is_empty() || is_minified_content(content) {
        return Vec::new();
    }
    let pieces = split_by_words(content, MAX_CHUNK_WORDS);
    let chunk_count = pieces.len() as u32;
    let mut atoms: Vec<KnowledgeAtom> = pieces
        .into_iter()
        .enumerate()
        .map(|(i, body)| {
            let title = if chunk_count > 1 {
                format!("{rel_path}#c{i}")
            } else {
                rel_path.to_string()
            };
            let content = format!("[{rel_path}]\n{body}");
            make_atom(
                source,
                rel_path,
                &title,
                &content,
                source_updated_at,
                i as u32,
                chunk_count,
            )
        })
        .collect();
    // Read from the whole file: word chunking loses line breaks.
    record_document(&mut atoms, rel_path, content);
    atoms
}

fn split_by_words(text: &str, max_words: usize) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() <= max_words {
        return vec![text.trim().to_string()];
    }
    words.chunks(max_words).map(|c| c.join(" ")).collect()
}

fn make_atom(
    source: &str,
    rel_path: &str,
    title: &str,
    content: &str,
    source_updated_at: DateTime<Utc>,
    chunk_index: u32,
    chunk_count: u32,
) -> KnowledgeAtom {
    let source_id = if chunk_count > 1 {
        format!("{rel_path}#c{chunk_index}")
    } else {
        rel_path.to_string()
    };
    let hash = sha256_hex(content);
    let id = atom_id_from_hash(source, &source_id, &hash);
    let summary: String = content.chars().take(280).collect();
    let ext = Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_string();

    KnowledgeAtom {
        id,
        source: source.to_string(),
        source_id,
        title: title.to_string(),
        summary,
        content: content.to_string(),
        question: None,
        resolution: None,
        tags: if ext.is_empty() {
            vec!["code".into()]
        } else {
            vec!["code".into(), ext]
        },
        source_updated_at,
        indexed_at: Utc::now(),
        embedding: None,
        metadata: HashMap::from([
            ("content_hash".into(), hash),
            ("rel_path".into(), rel_path.to_string()),
            ("chunk_index".into(), chunk_index.to_string()),
            ("chunk_count".into(), chunk_count.to_string()),
        ]),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::SourceKind;
    use std::io::Write;

    fn fixture_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        fs::create_dir_all(&src).unwrap();
        let mut f = fs::File::create(src.join("lib.rs")).unwrap();
        writeln!(
            f,
            "// KNOWN_GITHUB_PHRASE_42 appears here for search fixtures with enough detail.\npub fn hello() {{}}"
        )
        .unwrap();

        // Should be skipped
        let nm = dir.path().join("node_modules").join("pkg");
        fs::create_dir_all(&nm).unwrap();
        let mut junk = fs::File::create(nm.join("index.js")).unwrap();
        writeln!(junk, "SHOULD_NOT_INDEX_NODE_MODULES").unwrap();

        dir
    }

    #[tokio::test]
    async fn full_sync_indexes_fixture_rs() {
        let dir = fixture_repo();
        let mut c = GitHubConnector::new();
        c.init(&SourceConfig {
            name: "pace".into(),
            kind: SourceKind::GitHub,
            enabled: true,
            poll_interval_secs: 60,
            extra: HashMap::from([(
                "root_path".into(),
                dir.path().to_string_lossy().into_owned(),
            )]),
        })
        .await
        .unwrap();

        let atoms = c.full_sync().await.unwrap();
        assert!(!atoms.is_empty());
        assert!(atoms.iter().all(|a| a.source == "pace"));
        assert!(atoms
            .iter()
            .any(|a| a.content.contains("KNOWN_GITHUB_PHRASE_42")));
        assert!(!atoms
            .iter()
            .any(|a| a.content.contains("SHOULD_NOT_INDEX_NODE_MODULES")));
    }

    #[tokio::test]
    async fn init_requires_root_path() {
        let mut c = GitHubConnector::new();
        let err = c
            .init(&SourceConfig {
                name: "gh".into(),
                kind: SourceKind::GitHub,
                enabled: true,
                poll_interval_secs: 60,
                extra: HashMap::new(),
            })
            .await
            .unwrap_err();
        assert!(err.to_string().contains("root_path"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn skips_symlinks() {
        use std::os::unix::fs::symlink;
        let dir = fixture_repo();
        let target = dir.path().join("src/lib.rs");
        let link = dir.path().join("evil.rs");
        symlink(&target, &link).unwrap();
        let mut c = GitHubConnector::new();
        c.init(&SourceConfig {
            name: "pace".into(),
            kind: SourceKind::GitHub,
            enabled: true,
            poll_interval_secs: 60,
            extra: HashMap::from([(
                "root_path".into(),
                dir.path().to_string_lossy().into_owned(),
            )]),
        })
        .await
        .unwrap();
        let atoms = c.full_sync().await.unwrap();
        assert!(
            !atoms.iter().any(|a| {
                a.metadata.get("rel_path").is_some_and(|p| p == "evil.rs")
                    || a.source_id == "evil.rs"
                    || a.source_id.starts_with("evil.rs#")
            }),
            "symlink evil.rs must not produce atoms"
        );
    }

    #[test]
    fn is_generated_file_detects_hashed_bundles() {
        assert!(is_generated_file(Path::new("7340adf74ff47ec0.js")));
        assert!(is_generated_file(Path::new("brain-DSYQzhy.js")));
        assert!(is_generated_file(Path::new("_next/static/chunks/foo.js")));
        assert!(is_generated_file(Path::new("out/static/js/main.js")));
        assert!(is_generated_file(Path::new("src/__generated__/api.ts")));
        assert!(is_generated_file(Path::new("src/generated/schema.ts")));
    }

    #[test]
    fn is_generated_file_passes_source_files() {
        assert!(!is_generated_file(Path::new("src/main.rs")));
        assert!(!is_generated_file(Path::new("App.tsx")));
        assert!(!is_generated_file(Path::new("my-feature-v2.ts")));
        assert!(!is_generated_file(Path::new("README.md")));
        // Hash heuristic must NOT fire on non-web-asset extensions
        assert!(!is_generated_file(Path::new("config-abc1234.toml")));
        assert!(!is_generated_file(Path::new("migration-20240101.sql")));
    }

    #[test]
    fn is_minified_content_detects_single_line_js() {
        let minified = "a".repeat(600);
        assert!(is_minified_content(&minified));
    }

    #[test]
    fn is_minified_content_passes_normal_source() {
        let source = "fn main() {\n    println!(\"hello\");\n}\n// more lines\npub fn foo() {}";
        assert!(!is_minified_content(source));
    }

    #[test]
    fn is_minified_content_passes_short_single_line() {
        let short = "a".repeat(300);
        assert!(!is_minified_content(&short));
    }

    #[test]
    fn file_to_atoms_rejects_minified_content() {
        let minified = "x".repeat(600);
        let atoms = file_to_atoms("test", "bundle.js", &minified, Utc::now());
        assert!(atoms.is_empty());
    }

    #[tokio::test]
    async fn poll_skips_unchanged() {
        let dir = fixture_repo();
        let mut c = GitHubConnector::new();
        c.init(&SourceConfig {
            name: "pace".into(),
            kind: SourceKind::GitHub,
            enabled: true,
            poll_interval_secs: 60,
            extra: HashMap::from([(
                "root_path".into(),
                dir.path().to_string_lossy().into_owned(),
            )]),
        })
        .await
        .unwrap();
        let first = c.full_sync().await.unwrap();
        assert!(!first.is_empty());
        // Coarse-mtime overlap re-emits until watermark is ≥2s past file mtimes.
        tokio::time::sleep(Duration::from_secs(3)).await;
        let _advance = c.poll().await.unwrap();
        let quiet = c.poll().await.unwrap();
        assert!(quiet.is_empty());
    }

    fn org_tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for repo in ["o/a", "o/b", "p/a"] {
            let path = dir.path().join(repo).join("src");
            fs::create_dir_all(&path).unwrap();
            fs::write(
                path.join("lib.rs"),
                format!("// marker {repo}\npub fn f() {{}}\n"),
            )
            .unwrap();
        }
        dir
    }

    fn source_with_repos(root: &Path, repos: Option<&str>) -> SourceConfig {
        let mut extra = HashMap::from([("root_path".into(), root.to_string_lossy().into_owned())]);
        if let Some(repos) = repos {
            extra.insert("repos".into(), repos.to_string());
        }
        SourceConfig {
            name: "repos".into(),
            kind: SourceKind::GitHub,
            enabled: true,
            poll_interval_secs: 60,
            extra,
        }
    }

    async fn connector_for(root: &Path, repos: Option<&str>) -> GitHubConnector {
        let mut c = GitHubConnector::new();
        c.init(&source_with_repos(root, repos)).await.unwrap();
        c
    }

    fn indexed_paths(atoms: &[KnowledgeAtom]) -> Vec<String> {
        let mut paths: Vec<String> = atoms.iter().map(|a| a.source_id.clone()).collect();
        paths.sort();
        paths
    }

    #[tokio::test]
    async fn no_repos_key_walks_every_directory() {
        let dir = org_tree();
        let atoms = connector_for(dir.path(), None)
            .await
            .full_sync()
            .await
            .unwrap();
        assert_eq!(
            indexed_paths(&atoms),
            ["o/a/src/lib.rs", "o/b/src/lib.rs", "p/a/src/lib.rs"]
        );
    }

    #[tokio::test]
    async fn repos_key_skips_unlisted_owner_and_repo_dirs() {
        let dir = org_tree();
        let c = connector_for(dir.path(), Some("o/a")).await;
        assert_eq!(
            indexed_paths(&c.full_sync().await.unwrap()),
            ["o/a/src/lib.rs"]
        );
        assert_eq!(indexed_paths(&c.poll().await.unwrap()), ["o/a/src/lib.rs"]);
    }

    #[tokio::test]
    async fn repos_key_tolerates_whitespace_trailing_commas_and_case() {
        let dir = org_tree();
        let atoms = connector_for(dir.path(), Some("  O/A , p/a ,, "))
            .await
            .full_sync()
            .await
            .unwrap();
        assert_eq!(indexed_paths(&atoms), ["o/a/src/lib.rs", "p/a/src/lib.rs"]);
    }

    #[tokio::test]
    async fn blank_repos_key_is_the_same_as_no_key() {
        let dir = org_tree();
        let atoms = connector_for(dir.path(), Some(" , "))
            .await
            .full_sync()
            .await
            .unwrap();
        assert_eq!(atoms.len(), 3);
    }

    #[tokio::test]
    async fn repos_key_rejects_entries_that_are_not_owner_repo() {
        let dir = org_tree();
        for bad in ["a", "o/a/src", "o/", "/a", "o/a,b"] {
            let err = GitHubConnector::new()
                .init(&source_with_repos(dir.path(), Some(bad)))
                .await
                .unwrap_err();
            assert!(err.to_string().contains("owner/repo"), "{bad}: {err}");
        }
    }

    /// Only an allowlist matching nothing is refused. With one listed repo
    /// absent the full sync returns the present ones, so a reindex drops the
    /// absent repo's atoms; the sync script aborts before that happens.
    #[tokio::test]
    async fn full_sync_proceeds_when_only_some_listed_repos_exist() {
        let dir = org_tree();
        let c = connector_for(dir.path(), Some("o/a,o/missing")).await;
        assert_eq!(
            indexed_paths(&c.full_sync().await.unwrap()),
            ["o/a/src/lib.rs"]
        );
    }

    #[tokio::test]
    async fn full_sync_refuses_allowlist_matching_no_directory() {
        let dir = org_tree();
        let c = connector_for(dir.path(), Some("o/missing,q/a")).await;
        let err = c.full_sync().await.unwrap_err();
        assert!(err.to_string().contains("matches no directory"), "{err}");
        assert!(c.poll().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn stored_sync_list_overrides_the_file_and_reindexes_unchanged_files() {
        let tree = org_tree();
        let mut source = source_with_repos(tree.path(), None);
        source.name = "override-test".into();
        let mut connector = GitHubConnector::new();
        connector.init(&source).await.unwrap();
        let everything = indexed_paths(&connector.poll().await.unwrap());
        assert!(!everything.is_empty());

        let first = everything[0].clone();
        let repo = first.split('/').take(2).collect::<Vec<_>>().join("/");
        let overrides = crate::settings::Overrides::global();
        overrides
            .set("repos.override-test", Some(&repo.to_ascii_lowercase()))
            .unwrap();
        let listed = indexed_paths(&connector.poll().await.unwrap());
        overrides.set("repos.override-test", None).unwrap();
        assert!(
            !listed.is_empty() && listed.len() < everything.len(),
            "{listed:?}"
        );
        assert!(listed.iter().all(|p| p.starts_with(&repo)), "{listed:?}");
    }
}

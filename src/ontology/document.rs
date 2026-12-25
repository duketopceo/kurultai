//! Document identity, code detection and readable titles.
//!
//! Chunks are retrieval units; the ontology holds one instance per document.

use crate::hashutil::sha256_hex;
use crate::types::KnowledgeAtom;
use std::path::Path;

/// Prefix of document instance ids.
pub const DOCUMENT_ID_PREFIX: &str = "ent:doc-";

/// Longest instance name taken from document content.
const MAX_NAME_CHARS: usize = 120;

const CODE_EXTENSIONS: &[&str] = &[
    "astro", "bash", "bat", "c", "cc", "cjs", "clj", "conf", "cpp", "cs", "css", "cts", "cxx",
    "dart", "erl", "ex", "exs", "fish", "go", "gradle", "groovy", "h", "hcl", "hpp", "hs", "htm",
    "html", "ini", "java", "js", "json", "jsonc", "jsx", "kt", "kts", "less", "lua", "m", "mjs",
    "mm", "mts", "nix", "php", "pl", "proto", "ps1", "py", "r", "rb", "rs", "sass", "scala",
    "scss", "sh", "sql", "svelte", "swift", "tf", "tfvars", "toml", "ts", "tsx", "vue", "xml",
    "yaml", "yml", "zig", "zsh",
];

const CODE_FILE_NAMES: &[&str] = &["dockerfile", "makefile", "rakefile", "gemfile", "justfile"];

/// File names that say nothing without their folder.
const GENERIC_FILE_NAMES: &[&str] = &[
    "__init__.py",
    "index.js",
    "index.md",
    "index.ts",
    "index.tsx",
    "lib.rs",
    "main.go",
    "main.py",
    "main.rs",
    "mod.rs",
    "readme.md",
];

/// Whether a path names a source or configuration file.
pub fn is_code_path(path: &str) -> bool {
    let file = file_name(path).to_ascii_lowercase();
    if CODE_FILE_NAMES.contains(&file.as_str()) {
        return true;
    }
    file.rsplit_once('.')
        .is_some_and(|(_, ext)| CODE_EXTENSIONS.contains(&ext))
}

/// A record from a JSON dump is prose even though its file is `.json`.
pub fn is_code_atom(atom: &KnowledgeAtom) -> bool {
    !atom.metadata.contains_key("record_index") && is_code_path(&document_path(atom))
}

/// The path or id shared by every chunk of one document. A JSON record with its
/// own `id` keeps it when records move within the file.
pub fn document_path(atom: &KnowledgeAtom) -> String {
    if atom.metadata.contains_key("record_index") {
        if let (Some(rel), Some(id)) = (
            atom.metadata.get("rel_path"),
            atom.metadata.get("external_id"),
        ) {
            return format!("{rel}/id:{id}");
        }
    } else {
        if let Some(rel) = atom.metadata.get("rel_path").filter(|r| !r.is_empty()) {
            return rel.clone();
        }
    }
    strip_chunk_suffix(&atom.source_id).to_string()
}

fn strip_chunk_suffix(source_id: &str) -> &str {
    match source_id.rsplit_once("#c") {
        Some((head, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => head,
        _ => source_id,
    }
}

/// Ontology instance id of a document. It does not change when the content does.
pub fn document_entity_id(source: &str, path: &str) -> String {
    let hash = sha256_hex(&format!("{source}\0{path}"));
    format!("{DOCUMENT_ID_PREFIX}{}", &hash[..16])
}

/// Instance id of the document an atom belongs to.
pub fn atom_entity_id(atom: &KnowledgeAtom) -> String {
    document_entity_id(&atom.source, &document_path(atom))
}

/// A JSON record without an `id` is known only by its position, which is not an
/// identity a proposal or a marker can rest on.
pub fn has_stable_identity(atom: &KnowledgeAtom) -> bool {
    !atom.metadata.contains_key("record_index") || atom.metadata.contains_key("external_id")
}

/// Single line, no control or invisible characters, bounded length.
pub fn clean_name(raw: &str) -> String {
    let spaced: String = raw
        .chars()
        .filter(|c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let joined = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(MAX_NAME_CHARS).collect()
}

fn file_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or(path)
}

fn file_title(path: &str) -> String {
    let file = file_name(path);
    if GENERIC_FILE_NAMES.contains(&file.to_ascii_lowercase().as_str()) {
        if let Some(parent) = Path::new(path)
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|p| p.to_str())
        {
            return format!("{parent}/{file}");
        }
    }
    file.to_string()
}

fn frontmatter(text: &str) -> Option<&str> {
    let text = text.trim_start_matches('\u{feff}');
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    rest.find("\n---").map(|end| &rest[..end])
}

fn frontmatter_value(text: &str, keys: &[&str]) -> Option<String> {
    frontmatter(text)?.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if !keys.iter().any(|k| key.trim().eq_ignore_ascii_case(k)) {
            return None;
        }
        let value = value.trim().trim_matches(['"', '\'']).trim();
        (!value.is_empty()).then(|| value.to_string())
    })
}

/// First level-one heading outside fenced code.
fn first_h1(text: &str) -> Option<String> {
    let body = match frontmatter(text) {
        Some(fm) => &text[text.find(fm).map_or(0, |at| at + fm.len())..],
        None => text,
    };
    let mut fenced = false;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
        } else if !fenced {
            if let Some(heading) = line.strip_prefix("# ") {
                let heading = heading.trim().trim_end_matches('#').trim();
                if !heading.is_empty() {
                    return Some(heading.to_string());
                }
            }
        }
    }
    None
}

/// Readable name of a whole document: front-matter `title`, then the first H1
/// of prose, then the file name.
pub fn document_title(path: &str, text: &str) -> String {
    let from_text = if is_code_path(path) {
        None
    } else {
        frontmatter_value(text, &["title"]).or_else(|| first_h1(text))
    };
    let name = clean_name(&from_text.unwrap_or_default());
    if name.is_empty() {
        clean_name(&file_title(path))
    } else {
        name
    }
}

/// Front-matter `type` / `class` / `category` of a prose document.
pub fn document_type(path: &str, text: &str) -> Option<String> {
    if is_code_path(path) {
        return None;
    }
    frontmatter_value(text, &["type", "class", "category"]).map(|v| clean_name(&v))
}

/// Record the whole document's title and declared type on each of its chunks.
/// Metadata only: atom ids hash content, so they do not change.
pub fn record_document(atoms: &mut [KnowledgeAtom], path: &str, text: &str) {
    let title = document_title(path, text);
    let kind = document_type(path, text);
    for atom in atoms {
        atom.metadata.insert("doc_title".into(), title.clone());
        if let Some(kind) = &kind {
            atom.metadata.insert("doc_type".into(), kind.clone());
        }
    }
}

/// Readable name of the document an atom belongs to.
pub fn atom_document_title(atom: &KnowledgeAtom) -> String {
    let recorded = atom
        .metadata
        .get("doc_title")
        .map(|t| clean_name(t))
        .filter(|t| !t.is_empty());
    if let Some(title) = recorded {
        return title;
    }
    if atom.metadata.contains_key("rel_path") && !atom.metadata.contains_key("record_index") {
        return document_title(&document_path(atom), &atom.content);
    }
    let title = clean_name(strip_chunk_suffix(&atom.title));
    if title.is_empty() {
        clean_name(&atom.source_id)
    } else {
        title
    }
}

/// Sort key within a document; the smallest is the anchor chunk.
pub fn chunk_order(atom: &KnowledgeAtom) -> (u32, &str) {
    let index = atom
        .metadata
        .get("chunk_index")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    (index, &atom.source_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atom(source_id: &str, meta: &[(&str, &str)]) -> KnowledgeAtom {
        KnowledgeAtom {
            source: "repos".into(),
            source_id: source_id.into(),
            title: source_id.into(),
            metadata: meta
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn chunks_share_one_document_and_id() {
        let a = atom("o/r/x.md#c0", &[("rel_path", "o/r/x.md")]);
        let b = atom("o/r/x.md#Setup#c2", &[("rel_path", "o/r/x.md")]);
        assert_eq!(document_path(&a), document_path(&b));
        assert_eq!(document_path(&atom("n/y.md#c3", &[])), "n/y.md");
        assert_eq!(
            document_entity_id("repos", "o/r/x.md"),
            document_entity_id("repos", &document_path(&a))
        );
    }

    #[test]
    fn title_order_is_frontmatter_h1_filename() {
        let fm = "---\ntitle: Deploy Runbook\n---\n# Other\n";
        assert_eq!(document_title("a/x.md", fm), "Deploy Runbook");
        assert_eq!(
            document_title("a/x.md", "```\n# not this\n```\n# Real Title\n"),
            "Real Title"
        );
        assert_eq!(document_title("a/x.md", "plain body"), "x.md");
        let crlf = "---\r\ntitle: Windows Note\r\n---\r\nbody\r\n";
        assert_eq!(document_title("a/x.md", crlf), "Windows Note");
        assert_eq!(
            document_title("src/store/mod.rs", "# comment"),
            "store/mod.rs"
        );
    }

    #[test]
    fn json_records_are_not_code() {
        let record = atom(
            "dump.json/0",
            &[("rel_path", "dump.json"), ("record_index", "0")],
        );
        assert!(!is_code_atom(&record));
        assert_eq!(document_path(&record), "dump.json/0");
        assert!(!has_stable_identity(&record));
        let keyed = atom(
            "dump.json/3",
            &[
                ("rel_path", "dump.json"),
                ("record_index", "3"),
                ("external_id", "r-9"),
            ],
        );
        assert_eq!(document_path(&keyed), "dump.json/id:r-9");
        assert!(has_stable_identity(&keyed));
        assert!(is_code_atom(&atom("a.rs", &[("rel_path", "a.rs")])));
    }

    #[test]
    fn names_are_cleaned_and_bounded() {
        assert_eq!(clean_name("a\n\u{202e}b\u{7}  c"), "a b c");
        assert_eq!(clean_name(&"x".repeat(500)).chars().count(), 120);
    }
}

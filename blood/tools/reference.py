#!/usr/bin/env python3
"""Independent Python reference for Kurultai's deterministic core.

Transcribed from Rust source at kurultai@ba8f795 (read-only checkout):
  src/quality/gate.rs, src/quality/merge.rs, src/query/rrf.rs,
  src/query/hybrid.rs, src/rerank/mod.rs, src/store/mod.rs (FTS query),
  src/ingest/dump.rs, src/project.rs, src/environment.rs, src/write_policy.rs,
  src/security/redact.rs, src/config/mod.rs,
  src/memory/tier.rs, src/synthesize/mod.rs, src/types.rs (Citation, SoftLabel),
  src/query/context.rs, src/brain/mod.rs (AgentAtomView excerpt),
  src/mcp/brain.rs (diversify_by_source), src/mcp/init.rs (AgentTarget, init_walkthrough).
It is NOT upstream code and upstream was not executed for parity. This module
generates golden fixtures and independently checks the Blood port.

vector_cosine is an independent scalar f64 transcription of the BloodDB MIT
vector cosine semantics adapted in blood/main.blood; it is not from Rust.
"""
from __future__ import annotations

import hashlib
import json
import math
import struct
import sys
from typing import Any

MIN_TRUSTED_CHARS = 80
MAX_PROJECT_LEN = 64
RRF_K = 60.0
SOFT_LABEL_BOOST_ALPHA = 0.5
SOFT_LABEL_MAX = 16
QUALITY_BOOST_ALPHA = 0.15
MAX_CHUNK_WORDS = 400
SYNTH_MAX_HITS = 8
SYNTH_EXCERPT_CAP = 400
DEFAULT_EXCERPT_CAP = 400
MAX_HITS_PER_SOURCE = 3
QUALITY_SCORE_KEY = "quality_score"
DEFAULT_PROJECT = "default"
BOILERPLATE = [
    "lorem ipsum",
    "todo: replace",
    "placeholder",
    "test test test",
    "asdfasdf",
    "xxx xxx xxx",
]
STOPWORDS = {
    "a", "an", "and", "are", "as", "at", "be", "been", "by", "for", "from", "has", "have", "he",
    "in", "is", "it", "its", "of", "on", "or", "that", "the", "to", "was", "what", "with", "who",
    "how", "why", "where", "when", "does", "do", "did", "can", "could", "would", "should", "will",
    "shall", "this", "these", "those", "i", "you", "we", "they",
}


def f32(x: float) -> float:
    return struct.unpack("f", struct.pack("f", float(x)))[0]


def ascii_lower(s: str) -> str:
    return "".join(chr(ord(c) + 32) if "A" <= c <= "Z" else c for c in s)


def sha256_hex(s: str) -> str:
    return hashlib.sha256(s.encode("utf-8")).hexdigest()


def atom_id(source: str, source_id: str, content_hash: str) -> str:
    return sha256_hex(f"{source}\0{source_id}\0{content_hash}")


# ── Atom parsing/output ──────────────────────────────────────────────────────

def parse_atom(v: dict[str, Any]) -> dict[str, Any]:
    return {
        "id": str(v.get("id", "")),
        "source": str(v.get("source", "")),
        "source_id": str(v.get("source_id", "")),
        "title": str(v.get("title", "")),
        "summary": str(v.get("summary", "")),
        "content": str(v.get("content", "")),
        "resolution": v.get("resolution") if v.get("resolution") is not None else None,
        "tags": [str(x) for x in (v.get("tags") or [])],
        "metadata": {str(k): str(val) for k, val in (v.get("metadata") or {}).items()},
        "trust_lane": "quarantine" if v.get("trust_lane") == "quarantine" else "trusted",
        "indexed_at": str(v.get("indexed_at", "")),
        "soft_labels": parse_soft_labels(v.get("soft_labels")),
    }


def parse_soft_labels(v: Any) -> list[dict[str, Any]]:
    out = []
    for sl in v or []:
        out.append({
            "label_id": int(sl.get("label_id", 0)),
            "name": str(sl.get("name", "")),
            "score": f32(float(sl.get("score", 0.0))),
            "aliases": [str(a) for a in (sl.get("aliases") or [])],
        })
    return out


def atom_out(a: dict[str, Any]) -> dict[str, Any]:
    return {
        "id": a["id"], "source": a["source"], "source_id": a["source_id"],
        "title": a["title"], "summary": a["summary"], "content": a["content"],
        "resolution": a["resolution"], "tags": a["tags"], "metadata": a["metadata"],
        "trust_lane": a["trust_lane"], "indexed_at": a["indexed_at"],
    }


def parse_ranked(v: dict[str, Any]) -> dict[str, Any]:
    return {
        "id": str(v.get("id", "")),
        "score": float(v.get("score", 0.0)),
        "rank": int(v.get("rank", 0)),
        "matched_by": [str(x) for x in (v.get("matched_by") or [])],
        "soft_labels": parse_soft_labels(v.get("soft_labels")),
        "is_trusted": v.get("trust_lane", "trusted") != "quarantine",
        "quality_raw": (v.get("metadata") or {}).get(QUALITY_SCORE_KEY),
    }


def ranked_out(r: dict[str, Any]) -> dict[str, Any]:
    return {"id": r["id"], "score": r["score"], "rank": r["rank"], "matched_by": r["matched_by"]}


# ── Gate ─────────────────────────────────────────────────────────────────────

def has_non_empty_tags(tags: list[str]) -> bool:
    return any(t.strip() for t in tags)


def is_thin_or_boilerplate(content: str) -> bool:
    trimmed = content.strip()
    lower = ascii_lower(trimmed)
    if any(p in lower for p in BOILERPLATE):
        return True
    words = trimmed.split()
    unique = set(words)
    return len(words) >= 12 and len(unique) * 4 <= len(words)


def gate(atom: dict[str, Any], trusted_existing: list[dict[str, Any]]) -> dict[str, Any]:
    if not has_non_empty_tags(atom["tags"]):
        return {"outcome": "quarantine", "reason": "untagged"}
    h = sha256_hex(atom["content"])
    for existing in trusted_existing:
        if existing["trust_lane"] == "trusted" and sha256_hex(existing["content"]) == h and existing["id"] != atom["id"]:
            return {"outcome": "quarantine", "reason": f"exact_duplicate:{existing['id']}"}
    if len(atom["content"].strip()) < MIN_TRUSTED_CHARS:
        return {"outcome": "quarantine", "reason": "low_quality:too_short"}
    if is_thin_or_boilerplate(atom["content"]):
        return {"outcome": "quarantine", "reason": "low_quality:thin"}
    return {"outcome": "trusted"}


# ── Merge ────────────────────────────────────────────────────────────────────

def normalize_body(content: str) -> str:
    out = []
    prev_space = False
    for ch in content:
        if ch.isalnum():
            out.append(ch.lower())
            prev_space = False
        elif not prev_space:
            out.append(" ")
            prev_space = True
    return " ".join("".join(out).split())


def jaccard(a: str, b: str) -> float:
    ta, tb = set(a.split()), set(b.split())
    if not ta and not tb:
        return 1.0
    if not ta or not tb:
        return 0.0
    inter = len(ta & tb)
    union = len(ta | tb)
    return 0.0 if union == 0 else inter / union


def field_conflict(a: str, b: str) -> bool:
    a, b = a.strip(), b.strip()
    if not a or not b:
        return False
    return ascii_lower(a) != ascii_lower(b)


def has_merge_conflict(a: dict[str, Any], b: dict[str, Any]) -> bool:
    if field_conflict(a["title"], b["title"]) or field_conflict(a["summary"], b["summary"]):
        return True
    ra, rb = a["resolution"], b["resolution"]
    if ra is not None and rb is not None and ra.strip() and rb.strip():
        return ascii_lower(ra.strip()) != ascii_lower(rb.strip())
    return False


def bodies_similar(a: dict[str, Any], b: dict[str, Any], threshold: float) -> bool:
    if sha256_hex(a["content"]) == sha256_hex(b["content"]):
        return True
    return jaccard(normalize_body(a["content"]), normalize_body(b["content"])) >= threshold


def survivor_side(a: dict[str, Any], b: dict[str, Any]) -> int:
    if a["trust_lane"] == "trusted" and b["trust_lane"] == "quarantine":
        return 0
    if a["trust_lane"] == "quarantine" and b["trust_lane"] == "trusted":
        return 1
    if a["indexed_at"] < b["indexed_at"]:
        return 0
    if b["indexed_at"] < a["indexed_at"]:
        return 1
    return 0 if a["id"] <= b["id"] else 1


def merge_additive(survivor: dict[str, Any], loser: dict[str, Any]) -> dict[str, Any]:
    out = json.loads(json.dumps(survivor))
    for t in loser["tags"]:
        if t not in out["tags"]:
            out["tags"].append(t)
    for k, v in loser["metadata"].items():
        if k not in out["metadata"]:
            out["metadata"][k] = v
    res = out["resolution"]
    if res is None or not res.strip():
        if loser["resolution"] is not None and loser["resolution"].strip():
            out["resolution"] = loser["resolution"]
    return out


# ── RRF / ranking ────────────────────────────────────────────────────────────

def candidate_limit(final_limit: int) -> int:
    product = min(final_limit * 4, 2**64 - 1)
    return min(max(product, 20), 100)


def rrf(arms: list[dict[str, Any]], k: float) -> list[dict[str, Any]]:
    acc: dict[str, dict[str, Any]] = {}
    for arm in arms:
        method = str(arm["method"])
        for idx, raw_id in enumerate(arm["ids"]):
            rid = str(raw_id)
            rank = idx + 1
            contrib = 1.0 / (k + rank)
            entry = acc.setdefault(rid, {"score": 0.0, "matched_by": []})
            entry["score"] += contrib
            if method not in entry["matched_by"]:
                entry["matched_by"].append(method)
    out = []
    for rid, entry in acc.items():
        methods = sorted(entry["matched_by"])
        if "fts" in methods and "vector" in methods:
            methods = ["fts", "vector"]
        out.append({"id": rid, "score": entry["score"], "matched_by": methods})
    out.sort(key=lambda x: (-x["score"], x["id"]))
    return out


def resort_ranked(results: list[dict[str, Any]]) -> list[dict[str, Any]]:
    results.sort(key=lambda x: (-x["score"], x["id"]))
    for i, r in enumerate(results):
        r["rank"] = i
    return results


def query_matches_soft_label(query_lc: str, labels: list[dict[str, Any]]) -> float | None:
    best: float | None = None
    for sl in labels:
        name = sl["name"].lower()
        if name and name in query_lc:
            best = sl["score"] if best is None else max(best, sl["score"])
        for alias in sl["aliases"]:
            a = alias.lower()
            if a and a in query_lc:
                best = sl["score"] if best is None else max(best, sl["score"])
    return best


def normalize_soft_labels(labels: list[dict[str, Any]]) -> list[dict[str, Any]]:
    out = []
    for l in labels[:SOFT_LABEL_MAX]:
        name = l["name"].strip()
        if name:
            out.append({
                "label_id": l["label_id"],
                "name": name,
                "score": f32(min(max(l["score"], 0.0), 1.0)),
                "aliases": list(l["aliases"]),
            })
    return out


def apply_soft_label_boost(query: str, results: list[dict[str, Any]]) -> list[dict[str, Any]]:
    q = query.lower()
    boosted = False
    for r in results:
        best = query_matches_soft_label(q, r["soft_labels"])
        if best is not None:
            r["score"] *= 1.0 + SOFT_LABEL_BOOST_ALPHA * float(best)
            if "soft_label" not in r["matched_by"]:
                r["matched_by"].append("soft_label")
            boosted = True
    return resort_ranked(results) if boosted else results


def apply_quality_score_boost(results: list[dict[str, Any]]) -> list[dict[str, Any]]:
    boosted = False
    for r in results:
        if not r["is_trusted"]:
            continue
        raw = r["quality_raw"]
        if raw is None:
            continue
        try:
            qs = float(raw)
        except (TypeError, ValueError):
            continue
        qs = min(max(qs, 0.0), 1.0)
        if qs <= 0.0:
            continue
        r["score"] *= 1.0 + QUALITY_BOOST_ALPHA * qs
        if "quality" not in r["matched_by"]:
            r["matched_by"].append("quality")
        boosted = True
    return resort_ranked(results) if boosted else results


def apply_rerank_order(results: list[dict[str, Any]], order: list[str]) -> list[dict[str, Any]]:
    by_id = {r["id"]: r for r in results}  # last duplicate wins (HashMap collect)
    out = []
    for rid in order:
        if rid in by_id:
            out.append(by_id.pop(rid))
    rest = sorted(by_id.values(), key=lambda r: (-r["score"], r["id"]))
    out.extend(rest)
    for i, r in enumerate(out):
        r["rank"] = i
    return out


# ── FTS query sanitizer ──────────────────────────────────────────────────────

def sanitize_fts_query(query: str) -> str:
    out = []
    for token in query.split():
        if not any(c.isalnum() for c in token):
            continue
        cleaned = "".join(c for c in token if c.isalnum() or c in "_-")
        if ascii_lower(cleaned) in STOPWORDS:
            continue
        out.append(f'"{cleaned}"')
    return " ".join(out)


# ── Project ──────────────────────────────────────────────────────────────────

def normalize_project(project: str) -> str:
    trimmed = project.strip()
    if not trimmed:
        return DEFAULT_PROJECT
    return "".join(ch.lower() for ch in trimmed[:MAX_PROJECT_LEN])


def resolve_project(explicit: str | None, env_value: str | None) -> str:
    if explicit is not None and explicit.strip():
        return normalize_project(explicit)
    if env_value is not None and env_value.strip():
        return normalize_project(env_value)
    return DEFAULT_PROJECT


# ── Deployment environment ───────────────────────────────────────────────────

ENVIRONMENT_ALIASES = {
    "dev": "dev", "development": "dev", "local": "dev",
    "staging": "staging", "stage": "staging", "stg": "staging",
    "prod": "prod", "production": "prod",
}
ENVIRONMENT_STORAGE = {
    "dev": ".local/share/kurultai/dev/store.db",
    "staging": ".local/share/kurultai/staging/store.db",
    "prod": ".local/share/kurultai/store.db",
}
ENVIRONMENT_DEFAULT_LOG = {
    "dev": "kurultai=debug,info",
    "staging": "kurultai=info,warn",
    "prod": "kurultai=warn,error",
}
ENVIRONMENT_CLI_LOG = {"dev": "warn", "staging": "error", "prod": "error"}


def environment_profile(raw: str) -> dict[str, Any]:
    lowered = ascii_lower(raw)
    env = ENVIRONMENT_ALIASES.get(lowered)
    if env is None:
        return {
            "ok": False,
            "error": f"configuration error: invalid environment '{lowered}' — expected dev, staging, or prod",
        }
    return {
        "ok": True,
        "environment": env,
        "storage_relative": ENVIRONMENT_STORAGE[env],
        "default_log_filter": ENVIRONMENT_DEFAULT_LOG[env],
        "cli_log_filter": ENVIRONMENT_CLI_LOG[env],
    }


# ── MCP init ─────────────────────────────────────────────────────────────────

AGENT_TARGETS = {
    "cursor": "cursor", "claude": "claude", "codex": "codex",
    "hermes": "hermes", "all": "all", "none": "none",
}


def agent_target(raw: str) -> dict[str, Any]:
    lowered = ascii_lower(raw)
    target = AGENT_TARGETS.get(lowered)
    if target is None:
        return {
            "ok": False,
            "error": (
                f"configuration error: unsupported agent '{lowered}' — "
                "supports: cursor, claude, codex, hermes, all, none"
            ),
        }
    return {"ok": True, "target": target}


def init_walkthrough(
    config_path: str,
    docs: dict[str, Any] | None,
    mcp_paths: list[str],
    agent: str,
    indexed: bool,
) -> dict[str, Any]:
    parsed = agent_target(agent)
    if not parsed["ok"]:
        return parsed
    target = parsed["target"]
    out = f"Config: {config_path}\n"
    if docs is not None:
        out += f"Docs folder: {docs['dir']}\n"
        if docs["starter_written"]:
            out += "  Starter note: welcome.md (tagged so it is searchable)\n"
        else:
            out += "  Existing notes kept (welcome.md not overwritten)\n"
    out += "\n"
    if target == "none":
        out += "MCP: skipped (--agent none)\n"
    else:
        for path in mcp_paths:
            out += f"MCP wired: {path}\n"
        out += "Restart the agent(s) to load the kurultai MCP server.\n"
    out += "\n"
    if indexed:
        out += "Indexed sources (full).\n"
    else:
        out += "Next: kurultai index --full\n"
    out += "\n"
    out += "Without an API key (FTS-only — works now):\n"
    if not indexed:
        out += "  kurultai index --full\n"
    out += "  kurultai search \"welcome\"\n"
    out += "  kurultai daemon --port 8421\n"
    out += "  # Brain UI → http://127.0.0.1:8421/ui/\n"
    out += "\n"
    out += "With embeddings / LLM ask:\n"
    out += "  export OPENROUTER_API_KEY=...   # or KURULTAI_API_KEY\n"
    out += "  kurultai index --full\n"
    out += "  kurultai ask \"what is in my notes?\"\n"
    out += "\n"
    if docs is None:
        out += "Store docs on this device:  kurultai init --docs\n"
    else:
        out += "Drop more markdown in the docs folder (YAML tags: required). Then index again.\n"
    return {"ok": True, "text": out}


# ── Secret redaction ─────────────────────────────────────────────────────────

def is_rust_whitespace(c: int) -> bool:
    return (
        9 <= c <= 13
        or c in (32, 133, 160, 5760, 8232, 8233, 8239, 8287, 12288)
        or 8192 <= c <= 8202
    )


def redact_secrets(text: str) -> str:
    out = text
    idx = out.find("Bearer ")
    if idx != -1:
        end = idx + 7
        while end < len(out) and not is_rust_whitespace(ord(out[end])):
            end += 1
        if end > idx + 7:
            out = out[:idx] + "Bearer ***" + out[end:]
    for prefix in ("sk-", "sk_live_", "sk_test_"):
        start = out.find(prefix)
        if start != -1:
            end = start
            while end < len(out):
                o = ord(out[end])
                ok = (
                    48 <= o <= 57
                    or 65 <= o <= 90
                    or 97 <= o <= 122
                    or o in (95, 45)
                )
                if not ok:
                    break
                end += 1
            if end - start > len(prefix) + 4:
                out = out[:start] + prefix + "***" + out[end:]
    return out


# ── Write policy ─────────────────────────────────────────────────────────────

def transport_is_agent_reachable(t: str) -> bool:
    return t != "cli"


def actor_string(t: str, agent_id: str | None) -> str:
    return f"{t}:{agent_id}" if agent_id is not None else t


def actor_transport(actor: str) -> str:
    head = actor.split(":", 1)[0].strip()
    if head == "cli":
        return "cli"
    if head == "http":
        return "http"
    if head == "ingest":
        return "ingest"
    return "mcp"


def promote_allowed(actor: str, mode: str) -> bool:
    return mode != "shared_closed" or not transport_is_agent_reachable(actor_transport(actor))


def write_policy(inp: dict[str, Any]) -> dict[str, Any]:
    mode = "shared_closed" if inp.get("mode", "solo") == "shared_closed" else "solo"
    transport = inp.get("transport", "cli")
    if transport not in ("mcp", "http", "ingest", "cli"):
        transport = "cli"
    agent_id = inp.get("agent_id")
    ns = inp.get("namespace")
    meta = {str(k): str(v) for k, v in (inp.get("metadata") or {}).items()}
    actor = actor_string(transport, agent_id)
    stamped = dict(meta)
    stamped["write_transport"] = transport
    if agent_id is not None:
        stamped["agent_id"] = agent_id
    if ns is not None:
        stamped["project_id"] = ns
    return {
        "contains_writes": mode == "shared_closed" and transport_is_agent_reachable(transport),
        "actor": actor,
        "promote_allowed": promote_allowed(actor, mode),
        "stamped": stamped,
    }


# ── Memory tier ──────────────────────────────────────────────────────────────

def tier_classify(indexed_at: int, last_accessed_at: int, now: int, hot_access_days: int,
                  hot_index_hours: int, cold_days: int) -> str:
    hot_access_cut = now - hot_access_days * 86400
    hot_index_cut = now - hot_index_hours * 3600
    if last_accessed_at >= hot_access_cut or indexed_at >= hot_index_cut:
        return "hot"
    cold_cut = now - cold_days * 86400
    if last_accessed_at < cold_cut and indexed_at < cold_cut:
        return "cold"
    return "warm"


# ── Dump atomizer ────────────────────────────────────────────────────────────

def clamp01_f32(x: float) -> float:
    return f32(min(max(f32(x), 0.0), 1.0))


def compute_quality_score(content: str) -> float:
    trimmed = content.strip()
    length = len(trimmed)
    if length == 0:
        return 0.0
    length_score = clamp01_f32(f32(f32(length) / 800.0))
    words_list = trimmed.split()
    words = len(words_list)
    word_score = clamp01_f32(f32(f32(words) / 80.0))
    if words == 0:
        diversity = 0.0
    else:
        diversity = f32(f32(len(set(words_list))) / f32(words))
    total = f32(f32(f32(0.5 * length_score) + f32(0.3 * word_score)) + f32(0.2 * diversity))
    return clamp01_f32(total)


def quality_score_text(content: str) -> str:
    return f"{compute_quality_score(content):.4f}"


def strip_bom(text: str) -> str:
    return text.lstrip("\ufeff")


def split_frontmatter(text: str) -> tuple[dict[str, str], str]:
    text = strip_bom(text)
    if text.startswith("---\n"):
        rest = text[4:]
        end = rest.find("\n---\n")
        if end != -1:
            return parse_simple_yaml(rest[:end]), rest[end + 5:]
        end = rest.find("\n---")
        if end != -1 and not rest[end + 4:].strip():
            return parse_simple_yaml(rest[:end]), ""
    return {}, text


def parse_simple_yaml(yaml: str) -> dict[str, str]:
    out: dict[str, str] = {}
    for line in yaml.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if ":" not in line:
            continue
        k, v = line.split(":", 1)
        key, val = k.strip(), v.strip()
        if len(val) >= 2 and ((val.startswith('"') and val.endswith('"')) or (val.startswith("'") and val.endswith("'"))):
            val = val[1:-1]
        out[key] = val
    return out


def parse_tags(raw: str | None) -> list[str]:
    if raw is None:
        return []
    body = raw.strip().lstrip("[").rstrip("]")
    out = []
    for part in body.split(","):
        t = part.strip().strip('"').strip("'")
        if t:
            out.append(t)
    return out


def parse_hashtag_line(line: str) -> list[str] | None:
    trimmed = line.strip()
    if not trimmed:
        return None
    tags = []
    for token in trimmed.split():
        if not token.startswith("#"):
            return None
        word = token[1:]
        if not word or not all(c.isalnum() or c == "_" for c in word):
            return None
        tags.append(word)
    return tags if tags else None


def parse_hashtag_line_tags(body: str) -> list[str]:
    out: list[str] = []
    seen = set()
    for line in body.splitlines():
        line_tags = parse_hashtag_line(line)
        if line_tags is None:
            continue
        for t in line_tags:
            if t not in seen:
                seen.add(t)
                out.append(t)
    return out


def split_by_words(text: str, max_words: int) -> list[str]:
    words = text.split()
    if len(words) <= max_words:
        return [text.strip()]
    return [" ".join(words[i:i + max_words]) for i in range(0, len(words), max_words)]


def chunk_markdown(body: str) -> list[dict[str, str]]:
    chunks: list[dict[str, str]] = []
    heading = ""
    cur = ""

    def flush() -> None:
        nonlocal heading, cur
        trimmed = cur.strip()
        if trimmed or heading:
            chunks.append({"heading": heading, "body": trimmed})
        cur = ""

    for line in body.splitlines():
        if line.startswith("## ") or line.startswith("### "):
            flush()
            heading = line.lstrip("#").strip()
        else:
            cur += line + "\n"
    flush()
    out = []
    for ch in chunks:
        for piece in split_by_words(ch["body"], MAX_CHUNK_WORDS):
            if piece.strip():
                out.append({"heading": ch["heading"], "body": piece})
    return out


def title_from_path(rel: str) -> str:
    base = rel.rsplit("/", 1)[-1]
    last_dot = base.rfind(".")
    stem = base[:last_dot] if last_dot > 0 else base
    return stem.replace("-", " ").replace("_", " ")


CODE_FILE_NAMES = {"dockerfile", "makefile", "rakefile", "gemfile", "justfile"}
CODE_EXTENSIONS = {
    "astro", "bash", "bat", "c", "cc", "cjs", "clj", "conf", "cpp", "cs",
    "css", "cts", "cxx", "dart", "erl", "ex", "exs", "fish", "go", "gradle",
    "groovy", "h", "hcl", "hpp", "hs", "htm", "html", "ini", "java", "js",
    "json", "jsonc", "jsx", "kt", "kts", "less", "lua", "m", "mjs", "mm",
    "mts", "nix", "php", "pl", "proto", "ps1", "py", "r", "rb", "rs",
    "sass", "scala", "scss", "sh", "sql", "svelte", "swift", "tf", "tfvars",
    "toml", "ts", "tsx", "vue", "xml", "yaml", "yml", "zig", "zsh",
}
GENERIC_FILE_NAMES = {
    "__init__.py", "index.js", "index.md", "index.ts", "index.tsx",
    "lib.rs", "main.go", "main.py", "main.rs", "mod.rs", "readme.md",
}


def blood_file_name(path: str) -> str:
    trimmed = path.rstrip("/")
    if not trimmed:
        return ""
    return trimmed.rsplit("/", 1)[-1]


def file_title(path: str) -> str:
    file = blood_file_name(path)
    if file.lower() in GENERIC_FILE_NAMES:
        trimmed = path.rstrip("/")
        if "/" in trimmed:
            parent = trimmed.rsplit("/", 1)[0]
            parent_name = blood_file_name(parent)
            if parent_name:
                return f"{parent_name}/{file}"
    return file


def is_code_path(path: str) -> bool:
    file = blood_file_name(path).lower()
    if file in CODE_FILE_NAMES:
        return True
    if "." not in file:
        return False
    return file.rsplit(".", 1)[1] in CODE_EXTENSIONS


def doc_frontmatter(text: str) -> str | None:
    text = text.lstrip("\ufeff")
    if text.startswith("---\n"):
        rest = text[4:]
    elif text.startswith("---\r\n"):
        rest = text[5:]
    else:
        return None
    end = rest.find("\n---")
    return rest[:end] if end != -1 else None


def frontmatter_value(text: str, keys: tuple[str, ...]) -> str | None:
    fm = doc_frontmatter(text)
    if fm is None:
        return None
    for line in fm.splitlines():
        if ":" not in line:
            continue
        key, value = line.split(":", 1)
        key = key.strip()
        if not any(key.lower() == k.lower() for k in keys):
            continue
        value = value.strip().strip("\"'").strip()
        if value:
            return value
    return None


def first_h1(text: str) -> str | None:
    body = text
    fm = doc_frontmatter(text)
    if fm is not None:
        at = text.find(fm)
        body = text[at + len(fm):] if at != -1 else text
    fenced = False
    for line in body.splitlines():
        trimmed = line.lstrip()
        if trimmed.startswith("```") or trimmed.startswith("~~~"):
            fenced = not fenced
        elif not fenced and line.startswith("# "):
            heading = line[2:].strip().rstrip("#").strip()
            if heading:
                return heading
    return None


def clean_name(raw: str) -> str:
    spaced = "".join(
        " " if ord(c) <= 31 or 127 <= ord(c) <= 159 else c
        for c in raw
        if not (
            0x200B <= ord(c) <= 0x200F
            or 0x202A <= ord(c) <= 0x202E
            or 0x2066 <= ord(c) <= 0x2069
            or ord(c) == 0xFEFF
        )
    )
    parts = []
    cur: list[str] = []
    for c in spaced:
        if is_rust_whitespace(ord(c)):
            if cur:
                parts.append("".join(cur))
                cur = []
        else:
            cur.append(c)
    if cur:
        parts.append("".join(cur))
    return " ".join(parts)[:120]


def document_title(path: str, text: str) -> str:
    from_text = None
    if not is_code_path(path):
        from_text = frontmatter_value(text, ("title",)) or first_h1(text)
    name = clean_name(from_text or "")
    return name if name else clean_name(file_title(path))


def document_type(path: str, text: str) -> str | None:
    if is_code_path(path):
        return None
    value = frontmatter_value(text, ("type", "class", "category"))
    return clean_name(value) if value is not None else None


def finish_atom(source: str, source_id: str, title: str, content: str,
                tags: list[str], metadata: dict[str, str]) -> dict[str, Any]:
    h = sha256_hex(content)
    meta = dict(metadata)
    meta["content_hash"] = h
    meta[QUALITY_SCORE_KEY] = quality_score_text(content)
    return {
        "id": atom_id(source, source_id, h), "source": source, "source_id": source_id,
        "title": title, "summary": content[:280], "content": content,
        "resolution": None, "tags": list(tags), "metadata": meta,
        "trust_lane": "trusted", "indexed_at": "", "soft_labels": [],
    }


def make_atom(source: str, rel_path: str, heading: str | None, title: str,
              content: str, tags: list[str], chunk_index: int, chunk_count: int,
              fm: dict[str, str]) -> dict[str, Any]:
    if heading is not None and heading:
        source_id = f"{rel_path}#{heading}#c{chunk_index}"
    elif chunk_count > 1:
        source_id = f"{rel_path}#c{chunk_index}"
    else:
        source_id = rel_path
    meta = {
        "rel_path": rel_path,
        "chunk_index": str(chunk_index),
        "chunk_count": str(chunk_count),
    }
    if heading:
        meta["heading"] = heading
    for key in ("supersedes", "related", "depends_on", "references", "links"):
        if key in fm:
            meta[f"fm_{key}"] = fm[key]
    return finish_atom(source, source_id, title, content, tags, meta)


def record_document_metadata(atoms: list[dict[str, Any]], path: str, text: str) -> list[dict[str, Any]]:
    title = document_title(path, text)
    kind = document_type(path, text)
    for atom in atoms:
        atom["metadata"]["doc_title"] = title
        if kind is not None:
            atom["metadata"]["doc_type"] = kind
    return atoms


def atomize_markdown(source: str, rel_path: str, text: str) -> list[dict[str, Any]]:
    fm, body = split_frontmatter(text)
    file_title = fm.get("title") or title_from_path(rel_path)
    tags = parse_tags(fm.get("tags"))
    if not tags:
        tags = parse_hashtag_line_tags(body)
    chunks = chunk_markdown(body)
    if not chunks:
        content = body.strip()
        if not content:
            return []
        atoms = [make_atom(source, rel_path, None, file_title, content, tags, 0, 1, fm)]
        return record_document_metadata(atoms, rel_path, text)
    count = len(chunks)
    out = []
    for idx, chunk in enumerate(chunks):
        h = chunk["heading"]
        title = file_title if not h else f"{file_title} — {h}"
        prefix = f"[{rel_path} > {file_title} > {h}]"
        content = chunk["body"] if not h else f"{prefix}\n{chunk['body']}"
        out.append(make_atom(source, rel_path, h if h else None, title, content, tags, idx, count, fm))
    return record_document_metadata(out, rel_path, text)


def atomize_plain(source: str, rel_path: str, text: str) -> list[dict[str, Any]]:
    content = text.strip()
    if not content:
        return []
    return [finish_atom(source, rel_path, title_from_path(rel_path), content, [], {
        "rel_path": rel_path,
        "doc_title": document_title(rel_path, content),
    })]


# ── JSON / NDJSON dump atomization ──────────────────────────────────────────

def _json_parse_int(s: str) -> int | float:
    if s == "-0":
        return -0.0
    n = int(s)
    if -2**63 <= n <= 2**64 - 1:
        return n
    return float(s)


def _json_parse_float(s: str) -> float:
    return float(s)


def _json_reject_constant(s: str) -> Any:
    raise ValueError(f"invalid JSON constant: {s}")


def _serde_float_text(x: float) -> str:
    if x == 0.0:
        return "-0.0" if math.copysign(1.0, x) < 0 else "0.0"
    text = repr(x)
    if "e" not in text and "E" not in text:
        return text
    mantissa, exponent = text.lower().split("e", 1)
    sign = ""
    if exponent[:1] in ("+", "-"):
        sign = exponent[0]
        exponent = exponent[1:]
    digits = exponent.lstrip("0") or "0"
    return f"{mantissa}e{sign}{digits}"


def _json_compact(value: Any) -> str:
    if value is None:
        return "null"
    if value is True:
        return "true"
    if value is False:
        return "false"
    if isinstance(value, int):
        return str(value)
    if isinstance(value, float):
        return _serde_float_text(value)
    if isinstance(value, str):
        return json.dumps(value, ensure_ascii=False, separators=(",", ":"))
    if isinstance(value, list):
        return "[" + ",".join(_json_compact(item) for item in value) + "]"
    if isinstance(value, dict):
        parts = []
        for key in sorted(value):
            parts.append(json.dumps(key, ensure_ascii=False) + ":" + _json_compact(value[key]))
        return "{" + ",".join(parts) + "}"
    raise TypeError(f"unsupported JSON value: {type(value).__name__}")


def parse_json_like_serde(text: str) -> Any:
    return json.loads(
        text,
        parse_int=_json_parse_int,
        parse_float=_json_parse_float,
        parse_constant=_json_reject_constant,
        object_pairs_hook=lambda pairs: {k: v for k, v in pairs},
    )


def extract_json_tags(obj: dict[str, Any]) -> list[str]:
    if "tags" not in obj:
        return []
    raw = obj["tags"]
    if isinstance(raw, list):
        return [v for v in raw if isinstance(v, str) and v != ""]
    if isinstance(raw, str):
        return [part.strip() for part in raw.split(",") if part.strip()]
    return []


def json_records_to_atoms(source: str, rel_path: str, records: list[dict[str, Any]]) -> list[dict[str, Any]]:
    out: list[dict[str, Any]] = []
    for i, obj in enumerate(records):
        source_id = f"{rel_path}/{i}"
        if "title" in obj:
            title_raw = obj["title"]
        elif "name" in obj:
            title_raw = obj["name"]
        else:
            title_raw = None
        title = title_raw if isinstance(title_raw, str) else title_from_path(rel_path)

        if "content" in obj:
            content_raw = obj["content"]
        elif "body" in obj:
            content_raw = obj["body"]
        elif "text" in obj:
            content_raw = obj["text"]
        else:
            content_raw = None
        content = content_raw if isinstance(content_raw, str) else _json_compact(obj)
        tags = extract_json_tags(obj)

        metadata: dict[str, str] = {}
        for key, val in obj.items():
            if key in ("title", "name", "content", "body", "text", "tags"):
                continue
            if isinstance(val, str):
                metadata[key] = val
        metadata["rel_path"] = rel_path
        metadata["record_index"] = str(i)
        if isinstance(obj.get("id"), str):
            metadata["external_id"] = obj["id"]
        out.append(finish_atom(source, source_id, title, content, tags, metadata))
    return out


def atomize_json(source: str, rel_path: str, text: str) -> list[dict[str, Any]]:
    value = parse_json_like_serde(text)
    if isinstance(value, list):
        if any(not isinstance(item, dict) for item in value):
            raise ValueError("JSON array element is not an object")
        records = value
    elif isinstance(value, dict):
        records = [value]
    else:
        raise ValueError("expected a JSON array or object at top level")
    return json_records_to_atoms(source, rel_path, records)


def atomize_ndjson(source: str, rel_path: str, text: str) -> list[dict[str, Any]]:
    lines = text.split("\n")
    if text.endswith("\n"):
        lines.pop()
    records: list[dict[str, Any]] = []
    for raw in lines:
        line = raw[:-1] if raw.endswith("\r") else raw
        line = line.strip()
        if not line or line.startswith("//"):
            continue
        value = parse_json_like_serde(line)
        if not isinstance(value, dict):
            raise ValueError("NDJSON line is not an object")
        records.append(value)
    return json_records_to_atoms(source, rel_path, records)


# ── Extractive synthesis + who_knows pure layer ─────────────────────────────

def parse_search_result(v: dict[str, Any]) -> dict[str, Any]:
    return {
        "atom": parse_atom(v.get("atom") or {}),
        "score": float(v.get("score", 0.0)),
        "rank": int(v.get("rank", 0)),
        "matched_by": [str(x) for x in (v.get("matched_by") or [])],
    }


def parse_search_results(values: list[dict[str, Any]]) -> list[dict[str, Any]]:
    return [parse_search_result(v) for v in values]


def short_title_hash(title: str) -> str:
    return sha256_hex(title)[:16]


def section_from_title(title: str) -> str | None:
    for sep in (" — ", " - ", " > ", " / "):
        if sep in title:
            rest = title.split(sep, 1)[1].strip()
            if rest:
                return rest
    return None


def excerpt_range_in_content(content: str, excerpt: str) -> tuple[int | None, int | None]:
    if excerpt == "":
        return (None, None)
    idx = content.find(excerpt)
    if idx < 0:
        return (None, None)
    return (idx, idx + len(excerpt))


def citation_from_atom(atom: dict[str, Any], excerpt: str) -> dict[str, Any]:
    meta = atom["metadata"]
    file_path = meta.get("file_path")
    if file_path is None and atom["source"] in ("markdown", "github"):
        file_path = atom["source_id"]
    section = meta.get("section")
    if section is None:
        section = section_from_title(atom["title"])
    start, end = excerpt_range_in_content(atom["content"], excerpt)
    atom_id = "" if atom["source"] == "web" else atom["id"]
    out: dict[str, Any] = {
        "source": atom["source"],
        "source_id": atom["source_id"],
        "title": atom["title"],
        "url": meta.get("source_uri"),
        "excerpt": excerpt,
        "title_hash": short_title_hash(atom["title"]),
    }
    if atom_id != "":
        out["atom_id"] = atom_id
    if file_path is not None:
        out["file_path"] = file_path
    if section is not None:
        out["section"] = section
    if start is not None:
        out["excerpt_start"] = start
    if end is not None:
        out["excerpt_end"] = end
    return out


def citations_from_hits(hits: list[dict[str, Any]]) -> list[dict[str, Any]]:
    out = []
    for hit in hits[:SYNTH_MAX_HITS]:
        atom = hit["atom"]
        if atom["summary"] != "":
            excerpt = atom["summary"][:SYNTH_EXCERPT_CAP]
        else:
            excerpt = atom["content"][:SYNTH_EXCERPT_CAP]
        out.append(citation_from_atom(atom, excerpt))
    return out


def graph_chain_from_hits(hits: list[dict[str, Any]]) -> list[str]:
    out: list[str] = []
    top = hits[:SYNTH_MAX_HITS]
    for hit in top:
        if "multi_hop" in hit["matched_by"]:
            continue
        sid = hit["atom"]["source_id"]
        if sid not in out:
            out.append(sid)
    for hit in top:
        if "multi_hop" not in hit["matched_by"]:
            continue
        sid = hit["atom"]["source_id"]
        if sid not in out:
            out.append(sid)
    return out


def confidence_from_hits(hits: list[dict[str, Any]]) -> float:
    if not hits:
        return 0.0
    mean = sum(h["score"] for h in hits[:5]) / min(len(hits), 5)
    value = max(0.0, min(1.0, mean)) * 0.85 + 0.1
    return max(0.0, min(1.0, value))


def extractive_answer(question: str, hits: list[dict[str, Any]]) -> dict[str, Any]:
    if not hits:
        return {
            "question": question,
            "answer": "No indexed atoms matched. Run `kurultai index` first.",
            "citations": [],
            "sources_used": [],
            "confidence": 0.0,
            "synthesizer": "extractive",
        }
    citations = citations_from_hits(hits)
    body = "\n".join(
        f"- {c['title']} ({c['source']}/{c['source_id']}): {c['excerpt']}"
        for c in citations[:5]
    )
    out: dict[str, Any] = {
        "question": question,
        "answer": "Based on indexed atoms:\n" + body,
        "citations": citations,
        "sources_used": [c["source"] for c in citations],
        "confidence": confidence_from_hits(hits),
        "synthesizer": "extractive",
    }
    chain = graph_chain_from_hits(hits)
    if chain:
        out["graph_chain"] = chain
    return out


def diversify_by_source(hits: list[dict[str, Any]], limit: int) -> list[dict[str, Any]]:
    counts: dict[str, int] = {}
    kept: list[dict[str, Any]] = []
    overflow: list[dict[str, Any]] = []
    for hit in hits:
        source = hit["atom"]["source"]
        n = counts.get(source, 0)
        if n < MAX_HITS_PER_SOURCE:
            counts[source] = n + 1
            kept.append(hit)
            if len(kept) >= limit:
                return kept
        else:
            overflow.append(hit)
    for hit in overflow:
        if len(kept) >= limit:
            break
        kept.append(hit)
    return kept


def diversify_hits_out(hits: list[dict[str, Any]]) -> list[dict[str, Any]]:
    return [
        {
            "id": h["atom"]["id"],
            "source": h["atom"]["source"],
            "source_id": h["atom"]["source_id"],
            "score": h["score"],
            "rank": h["rank"],
            "matched_by": h["matched_by"],
        }
        for h in hits
    ]


def vector_cosine(query: Any, row: Any) -> dict[str, float]:
    if not isinstance(query, list) or not isinstance(row, list):
        raise ValueError("query and row must be number arrays")
    if not query or len(query) != len(row):
        raise ValueError("query and row must be nonempty and equal length")
    qvals: list[float] = []
    rvals: list[float] = []
    for x in query:
        if isinstance(x, bool) or not isinstance(x, (int, float)):
            raise ValueError("query entries must be numbers")
        qvals.append(f32(float(x)))
    for x in row:
        if isinstance(x, bool) or not isinstance(x, (int, float)):
            raise ValueError("row entries must be numbers")
        rvals.append(f32(float(x)))
    if not all(math.isfinite(x) for x in qvals + rvals):
        raise ValueError("vector entries must be finite f32")
    query_energy = sum(x * x for x in qvals)
    row_energy = sum(x * x for x in rvals)
    dot = sum(x * y for x, y in zip(qvals, rvals))
    if (query_energy == 0.0 or row_energy == 0.0
            or not math.isfinite(query_energy) or not math.isfinite(row_energy)):
        raise ValueError("vector norms must be finite and nonzero")
    score = max(-1.0, min(1.0, dot / math.sqrt(query_energy * row_energy)))
    if not math.isfinite(score):
        raise ValueError("score must be finite")
    return {"score": score, "query_energy": query_energy}


def who_knows_from_hits(hits: list[dict[str, Any]]) -> list[dict[str, Any]]:
    out: list[dict[str, Any]] = []
    for hit in hits:
        source = hit["atom"]["source"]
        title = hit["atom"]["title"]
        found = next((i for i, e in enumerate(out) if e["source"] == source), None)
        if found is not None:
            entry = out[found]
            if len(entry["sample_titles"]) < 3 and title not in entry["sample_titles"]:
                entry["sample_titles"].append(title)
            entry["hit_count"] += 1
            continue
        out.append({"source": source, "hit_count": 1, "sample_titles": [title]})
    return out


# ── Markdown context expansion helpers ──────────────────────────────────────

def parse_rust_u32(s: str) -> int | None:
    digits = s[1:] if s.startswith("+") else s
    if not digits or not digits.isascii() or not digits.isdigit():
        return None
    n = int(digits)
    return n if n <= 2**32 - 1 else None


def chunk_coords(atom: dict[str, Any]) -> dict[str, Any] | None:
    meta = atom["metadata"]
    if "rel_path" not in meta or "chunk_index" not in meta:
        return None
    idx = parse_rust_u32(meta["chunk_index"])
    if idx is None:
        return None
    return {"rel_path": meta["rel_path"], "chunk_index": idx}


def hit_excerpt(atom: dict[str, Any]) -> str:
    if atom["summary"].strip():
        return atom["summary"]
    return atom["content"][:DEFAULT_EXCERPT_CAP]


def agent_view_excerpt(summary: str, content: str, excerpt_cap: int) -> str:
    # Rust compares summary BYTE length with the character cap; preserve that quirk.
    cap = max(excerpt_cap, 1)
    summary_bytes = len(summary.encode("utf-8"))
    if summary_bytes >= cap:
        return summary[:cap]
    return summary + content[:cap - summary_bytes]


def neighbor_snippet(atom: dict[str, Any]) -> str:
    raw = atom["summary"] if atom["summary"].strip() else atom["content"]
    return raw[:120]


def merge_budgeted(parts: list[str], cap: int) -> str:
    out = ""
    for i, part in enumerate(parts):
        sep = "" if i == 0 else "\n"
        remaining = max(0, cap - len(out))
        if remaining == 0:
            break
        room = max(0, remaining - len(sep))
        if room == 0:
            break
        out += sep
        out += part[:room]
    return out[:cap]


# ── BloodQL reference parser/planner ─────────────────────────────────────────

def tokenize_bloodql(text: str) -> list[str] | None:
    tokens: list[str] = []
    tok: list[str] = []
    started = False
    in_quote: str | None = None
    escaped = False
    just_closed = False
    for ch in text:
        if escaped:
            tok.append({"n": "\n", "t": "\t", "r": "\r"}.get(ch, ch))
            escaped = False
            started = True
            continue
        if in_quote is not None:
            if ch == "\\":
                escaped = True
                continue
            if ch == in_quote:
                in_quote = None
                just_closed = True
                started = True
                continue
            tok.append(ch)
            started = True
            continue
        if just_closed:
            if ch in " \t\n\r":
                tokens.append("".join(tok))
                tok = []
                started = False
                just_closed = False
                continue
            return None
        if not started and ch in "\"'":
            in_quote = ch
            started = True
            continue
        if ch in " \t\n\r":
            if started:
                tokens.append("".join(tok))
                tok = []
                started = False
            continue
        tok.append(ch)
        started = True
    if in_quote is not None or escaped:
        return None
    if started:
        tokens.append("".join(tok))
    return tokens


def ql_error(code: str, message: str) -> dict[str, Any]:
    return {"ok": False, "error": {"code": code, "message": message}}


def parse_positive_u64(s: str) -> int | None:
    if not s or not s.isdigit():
        return None
    n = int(s)
    if n > 2**64 - 1:
        return None
    return n


def parse_bloodql(text: str) -> dict[str, Any]:
    tokens = tokenize_bloodql(text)
    if tokens is None:
        return ql_error("syntax_error", "unterminated quote, dangling escape, or missing whitespace after quote")
    if not tokens:
        return ql_error("empty_query", "expected an operation")
    op = tokens[0]
    if op not in ("search", "recall", "cite", "who_knows"):
        return ql_error("unknown_op", "op must be search, recall, cite, or who_knows")
    if len(tokens) < 2:
        return ql_error("missing_query", "operation requires a query")
    query = tokens[1]
    if not query.strip():
        return ql_error("empty_query", "query must not be empty")
    project: str | None = None
    limit = 1 if op == "cite" else 10
    trusted_only = True
    tags: list[str] = []
    seen_project = seen_limit = seen_tags = seen_mode = False
    i = 2
    while i < len(tokens):
        key = tokens[i]
        if key == "project":
            if seen_project:
                return ql_error("duplicate_clause", "project specified more than once")
            seen_project = True
            i += 1
            if i >= len(tokens):
                return ql_error("missing_clause_value", "project requires a value")
            val = tokens[i]
            if not val.strip():
                return ql_error("invalid_project", "project must not be empty")
            project = normalize_project(val)
            i += 1
        elif key == "limit":
            if op == "cite":
                return ql_error("unsupported_clause", "limit is not supported for cite")
            if seen_limit:
                return ql_error("duplicate_clause", "limit specified more than once")
            seen_limit = True
            i += 1
            if i >= len(tokens):
                return ql_error("missing_clause_value", "limit requires a value")
            n = parse_positive_u64(tokens[i])
            if n is None:
                return ql_error("invalid_limit", "limit must be an integer")
            if n < 1 or n > 50:
                return ql_error("limit_out_of_range", "limit must be between 1 and 50")
            limit = n
            i += 1
        elif key == "tags":
            if op == "cite":
                return ql_error("unsupported_clause", "tags is not supported for cite")
            if seen_tags:
                return ql_error("duplicate_clause", "tags specified more than once")
            seen_tags = True
            i += 1
            if i >= len(tokens):
                return ql_error("missing_clause_value", "tags requires a comma-separated value")
            for part in tokens[i].split(","):
                t = part.strip()
                if not t:
                    return ql_error("invalid_tags", "tags must not contain empty entries")
                if t not in tags:
                    tags.append(t)
            if not tags:
                return ql_error("invalid_tags", "at least one tag is required")
            i += 1
        elif key in ("trusted", "all"):
            if seen_mode:
                return ql_error("conflicting_mode", "trusted/all may be specified once")
            seen_mode = True
            trusted_only = key == "trusted"
            i += 1
        else:
            return ql_error("unknown_clause", "expected project, limit, tags, trusted, or all")
    return {"ok": True, "plan": {
        "op": op, "query": query, "project": project, "limit": limit,
        "trusted_only": trusted_only, "tags": tags,
    }}


# ── Operation dispatcher ─────────────────────────────────────────────────────

_RUST_WHITESPACE = {
    0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x20, 0x85, 0xA0, 0x1680,
    0x2000, 0x2001, 0x2002, 0x2003, 0x2004, 0x2005, 0x2006, 0x2007,
    0x2008, 0x2009, 0x200A, 0x2028, 0x2029, 0x202F, 0x205F, 0x3000,
}


def _rust_trim(s: str) -> str:
    start = 0
    end = len(s)
    while start < end and ord(s[start]) in _RUST_WHITESPACE:
        start += 1
    while end > start and ord(s[end - 1]) in _RUST_WHITESPACE:
        end -= 1
    return s[start:end]


def _ascii_lower(s: str) -> str:
    return s.translate(str.maketrans("ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz"))


def rust_debug_str(s: str) -> str:
    out = ['"']
    for ch in s:
        if ch == '"':
            out.append('\\"')
        elif ch == "\\":
            out.append("\\\\")
        elif ch == "\n":
            out.append("\\n")
        elif ch == "\r":
            out.append("\\r")
        elif ch == "\t":
            out.append("\\t")
        elif ch == "\0":
            out.append("\\0")
        else:
            out.append(ch)
    out.append('"')
    return "".join(out)


def config_validation_error(cfg: dict[str, Any]) -> str | None:
    storage = str(cfg["storage_path"])
    if _rust_trim(storage) == "":
        return "storage.path must not be empty"
    if int(cfg["embed_dim"]) == 0:
        return "embed.dimension must be > 0"
    model = str(cfg["embed_model"])
    if _rust_trim(model) == "":
        return "embed.model must not be empty"
    backend = cfg.get("embed_backend")
    if backend is not None:
        if _ascii_lower(_rust_trim(str(backend))) != "local":
            return f'embed.backend must be "local", "perplexity", or omitted, got {rust_debug_str(str(backend))}'
    names: set[str] = set()
    for source in cfg["sources"]:
        name = str(source["name"])
        if name in names:
            return f"duplicate source name: {name}"
        names.add(name)
        if bool(source["enabled"]) and str(source["kind"]) == "Markdown":
            extra = source.get("extra") or {}
            root = extra.get("root_path")
            if root is None:
                root = extra.get("vault_path")
            if root is None:
                root = ""
            if _rust_trim(str(root)) == "":
                return f"source '{name}' (markdown) requires root_path"
    return None


def config_validate(cfg: dict[str, Any]) -> dict[str, Any]:
    err = config_validation_error(cfg)
    if err is None:
        return {"ok": True}
    return {"ok": False, "error": f"configuration error: {err}"}


def run(inp: dict[str, Any]) -> dict[str, Any]:
    op = inp["op"]
    if op == "fts_sanitize":
        return {"query": sanitize_fts_query(str(inp["query"]))}
    if op == "gate":
        atom = parse_atom(inp["atom"])
        trusted = [parse_atom(x) for x in inp.get("trusted", [])]
        return gate(atom, trusted)
    if op == "normalize_body":
        return {"normalized": normalize_body(str(inp["content"]))}
    if op == "jaccard":
        return {"score": jaccard(str(inp["a"]), str(inp["b"]))}
    if op == "merge_conflict":
        return {"conflict": has_merge_conflict(parse_atom(inp["a"]), parse_atom(inp["b"]))}
    if op == "bodies_similar":
        return {"similar": bodies_similar(parse_atom(inp["a"]), parse_atom(inp["b"]), float(inp.get("threshold", 0.8)))}
    if op == "survivor":
        a, b = parse_atom(inp["a"]), parse_atom(inp["b"])
        side = survivor_side(a, b)
        return {"side": side, "id": a["id"] if side == 0 else b["id"]}
    if op == "merge_additive":
        return atom_out(merge_additive(parse_atom(inp["survivor"]), parse_atom(inp["loser"])))
    if op == "candidate_limit":
        return {"limit": candidate_limit(int(inp["limit"]))}
    if op == "rrf":
        return {"fused": rrf([{"method": a["method"], "ids": a["ids"]} for a in inp["arms"]], float(inp.get("k", RRF_K)))}
    if op == "soft_label_boost":
        results = [parse_ranked(x) for x in inp["results"]]
        return {"results": [ranked_out(r) for r in apply_soft_label_boost(str(inp["query"]), results)]}
    if op == "quality_boost":
        results = [parse_ranked(x) for x in inp["results"]]
        return {"results": [ranked_out(r) for r in apply_quality_score_boost(results)]}
    if op == "rerank_order":
        results = [parse_ranked(x) for x in inp["results"]]
        return {"results": [ranked_out(r) for r in apply_rerank_order(results, [str(x) for x in inp["order"]])]}
    if op == "quality_score":
        content = str(inp["content"])
        return {"score": compute_quality_score(content), "text": quality_score_text(content)}
    if op == "frontmatter":
        fields, body = split_frontmatter(str(inp["text"]))
        return {"fields": fields, "body": body}
    if op == "parse_tags":
        raw = inp.get("raw")
        return {"tags": parse_tags(raw)}
    if op == "hashtag_tags":
        return {"tags": parse_hashtag_line_tags(str(inp["body"]))}
    if op == "chunk_markdown":
        return {"chunks": chunk_markdown(str(inp["body"]))}
    if op == "atomize_markdown":
        atoms = atomize_markdown(str(inp.get("source", "")), str(inp["rel_path"]), str(inp["text"]))
        return {"atoms": [atom_out(a) for a in atoms]}
    if op == "atomize_plain":
        atoms = atomize_plain(str(inp.get("source", "")), str(inp["rel_path"]), str(inp["text"]))
        return {"atoms": [atom_out(a) for a in atoms]}
    if op == "atomize_json":
        atoms = atomize_json(str(inp.get("source", "")), str(inp["rel_path"]), str(inp["text"]))
        return {"atoms": [atom_out(a) for a in atoms]}
    if op == "atomize_ndjson":
        atoms = atomize_ndjson(str(inp.get("source", "")), str(inp["rel_path"]), str(inp["text"]))
        return {"atoms": [atom_out(a) for a in atoms]}
    if op == "synthesize_extractive":
        hits = parse_search_results(inp["hits"])
        return extractive_answer(str(inp["question"]), hits)
    if op == "graph_chain":
        hits = parse_search_results(inp["hits"])
        return {"graph_chain": graph_chain_from_hits(hits)}
    if op == "who_knows":
        hits = parse_search_results(inp["hits"])
        return {"who_knows": who_knows_from_hits(hits)}
    if op == "diversify_by_source":
        hits = parse_search_results(inp["hits"])
        return {"hits": diversify_hits_out(diversify_by_source(hits, int(inp["limit"])))}
    if op == "normalize_soft_labels":
        labels = parse_soft_labels(inp.get("labels"))
        return {"labels": normalize_soft_labels(labels)}
    if op == "agent_view_excerpt":
        cap = inp.get("excerpt_cap")
        if cap is None:
            cap = DEFAULT_EXCERPT_CAP
        return {"excerpt": agent_view_excerpt(str(inp["summary"]), str(inp["content"]), int(cap))}
    if op == "vector_cosine":
        return vector_cosine(inp["query"], inp["row"])
    if op == "context_chunk_coords":
        atom = parse_atom(inp["atom"])
        return {"coords": chunk_coords(atom)}
    if op == "context_excerpts":
        atom = parse_atom(inp["atom"])
        return {"hit_excerpt": hit_excerpt(atom), "neighbor_snippet": neighbor_snippet(atom)}
    if op == "context_merge":
        return {"merged": merge_budgeted([str(x) for x in inp["parts"]], int(inp["cap"]))}
    if op == "project_normalize":
        return {"project": normalize_project(str(inp["project"]))}
    if op == "resolve_project":
        return {"project": resolve_project(inp.get("explicit"), inp.get("env"))}
    if op == "environment_profile":
        return environment_profile(str(inp["raw"]))
    if op == "redact_secrets":
        return {"redacted": redact_secrets(str(inp["text"]))}
    if op == "config_validate":
        return config_validate(inp["config"])
    if op == "agent_target":
        return agent_target(str(inp["raw"]))
    if op == "init_walkthrough":
        return init_walkthrough(
            str(inp["config_path"]),
            inp.get("docs"),
            [str(x) for x in inp["mcp_paths"]],
            str(inp["agent"]),
            bool(inp["indexed"]),
        )
    if op == "write_policy":
        return write_policy(inp)
    if op == "actor_transport":
        return {"transport": actor_transport(str(inp["actor"]))}
    if op == "tier_classify":
        return {"tier": tier_classify(
            int(inp.get("indexed_at", 0)), int(inp.get("last_accessed_at", 0)), int(inp.get("now", 0)),
            int(inp.get("hot_access_days", 7)), int(inp.get("hot_index_hours", 48)), int(inp.get("cold_days", 180)))}
    if op == "bloodql":
        return parse_bloodql(str(inp["query"]))
    if op == "ping":
        return {"sha256": sha256_hex("abc"), "chars": len("héllo"), "lower": "café"}
    raise ValueError(f"unknown op: {op}")


def main() -> int:
    try:
        inp = json.load(open(sys.argv[1], encoding="utf-8"))
        out = run(inp)
    except Exception as exc:
        print(json.dumps({"error": str(exc)}), file=sys.stderr)
        return 1
    print(json.dumps(out, ensure_ascii=False, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

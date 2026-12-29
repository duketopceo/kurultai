#!/usr/bin/env python3
"""Generate golden fixtures from reference.py (independent Python reference)."""
from __future__ import annotations

import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import reference as ref  # noqa: E402

FIXTURES = HERE.parent / "fixtures"
GOOD = "Kurultai stores knowledge atoms with content hashes, tags, project metadata, trusted lanes, and citation excerpts for agents."


def atom(**kw):
    out = {
        "id": kw.get("id", "id-1"), "source": kw.get("source", "test"),
        "source_id": kw.get("source_id", "src-1"), "title": kw.get("title", "Title"),
        "summary": kw.get("summary", ""), "content": kw.get("content", GOOD),
        "resolution": kw.get("resolution"), "tags": kw.get("tags", ["note"]),
        "metadata": kw.get("metadata", {}), "trust_lane": kw.get("trust_lane", "trusted"),
        "indexed_at": kw.get("indexed_at", "2026-01-01T00:00:00Z"),
    }
    return out


def ranked(rid, score, rank, matched=None, lane="trusted", metadata=None, labels=None):
    return {
        "id": rid, "score": score, "rank": rank, "matched_by": matched or ["fts"],
        "trust_lane": lane, "metadata": metadata or {}, "soft_labels": labels or [],
    }


def search_hit(source, source_id, title, content, score=0.5, summary="", metadata=None, matched=None, rank=1):
    return {
        "atom": atom(
            source=source, source_id=source_id, title=title,
            summary=summary, content=content, metadata=metadata or {},
        ),
        "score": score, "rank": rank, "matched_by": matched or ["fts"],
    }


def config(**kw):
    out = {
        "environment": "dev",
        "sources": [],
        "storage_path": "~/.local/share/kurultai/dev/store.db",
        "embed_model": "openai/text-embedding-3-large",
        "embed_dim": 3072,
        "reranker_model": None,
        "poll_interval_secs": 300,
    }
    out.update(kw)
    return out


def source(name, kind="Markdown", enabled=True, extra=None):
    return {
        "name": name, "kind": kind, "enabled": enabled,
        "poll_interval_secs": 300, "extra": extra or {},
    }


def write_case(name, inp):
    (FIXTURES / f"{name}.input.json").write_text(
        json.dumps(inp, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    out = ref.run(inp)
    (FIXTURES / f"{name}.expected.json").write_text(
        json.dumps(out, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def main():
    FIXTURES.mkdir(parents=True, exist_ok=True)
    for pattern in ("*.input.json", "*.input.txt", "*.expected.json"):
        for f in FIXTURES.glob(pattern):
            if f.is_file():
                f.unlink()

    write_case("01-fts-sanitize", {
        "op": "fts_sanitize",
        "query": '  "Kurultai" v1.2.3 the AND foo_bar foo-bar -- ??? café 2026 database\u3000migration kube\u00a0rollout vtab\u000bcase  ',
    })

    write_case("02-gate-untagged", {"op": "gate", "atom": atom(tags=["   "]), "trusted": []})
    write_case("03-gate-duplicate", {
        "op": "gate", "atom": atom(id="incoming-1", content=GOOD),
        "trusted": [atom(id="existing-1", content=GOOD)],
    })
    write_case("04-gate-too-short", {"op": "gate", "atom": atom(content="Short but valid tag."), "trusted": []})
    write_case("05-gate-boilerplate", {
        "op": "gate",
        "atom": atom(content="This note contains Lorem ipsum filler plus enough additional words for the minimum length requirement."),
        "trusted": [],
    })
    write_case("06-gate-low-diversity", {
        "op": "gate", "atom": atom(content=("alpha " * 20).strip()), "trusted": [],
    })
    write_case("07-gate-trusted", {"op": "gate", "atom": atom(), "trusted": [atom(id="other", content="different " * 20)]})

    write_case("08-normalize-body", {
        "op": "normalize_body", "content": "  Hello, CAFÉ!!\tKurultai_v1.2 — 2026\n\nÇa va?  ",
    })
    write_case("09-jaccard", {"op": "jaccard", "a": "alpha beta alpha gamma", "b": "gamma delta beta"})
    write_case("10-jaccard-empty", {"op": "jaccard", "a": "   ", "b": ""})
    write_case("11-merge-conflict-case", {
        "op": "merge_conflict", "a": atom(title="Kurultai Plan", summary="", resolution=None),
        "b": atom(title="kurultai plan", summary="", resolution=None),
    })
    write_case("12-merge-conflict-resolution", {
        "op": "merge_conflict", "a": atom(title="Title", resolution="Use SQLite"),
        "b": atom(title="Title", resolution="Use Postgres"),
    })
    write_case("13-bodies-similar-normalized", {
        "op": "bodies_similar", "a": atom(content="Hello, world! Café"),
        "b": atom(content="hello world café"), "threshold": 0.9,
    })
    write_case("14-bodies-similar-hash", {
        "op": "bodies_similar", "a": atom(content="A+B"), "b": atom(content="A+B"), "threshold": 1.1,
    })
    write_case("15-survivor-trust", {
        "op": "survivor", "a": atom(id="q", trust_lane="quarantine", indexed_at="2020-01-01"),
        "b": atom(id="t", trust_lane="trusted", indexed_at="2027-01-01"),
    })
    write_case("15b-survivor-time", {
        "op": "survivor", "a": atom(id="z", indexed_at="2026-01-01T00:00:00Z"),
        "b": atom(id="a", indexed_at="2026-01-02T00:00:00Z"),
    })
    write_case("15c-survivor-id", {
        "op": "survivor", "a": atom(id="b", indexed_at="2026-01-01T00:00:00Z"),
        "b": atom(id="a", indexed_at="2026-01-01T00:00:00Z"),
    })
    write_case("16-merge-additive", {
        "op": "merge_additive",
        "survivor": atom(id="s", tags=["a", "b"], metadata={"rel_path": "a.md", "x": "1"}, resolution=None),
        "loser": atom(id="l", tags=["b", "c", "a"], metadata={"x": "2", "y": "3"}, resolution="Chosen"),
    })
    write_case("17-candidate-limit", {"op": "candidate_limit", "limit": 10})
    write_case("17b-candidate-limit-min", {"op": "candidate_limit", "limit": 1})
    write_case("17c-candidate-limit-max", {"op": "candidate_limit", "limit": 30})
    write_case("17d-candidate-limit-overflow", {"op": "candidate_limit", "limit": 18446744073709551615})

    write_case("18-rrf", {
        "op": "rrf",
        "arms": [
            {"method": "fts", "ids": ["a", "b", "c"]},
            {"method": "vector", "ids": ["c", "a", "d"]},
        ],
    })
    write_case("18b-rrf-duplicate-tie", {
        "op": "rrf",
        "arms": [
            {"method": "fts", "ids": ["dup", "dup", "z"]},
            {"method": "vector", "ids": ["z"]},
        ],
    })
    write_case("20-soft-label-boost", {
        "op": "soft_label_boost", "query": "Kurultai deployment notes",
        "results": [
            ranked("r2", 0.8, 0, ["fts"], labels=[{"label_id": 1, "name": "Kurultai", "score": 0.4, "aliases": ["deploy"]}]),
            ranked("r1", 0.9, 1, ["vector"], labels=[{"label_id": 2, "name": "Unrelated", "score": 0.9, "aliases": []}]),
            ranked("r3", 0.7, 2, ["fts"]),
        ],
    })
    write_case("21-quality-boost", {
        "op": "quality_boost",
        "results": [
            ranked("a", 0.5, 0, ["fts"], metadata={"quality_score": "0.8"}),
            ranked("b", 0.55, 1, ["fts"], metadata={"quality_score": "0.0"}),
            ranked("c", 0.6, 2, ["fts"], lane="quarantine", metadata={"quality_score": "1.0"}),
            ranked("d", 0.4, 3, ["fts"], metadata={"quality_score": "not-a-number"}),
            ranked("e", 0.2, 4, ["fts"], metadata={"quality_score": "5"}),
            ranked("f", 0.6, 5, ["fts"], metadata={"quality_score": "1"}),
        ],
    })
    write_case("22-rerank-order", {
        "op": "rerank_order",
        "results": [
            ranked("a", 0.2, 2, ["fts"]),
            ranked("b", 0.9, 0, ["fts"]),
            ranked("c", 0.5, 1, ["vector"]),
            ranked("b", 0.1, 3, ["vector"]),
        ],
        "order": ["c", "missing", "c", "a"],
    })
    write_case("23-quality-score", {"op": "quality_score", "content": GOOD})
    write_case("23b-quality-score-empty", {"op": "quality_score", "content": "   \n\t"})
    write_case("23c-quality-score-punct", {"op": "quality_score", "content": "!!!"})
    write_case("23d-quality-score-long", {"op": "quality_score", "content": " ".join(f"word{i}" for i in range(120))})

    write_case("24-frontmatter", {
        "op": "frontmatter",
        "text": "\ufeff---\ntitle: \"My Note\"\ntags: [a, \"b\"]\n# comment\nempty:\n---\n# Body\n",
    })
    write_case("24a-frontmatter-double-bom", {
        "op": "frontmatter", "text": "\ufeff\ufeff---\ntitle: Bom\n---\nBody\n",
    })
    write_case("24b-frontmatter-unclosed", {
        "op": "frontmatter", "text": "---\ntitle: X\nbody without closing delimiter\n",
    })
    write_case("24c-frontmatter-empty-body", {
        "op": "frontmatter", "text": "---\ntitle: X\n---",
    })
    write_case("25-parse-tags", {
        "op": "parse_tags", "raw": " [ \"alpha\", 'beta', , gamma, \"\" ] ",
    })
    write_case("25b-parse-tags-none", {"op": "parse_tags", "raw": None})
    write_case("26-hashtag-tags", {
        "op": "hashtag_tags",
        "body": "# Heading\n#alpha #beta\n#gamma\nnot a tag\n#bad-tag\n#good_1 #alpha\n#\n",
    })
    write_case("27-chunk-markdown", {
        "op": "chunk_markdown",
        "body": "intro line\n## Section One\nline a\n### Sub\nline b\n## Empty\n## Two\nline c\n## Long\n",
    })
    write_case("27b-chunk-markdown-split", {
        "op": "chunk_markdown",
        "body": "## Long\n" + " ".join(f"w{i}" for i in range(405)) + "\n",
    })
    write_case("28-atomize-markdown", {
        "op": "atomize_markdown", "source": "notes", "rel_path": "notes/file.md",
        "text": "---\ntitle: My Note\ntags: [alpha, beta]\ntype: Runbook\nsupersedes: old-note\nrelated: [a, b]\n---\n## Intro\nHello #ignored world.\n## Details\nMore text #beta\n",
    })
    write_case("28b-atomize-markdown-fallback", {
        "op": "atomize_markdown", "source": "notes", "rel_path": "dir/my-note_v1.md",
        "text": "Plain body paragraph with #tag_one and #tag_two.\n",
    })
    write_case("28c-atomize-markdown-empty", {
        "op": "atomize_markdown", "source": "notes", "rel_path": "empty.md", "text": "---\ntitle: X\n---\n",
    })
    write_case("28d-atomize-markdown-code-path", {
        "op": "atomize_markdown", "source": "notes", "rel_path": "src/lib.rs",
        "text": "---\ntitle: Ignored\ntype: code\n---\n# Ignored H1\npub fn x() {}\n",
    })
    write_case("28e-atomize-markdown-h1-title", {
        "op": "atomize_markdown", "source": "notes", "rel_path": "dir/index.md",
        "text": "---\n# yaml comment\ncategory: Guide\n---\n# Real H1\nBody text.\n",
    })
    write_case("29-atomize-plain", {
        "op": "atomize_plain", "source": "notes", "rel_path": "dir/alpha-note.md",
        "text": "\n  Plain text line one.\nLine two.  \n",
    })
    write_case("29b-atomize-plain-empty", {
        "op": "atomize_plain", "source": "notes", "rel_path": "empty.txt", "text": " \n ",
    })
    write_case("56-json-array-basic", {
        "op": "atomize_json", "source": "notes", "rel_path": "dumps/records.json",
        "text": '[{"title":"First","content":"Alpha body","tags":["ops",""],"project":"alpha","n":1,"id":"a-1"},{"name":"Second","body":"Beta body","tags":" x, y ,, ","project":"beta"}]',
    })
    write_case("56b-json-single-object-fallback", {
        "op": "atomize_json", "source": "notes", "rel_path": "dumps/fallback.json",
        "text": '{"z":1,"a":1e2,"neg":-0,"small":1e-6,"tiny":1e-7,"frac":1.50,"uni":"café","ctrl":"line\\nnext","id":"ext-1","meta":"v","tags":["ops",2,"","deploy"],"nested":{"b":2,"a":[1.0,-0.0,true,null]}}',
    })
    write_case("56c-json-array-title-precedence", {
        "op": "atomize_json", "source": "notes", "rel_path": "dumps/precedence.json",
        "text": '[{"title":7,"name":"Name","content":false,"body":"Body","text":"Text","tags":" a, ,b ","id":"x","k":"v","n":9},{"name":"OnlyName","text":"T","tags":["solo",null,3]},{"title":"Named","content":"C","tags":42}]',
    })
    write_case("56d-json-empty-array", {
        "op": "atomize_json", "source": "notes", "rel_path": "dumps/empty.json", "text": "[]",
    })
    write_case("56e-ndjson-mixed", {
        "op": "atomize_ndjson", "source": "notes", "rel_path": "dumps/log.ndjson",
        "text": '// header\r\n{"title":"One","text":"First","tags":"x,y"}\r\n\r\n  // indented\n{"name":"Two","body":"Second","tags":["a","","b"],"id":"rec2"}\n\n{"content":"Third","meta":"m"}\n',
    })
    write_case("56f-ndjson-empty", {
        "op": "atomize_ndjson", "source": "notes", "rel_path": "dumps/empty.ndjson",
        "text": "// comment only\n\n   \n",
    })
    write_case("56g-json-duplicate-keys", {
        "op": "atomize_json", "source": "notes", "rel_path": "dumps/dupe.json",
        "text": '{"note":"body","dup":"first","z":1,"dup":"second","nested":{"b":1,"a":2,"b":3},"tags":"t1,t2"}',
    })
    write_case("57-synthesize-empty", {
        "op": "synthesize_extractive", "question": "What does the brain know?", "hits": [],
    })
    write_case("57b-synthesize-excerpts", {
        "op": "synthesize_extractive",
        "question": "How do rollbacks work?",
        "hits": [
            search_hit(
                "markdown", "docs/runbook.md", "Deploy Guide — Database migration",
                "Intro café 🚀 then rollback steps and more.", score=0.8,
                metadata={"source_uri": "https://example.test/runbook", "file_path": "/vault/runbook.md", "section": "Migrations"},
                matched=["fts", "vector"],
            ),
            search_hit(
                "github", "duketopceo/kurultai#12", "Issue - Rollback plan",
                "Different body without the summary text.", score=0.2,
                summary="Summary: café rollback steps.", matched=["fts"],
            ),
            search_hit(
                "notes", "note-7", "Design / Caching > Edge",
                "prefix text without the spaced summary", score=1.2,
                summary="  spaced summary kept as-is  ",
                metadata={"file_path": "", "source_uri": ""}, matched=["fts"],
            ),
            search_hit(
                "web", "w-1", "Alpha - Beta — Gamma",
                "Prefix with accents éé and target text.", score=0.5,
                matched=["fts"],
            ),
        ],
    })
    long_hits = [
        search_hit(
            "notes", "note-shared", "Long summary",
            "body zero without summary phrase", score=0.1,
            summary="é" * 405, matched=["fts", "vector"],
        ),
        search_hit(
            "notes", "note-one", "Long content",
            "🚀" * 450, score=0.2, matched=["fts"],
        ),
        search_hit(
            "github", "note-two", "Substring summary",
            "prefix café short summary 2 suffix", score=0.3,
            summary="short summary 2",
            metadata={"source_uri": "https://example.test/2"}, matched=["fts", "multi_hop"],
        ),
        search_hit(
            "notes", "note-shared", "Duplicate shared",
            "third content and it is not a substring issue", score=0.4,
            matched=["fts"],
        ),
        search_hit(
            "web", "note-four", "Multi hop four",
            "fourth content body", score=0.5,
            matched=["multi_hop"],
        ),
    ]
    for i in range(5, 10):
        long_hits.append(search_hit(
            "notes" if i % 3 == 0 else ("github" if i % 3 == 1 else "web"),
            f"note-{i}", f"Note {i}", f"body content for hit {i}", score=0.99,
            matched=["fts"],
        ))
    write_case("57c-synthesize-caps", {
        "op": "synthesize_extractive", "question": "Show all capped citations", "hits": long_hits,
    })
    write_case("57d-who-knows", {
        "op": "who_knows",
        "hits": [
            search_hit("github", "gh-1", "Alpha", "a"),
            search_hit("markdown", "md-1", "Doc One", "b"),
            search_hit("github", "gh-2", "Alpha", "c"),
            search_hit("github", "gh-3", "Beta", "d"),
            search_hit("markdown", "md-2", "Doc Two", "e"),
            search_hit("github", "gh-4", "Gamma", "f"),
            search_hit("github", "gh-5", "Delta", "g"),
            search_hit("github", "gh-6", "Epsilon", "h"),
            search_hit("notes", "n-1", "Solo", "i"),
            search_hit("github", "gh-7", "Beta", "j"),
        ],
    })
    write_case("57e-who-knows-empty", {"op": "who_knows", "hits": []})
    graph_hits = [
        search_hit("notes", "s1", "G0", "c0", matched=["fts"]),
        search_hit("notes", "s2", "G1", "c1", matched=["multi_hop"]),
        search_hit("notes", "s1", "G2", "c2", matched=["fts"]),
        search_hit("notes", "s3", "G3", "c3", matched=["fts", "multi_hop"]),
        search_hit("notes", "s4", "G4", "c4", matched=["fts"]),
        search_hit("notes", "s2", "G5", "c5", matched=["multi_hop"]),
        search_hit("notes", "s5", "G6", "c6", matched=["fts"]),
        search_hit("notes", "s6", "G7", "c7", matched=["multi_hop"]),
        search_hit("notes", "s7", "G8", "c8", matched=["fts"]),
        search_hit("notes", "s8", "G9", "c9", matched=["multi_hop"]),
    ]
    write_case("57f-graph-chain", {"op": "graph_chain", "hits": graph_hits})
    write_case("57g-synthesize-empty-fields", {
        "op": "synthesize_extractive",
        "question": "Anything?",
        "hits": [search_hit("markdown", "docs/empty.md", "", "", score=5.0, summary="", metadata={})],
    })

    write_case("58-context-coords", {
        "op": "context_chunk_coords",
        "atom": atom(metadata={"rel_path": "docs/guide.md", "chunk_index": "+3"}),
    })
    write_case("58b-context-coords-bad-index", {
        "op": "context_chunk_coords",
        "atom": atom(metadata={"rel_path": "docs/guide.md", "chunk_index": "-1"}),
    })
    write_case("58c-context-coords-missing-rel", {
        "op": "context_chunk_coords",
        "atom": atom(metadata={"chunk_index": "2"}),
    })
    write_case("59-context-excerpts-summary", {
        "op": "context_excerpts",
        "atom": atom(summary="Start " + ("é" * 410) + " end", content="body fallback"),
    })
    write_case("59b-context-excerpts-fallback", {
        "op": "context_excerpts",
        "atom": atom(summary=" \t\n ", content=("é" * 210) + ("🚀" * 210)),
    })
    write_case("59c-context-excerpts-empty", {
        "op": "context_excerpts",
        "atom": atom(summary="", content=""),
    })
    write_case("60-context-merge-budget", {
        "op": "context_merge", "parts": ["HIT", "é-prev", "nextlong"], "cap": 15,
    })
    write_case("60b-context-merge-newline-cap", {
        "op": "context_merge", "parts": ["abc", "def"], "cap": 4,
    })
    write_case("60c-context-merge-empty-part", {
        "op": "context_merge", "parts": ["", "abc", "def"], "cap": 5,
    })
    write_case("60d-context-merge-zero-cap", {
        "op": "context_merge", "parts": ["abc", "def"], "cap": 0,
    })
    write_case("60e-context-merge-one-char", {
        "op": "context_merge", "parts": ["🚀x", "y"], "cap": 1,
    })

    pond_hits = [search_hit("pond", f"p{i}", f"Pond {i}", f"body {i}", score=0.9 - i * 0.1, rank=i + 1) for i in range(8)]
    pond_hits.insert(3, search_hit("notes", "n1", "Note 1", "note body", score=0.5, rank=9))
    write_case("61-diversify-cap-source", {
        "op": "diversify_by_source", "hits": pond_hits, "limit": 5,
    })
    write_case("61b-diversify-all-same-source", {
        "op": "diversify_by_source",
        "hits": [search_hit("pond", f"s{i}", f"Same {i}", f"body {i}") for i in range(6)],
        "limit": 5,
    })
    write_case("61c-diversify-limit-zero", {
        "op": "diversify_by_source",
        "hits": [
            search_hit("pond", "z0", "Zero Pond", "zero body"),
            search_hit("notes", "z1", "Zero Note", "zero note"),
        ],
        "limit": 0,
    })
    write_case("61d-diversify-empty", {"op": "diversify_by_source", "hits": [], "limit": 3})
    write_case("61e-diversify-limit-one", {
        "op": "diversify_by_source",
        "hits": [
            search_hit("pond", "o0", "One Pond", "one body"),
            search_hit("pond", "o1", "Two Pond", "two body"),
            search_hit("notes", "o2", "One Note", "one note"),
        ],
        "limit": 1,
    })
    write_case("61f-diversify-overflow-order", {
        "op": "diversify_by_source",
        "hits": [
            search_hit("alpha", "a0", "Alpha 0", "body", score=0.9, rank=1, matched=["fts"]),
            search_hit("beta", "b0", "Beta 0", "body", score=0.8, rank=2, matched=["fts"]),
            search_hit("alpha", "a1", "Alpha 1", "body", score=0.7, rank=3, matched=["vec"]),
            search_hit("beta", "b1", "Beta 1", "body", score=0.6, rank=4, matched=["fts", "multi_hop"]),
            search_hit("alpha", "a2", "Alpha 2", "body", score=0.5, rank=5, matched=["fts"]),
            search_hit("beta", "b2", "Beta 2", "body", score=0.4, rank=6, matched=["fts"]),
            search_hit("alpha", "a3", "Alpha 3", "body", score=0.3, rank=7, matched=["fts"]),
            search_hit("gamma", "c0", "Gamma 0", "body", score=0.2, rank=8, matched=["fts"]),
        ],
        "limit": 8,
    })
    write_case("61g-diversify-case-unicode", {
        "op": "diversify_by_source",
        "hits": [
            search_hit("Pond", "p0", "Cap P0", "body"),
            search_hit("pond", "q0", "Low Q0", "body"),
            search_hit("Pond", "p1", "Cap P1", "body"),
            search_hit("Pond", "p2", "Cap P2", "body"),
            search_hit("Pond", "p3", "Cap P3", "body"),
            search_hit("pond", "q1", "Low Q1", "body"),
            search_hit("pond", "q2", "Low Q2", "body"),
            search_hit("pond", "q3", "Low Q3", "body"),
            search_hit("naïve", "u0", "Unicode U0", "body"),
        ],
        "limit": 10,
    })

    write_case("62-vector-cosine-orthogonal", {
        "op": "vector_cosine", "query": [1, 0, 0], "row": [0, 1, 0],
    })
    write_case("62b-vector-cosine-identical", {
        "op": "vector_cosine", "query": [3, 4], "row": [3, 4],
    })
    write_case("62c-vector-cosine-opposite", {
        "op": "vector_cosine", "query": [1, 2, 3], "row": [-1, -2, -3],
    })
    write_case("62d-vector-cosine-mixed", {
        "op": "vector_cosine", "query": [4, 3], "row": [3, 4],
    })
    write_case("62e-vector-cosine-simd-tail", {
        "op": "vector_cosine",
        "query": list(range(1, 18)),
        "row": list(range(17, 0, -1)),
    })

    write_case("63-normalize-soft-labels", {
        "op": "normalize_soft_labels",
        "labels": [
            {"label_id": 7, "name": "  infra\t", "score": 1.5, "aliases": ["ops", "sre"]},
            {"label_id": 8, "name": " low ", "score": -0.25, "aliases": []},
            {"label_id": 9, "name": "mid", "score": 0.333333333333, "aliases": ["core"]},
            {"label_id": 10, "name": "\nhigh\r", "score": 0.99999999, "aliases": []},
        ],
    })
    write_case("63b-normalize-soft-labels-empty-names", {
        "op": "normalize_soft_labels",
        "labels": [
            {"label_id": 1, "name": "", "score": 0.5, "aliases": []},
            {"label_id": 2, "name": "   ", "score": 0.5, "aliases": ["kept"]},
            {"label_id": 3, "name": "\t\n", "score": 0.5, "aliases": []},
            {"label_id": 4, "name": " kept ", "score": 0.5, "aliases": []},
        ],
    })
    write_case("63c-normalize-soft-labels-cap-before-filter", {
        "op": "normalize_soft_labels",
        "labels": [
            {"label_id": i, "name": "   " if i < 2 else f"label-{i}", "score": 0.5,
             "aliases": [] if i % 3 else [f"a{i}"]}
            for i in range(17)
        ],
    })
    write_case("63d-normalize-soft-labels-boundaries", {
        "op": "normalize_soft_labels",
        "labels": [
            {"label_id": 0, "name": "zero", "score": 0.0, "aliases": []},
            {"label_id": 1, "name": "one", "score": 1.0, "aliases": []},
            {"label_id": 2, "name": "below", "score": -0.0001, "aliases": []},
            {"label_id": 3, "name": "above", "score": 1.0001, "aliases": ["x"]},
            {"label_id": 4, "name": "f32-round", "score": 0.123456789, "aliases": ["a", "b"]},
        ],
    })
    write_case("63e-normalize-soft-labels-empty", {
        "op": "normalize_soft_labels",
        "labels": [],
    })

    write_case("64-agent-view-excerpt-basic", {
        "op": "agent_view_excerpt", "summary": "short", "content": "body", "excerpt_cap": 50,
    })
    write_case("64b-agent-view-excerpt-summary-exceeds-cap", {
        "op": "agent_view_excerpt", "summary": "abcdef", "content": "xyz", "excerpt_cap": 4,
    })
    write_case("64c-agent-view-excerpt-summary-equal-cap", {
        "op": "agent_view_excerpt", "summary": "abcd", "content": "xyz", "excerpt_cap": 4,
    })
    write_case("64d-agent-view-excerpt-cap-zero", {
        "op": "agent_view_excerpt", "summary": "", "content": "hello", "excerpt_cap": 0,
    })
    write_case("64e-agent-view-excerpt-unicode-summary-bytes", {
        "op": "agent_view_excerpt", "summary": "é", "content": "abc", "excerpt_cap": 3,
    })
    write_case("64f-agent-view-excerpt-unicode-summary-cap", {
        "op": "agent_view_excerpt", "summary": "éé", "content": "xyz", "excerpt_cap": 3,
    })
    write_case("64g-agent-view-excerpt-content-unicode", {
        "op": "agent_view_excerpt", "summary": "hi", "content": "🚀éxyz", "excerpt_cap": 6,
    })
    write_case("64h-agent-view-excerpt-default-cap", {
        "op": "agent_view_excerpt", "summary": "Sum", "content": "x" * 500,
    })
    write_case("64i-agent-view-excerpt-empty", {
        "op": "agent_view_excerpt", "summary": "", "content": "", "excerpt_cap": 10,
    })
    for name, raw in [
        ("65-environment-dev", "dev"),
        ("65b-environment-development-alias", "development"),
        ("65c-environment-local-mixed-case", "LoCaL"),
        ("65d-environment-staging-upper", "STAGING"),
        ("65e-environment-stage-alias", "Stage"),
        ("65f-environment-stg-alias", "stg"),
        ("65g-environment-prod", "prod"),
        ("65h-environment-production-alias", "Production"),
        ("65i-environment-invalid", "QA"),
        ("65j-environment-invalid-empty", ""),
        ("65k-environment-invalid-non-ascii", "Stäging"),
    ]:
        write_case(name, {"op": "environment_profile", "raw": raw})
    for name, text in [
        ("66-redact-bearer-basic", "Authorization: Bearer FAKE_TOKEN_FOR_UNIT_TEST_ONLY"),
        ("66b-redact-bearer-empty-token", "Bearer "),
        ("66c-redact-bearer-immediate-space", "Bearer  next token"),
        ("66d-redact-bearer-unicode-whitespace", "Bearer abc\u00a0tail"),
        ("66e-redact-bearer-unicode-token", "Bearer sécret tail"),
        ("66f-redact-bearer-only-first", "Bearer a Bearer b"),
        ("66g-redact-sk-short", "sk-abcd"),
        ("66h-redact-sk-threshold", "sk-abcde tail"),
        ("66i-redact-sk-live", "key sk_live_abcde12345 tail"),
        ("66j-redact-sk-test", "sk_test_abcde12345"),
        ("66k-redact-prefix-order", "sk-abcde sk_live_abcdefgh"),
        ("66l-redact-unicode-before-sk", "é sk-abcde"),
    ]:
        write_case(name, {"op": "redact_secrets", "text": text})

    write_case("67-config-valid-empty-sources", {"op": "config_validate", "config": config()})
    write_case("67b-config-valid-none-backend", {
        "op": "config_validate", "config": config(embed_backend=None),
    })
    write_case("67c-config-valid-local-backend", {
        "op": "config_validate", "config": config(embed_backend="local"),
    })
    write_case("67d-config-valid-backend-padded-uppercase", {
        "op": "config_validate", "config": config(embed_backend=" LOCAL "),
    })
    write_case("67e-config-valid-markdown-root", {
        "op": "config_validate",
        "config": config(sources=[source("notes", extra={"root_path": "/tmp/notes"})]),
    })
    write_case("67f-config-valid-markdown-vault-fallback", {
        "op": "config_validate",
        "config": config(sources=[source("notes", extra={"vault_path": "/tmp/vault"})]),
    })
    write_case("67g-config-valid-markdown-disabled-missing-root", {
        "op": "config_validate",
        "config": config(sources=[source("notes", enabled=False)]),
    })
    write_case("67h-config-valid-nonmarkdown-missing-root", {
        "op": "config_validate",
        "config": config(sources=[source("gh", kind="GitHub", extra={})]),
    })
    write_case("67i-config-valid-case-sensitive-names", {
        "op": "config_validate",
        "config": config(sources=[
            source("Notes", extra={"root_path": "/tmp/a"}),
            source("notes", extra={"root_path": "/tmp/b"}),
        ]),
    })
    write_case("67j-config-invalid-storage-whitespace", {
        "op": "config_validate", "config": config(storage_path="   "),
    })
    write_case("67k-config-invalid-embed-dim-zero", {
        "op": "config_validate", "config": config(embed_dim=0),
    })
    write_case("67l-config-invalid-embed-model-whitespace", {
        "op": "config_validate", "config": config(embed_model="  "),
    })
    write_case("67m-config-invalid-backend", {
        "op": "config_validate", "config": config(embed_backend="openai"),
    })
    write_case("67n-config-invalid-backend-debug-escape", {
        "op": "config_validate",
        "config": config(embed_backend='not "local"\nwith\\slash\tok'),
    })
    write_case("67o-config-invalid-duplicate-source", {
        "op": "config_validate",
        "config": config(sources=[
            source("notes", extra={"root_path": "/tmp/a"}),
            source("notes", kind="GitHub"),
        ]),
    })
    write_case("67p-config-invalid-duplicate-before-root", {
        "op": "config_validate",
        "config": config(sources=[
            source("notes", kind="GitHub"),
            source("notes"),
        ]),
    })
    write_case("67q-config-invalid-markdown-root-missing", {
        "op": "config_validate",
        "config": config(sources=[source("notes")]),
    })
    write_case("67r-config-invalid-markdown-root-whitespace", {
        "op": "config_validate",
        "config": config(sources=[source("notes", extra={"root_path": "   "})]),
    })
    write_case("67s-config-invalid-markdown-root-present-empty", {
        "op": "config_validate",
        "config": config(sources=[
            source("notes", extra={"root_path": "", "vault_path": "/tmp/vault"}),
        ]),
    })
    write_case("67t-config-invalid-storage-precedence", {
        "op": "config_validate",
        "config": config(storage_path="", embed_dim=0, embed_model="", embed_backend="bad"),
    })
    write_case("67u-config-valid-backend-unicode-whitespace", {
        "op": "config_validate", "config": config(embed_backend="\u00a0LOCAL\u00a0"),
    })
    write_case("67v-config-invalid-storage-unicode-whitespace", {
        "op": "config_validate", "config": config(storage_path="\u00a0"),
    })
    write_case("67w-config-invalid-embed-model-unicode-whitespace", {
        "op": "config_validate", "config": config(embed_model="\u00a0"),
    })
    write_case("67x-config-invalid-markdown-root-unicode-whitespace", {
        "op": "config_validate",
        "config": config(sources=[source("notes", extra={"root_path": "\u00a0"})]),
    })

    write_case("68-agent-target-cursor", {"op": "agent_target", "raw": "Cursor"})
    write_case("68b-agent-target-claude", {"op": "agent_target", "raw": "claude"})
    write_case("68c-agent-target-codex", {"op": "agent_target", "raw": "CODEX"})
    write_case("68d-agent-target-hermes", {"op": "agent_target", "raw": "Hermes"})
    write_case("68e-agent-target-all", {"op": "agent_target", "raw": "ALL"})
    write_case("68f-agent-target-none", {"op": "agent_target", "raw": "none"})
    write_case("68g-agent-target-invalid", {"op": "agent_target", "raw": "Bogus"})
    write_case("68h-agent-target-invalid-whitespace", {"op": "agent_target", "raw": "  Claude "})
    write_case("68i-agent-target-invalid-nonascii", {"op": "agent_target", "raw": "CLAUDEé"})
    write_case("68j-agent-target-empty", {"op": "agent_target", "raw": ""})

    write_case("69-init-walkthrough-basic", {
        "op": "init_walkthrough",
        "config_path": "/tmp/kurultai/config.toml",
        "docs": None,
        "mcp_paths": [],
        "agent": "none",
        "indexed": False,
    })
    write_case("69b-init-walkthrough-docs-starter", {
        "op": "init_walkthrough",
        "config_path": "/Users/test/My Config/config.toml",
        "docs": {"dir": "/Users/test/Documents/kurultai", "starter_written": True},
        "mcp_paths": ["/Users/test/.cursor/mcp.json", "/Users/test/.claude.json"],
        "agent": "ALL",
        "indexed": True,
    })
    write_case("69c-init-walkthrough-docs-existing-multi", {
        "op": "init_walkthrough",
        "config_path": "/tmp/config.toml",
        "docs": {"dir": "/tmp/docs", "starter_written": False},
        "mcp_paths": ["/tmp/a/mcp.json", "/tmp/b/mcp.json"],
        "agent": "claude",
        "indexed": False,
    })
    write_case("69d-init-walkthrough-docs-existing-skip", {
        "op": "init_walkthrough",
        "config_path": "/tmp/config.toml",
        "docs": {"dir": "/tmp/docs", "starter_written": False},
        "mcp_paths": ["/tmp/should-be-ignored.json"],
        "agent": "NoNe",
        "indexed": True,
    })
    write_case("69e-init-walkthrough-invalid-agent", {
        "op": "init_walkthrough",
        "config_path": "/tmp/config.toml",
        "docs": {"dir": "/tmp/docs", "starter_written": False},
        "mcp_paths": ["/tmp/a/mcp.json"],
        "agent": "BAD AGENT",
        "indexed": False,
    })
    write_case("69f-init-walkthrough-unicode-paths", {
        "op": "init_walkthrough",
        "config_path": "/tmp/kurultai config/café.toml",
        "docs": {"dir": "/tmp/docs café", "starter_written": True},
        "mcp_paths": ["/tmp/agent → mcp.json"],
        "agent": "Codex",
        "indexed": True,
    })

    write_case("30-project-normalize", {"op": "project_normalize", "project": "  Team-Alpha  "})
    write_case("30b-project-normalize-long", {
        "op": "project_normalize", "project": "A" * 70 + "tail",
    })
    write_case("31-resolve-project-explicit", {
        "op": "resolve_project", "explicit": " Explicit ", "env": "ENV",
    })
    write_case("31b-resolve-project-env", {
        "op": "resolve_project", "explicit": "  ", "env": "Env-Proj",
    })
    write_case("31c-resolve-project-default", {
        "op": "resolve_project", "explicit": None, "env": None,
    })

    write_case("32-write-policy-solo-cli", {
        "op": "write_policy", "mode": "solo", "transport": "cli", "agent_id": "cli",
        "namespace": None, "metadata": {"k": "v"},
    })
    write_case("32b-write-policy-shared-mcp", {
        "op": "write_policy", "mode": "shared_closed", "transport": "mcp", "agent_id": "cursor",
        "namespace": "team-a",
        "metadata": {"write_transport": "spoof", "agent_id": "spoof", "project_id": "old", "keep": "yes"},
    })
    write_case("32c-write-policy-shared-cli", {
        "op": "write_policy", "mode": "shared_closed", "transport": "cli", "agent_id": None,
        "namespace": None, "metadata": {},
    })
    write_case("32d-write-policy-shared-http", {
        "op": "write_policy", "mode": "shared_closed", "transport": "http", "agent_id": None,
        "namespace": None, "metadata": {},
    })
    for idx, actor in enumerate(["http:agent:x", "ingest:x:y", "mcp:foo", "cli", "CLi :abc", "", "  cli :x"]):
        write_case(f"33-actor-transport-{idx}", {"op": "actor_transport", "actor": actor})

    now = 2_000_000_000
    base = {"op": "tier_classify", "now": now, "hot_access_days": 7, "hot_index_hours": 48, "cold_days": 180}
    write_case("34-tier-hot-access", {**base, "indexed_at": now - 1_000_000, "last_accessed_at": now - 10_000})
    write_case("34b-tier-hot-index", {**base, "indexed_at": now - 1_000, "last_accessed_at": now - 1_000_000})
    write_case("34c-tier-hot-boundary", {**base, "indexed_at": now - 1_000_000, "last_accessed_at": now - 7 * 86400})
    write_case("34d-tier-warm", {**base, "indexed_at": now - 10 * 86400, "last_accessed_at": now - 10 * 86400})
    write_case("34e-tier-cold", {**base, "indexed_at": now - 181 * 86400, "last_accessed_at": now - 181 * 86400})
    write_case("34f-tier-warm-mixed", {**base, "indexed_at": now - 200 * 86400, "last_accessed_at": now - 100 * 86400})

    write_case("35-bloodql-full", {
        "op": "bloodql",
        "query": 'search "kurultai deploy" project Team-A limit 5 tags ops,release all',
    })
    write_case("35b-bloodql-defaults", {"op": "bloodql", "query": "recall onboarding"})
    write_case("35c-bloodql-cite", {"op": "bloodql", "query": "cite 'some quote' project Default"})
    write_case("35d-bloodql-who", {"op": "bloodql", "query": 'who_knows "who owns sqlite?" trusted'})
    write_case("35e-bloodql-tags-quoted", {"op": "bloodql", "query": 'search foo tags "a, b"'})
    write_case("35f-bloodql-escaped", {"op": "bloodql", "query": 'search "say \\"hi\\""'})

    error_queries = [
        ("36a-bloodql-empty", "", "empty_query"),
        ("36b-bloodql-unknown-op", "find foo", "unknown_op"),
        ("36c-bloodql-missing-query", "search", "missing_query"),
        ("36d-bloodql-unterminated", 'search "foo', "syntax_error"),
        ("36e-bloodql-missing-space", 'search "foo"limit 2', "syntax_error"),
        ("36f-bloodql-cite-limit", "cite foo limit 2", "unsupported_clause"),
        ("36g-bloodql-cite-tags", "cite foo tags a,b", "unsupported_clause"),
        ("36h-bloodql-limit-zero", "search foo limit 0", "limit_out_of_range"),
        ("36i-bloodql-limit-high", "search foo limit 51", "limit_out_of_range"),
        ("36j-bloodql-limit-invalid", "search foo limit abc", "invalid_limit"),
        ("36k-bloodql-dup-project", "search foo project a project b", "duplicate_clause"),
        ("36l-bloodql-tags-empty", 'search foo tags ""', "invalid_tags"),
        ("36m-bloodql-mode-conflict", "search foo trusted all", "conflicting_mode"),
        ("36n-bloodql-unknown-clause", "search foo sort asc", "unknown_clause"),
        ("36o-bloodql-dangling-escape", 'search "foo\\', "syntax_error"),
        ("36p-bloodql-missing-project", "search foo project", "missing_clause_value"),
        ("36q-bloodql-missing-limit", "search foo limit", "missing_clause_value"),
    ]
    for name, query, expected_code in error_queries:
        inp = {"op": "bloodql", "query": query}
        exp = ref.run(inp)
        assert exp["ok"] is False and exp["error"]["code"] == expected_code, (name, exp)
        write_case(name, inp)

    write_case("37-ping", {"op": "ping"})

    malformed = FIXTURES / "99-malformed.input.txt"
    malformed.write_text('{"op": "ping"', encoding="utf-8")
    (FIXTURES / "99-malformed.expected.json").write_text(
        json.dumps({"__error__": True}, indent=2) + "\n", encoding="utf-8")
    print(f"generated {len(list(FIXTURES.glob('*.input.*')))} fixtures")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Hard-coded sanity checks for reference.py, independent of generated fixtures."""
from __future__ import annotations

import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import reference as ref  # noqa: E402

GOOD = "Kurultai stores knowledge atoms with content hashes, tags, project metadata, trusted lanes, and citation excerpts for agents."


def atom(**kw):
    out = {
        "id": "id-1", "source": "t", "source_id": "s", "title": "Title", "summary": "",
        "content": GOOD, "resolution": None, "tags": ["note"], "metadata": {},
        "trust_lane": "trusted", "indexed_at": "2026-01-01T00:00:00Z",
    }
    out.update(kw)
    return out


def main() -> int:
    # Candidate limits from src/query/rrf.rs.
    assert ref.candidate_limit(1) == 20
    assert ref.candidate_limit(4) == 20
    assert ref.candidate_limit(5) == 20
    assert ref.candidate_limit(10) == 40
    assert ref.candidate_limit(25) == 100
    assert ref.candidate_limit(2**64 - 1) == 100

    # RRF: 1/(60+rank), score desc then id asc, both methods render ["fts","vector"].
    fused = ref.rrf([
        {"method": "fts", "ids": ["a", "b", "c"]},
        {"method": "vector", "ids": ["c", "a", "d"]},
    ], 60.0)
    assert [f["id"] for f in fused] == ["a", "c", "b", "d"]
    assert fused[0]["score"] == 1 / 61 + 1 / 62
    assert fused[0]["matched_by"] == ["fts", "vector"]
    assert fused[2]["matched_by"] == ["fts"]
    assert fused[3]["matched_by"] == ["vector"]

    # Gate order: tags, exact trusted duplicate, length, thin/boilerplate.
    assert ref.gate(atom(tags=[" "]), []) == {"outcome": "quarantine", "reason": "untagged"}
    assert ref.gate(atom(id="new"), [atom(id="old")]) == {
        "outcome": "quarantine", "reason": "exact_duplicate:old"}
    assert ref.gate(atom(content="short"), []) == {
        "outcome": "quarantine", "reason": "low_quality:too_short"}
    assert ref.gate(atom(content=("alpha " * 20).strip()), []) == {
        "outcome": "quarantine", "reason": "low_quality:thin"}
    assert ref.gate(atom(), []) == {"outcome": "trusted"}

    # Merge rules.
    assert ref.normalize_body(" Hello, CAFÉ!!\n") == "hello café"
    assert ref.jaccard("a b a", "b c") == 1 / 3
    assert ref.jaccard("", "") == 1.0
    a = atom(id="a", title="Plan", resolution="Use SQLite")
    b = atom(id="b", title="plan", resolution="Use Postgres")
    assert ref.has_merge_conflict(a, b) is True
    a["resolution"] = "use sqlite"
    b["resolution"] = "USE SQLITE"
    assert ref.has_merge_conflict(a, b) is False
    assert ref.survivor_side(atom(id="q", trust_lane="quarantine"), atom(id="t")) == 1
    merged = ref.merge_additive(
        atom(tags=["a"], metadata={"x": "1"}),
        atom(tags=["a", "b"], metadata={"x": "2", "y": "3"}, resolution="Chosen"))
    assert merged["tags"] == ["a", "b"] and merged["metadata"] == {"x": "1", "y": "3"}
    assert merged["resolution"] == "Chosen"

    # Hybrid boosts and rerank ordering.
    results = [
        ref.parse_ranked({"id": "r2", "score": 0.8, "rank": 0, "matched_by": ["fts"],
                          "soft_labels": [{"name": "Kurultai", "score": 0.4, "aliases": []}]}),
        ref.parse_ranked({"id": "r1", "score": 0.9, "rank": 1, "matched_by": ["vector"]}),
    ]
    boosted = ref.apply_soft_label_boost("kurultai notes", results)
    assert [r["id"] for r in boosted] == ["r2", "r1"]
    assert abs(boosted[0]["score"] - 0.96) < 1e-6 and boosted[0]["rank"] == 0
    assert boosted[0]["matched_by"] == ["fts", "soft_label"]

    results = [
        ref.parse_ranked({"id": "a", "score": 0.5, "rank": 0, "matched_by": ["fts"],
                          "metadata": {"quality_score": "0.8"}}),
        ref.parse_ranked({"id": "b", "score": 0.6, "rank": 1, "matched_by": ["fts"],
                          "metadata": {"quality_score": "1.0"}, "trust_lane": "quarantine"}),
    ]
    boosted = ref.apply_quality_score_boost(results)
    assert [r["id"] for r in boosted] == ["b", "a"]
    assert boosted[1]["score"] == 0.56 and boosted[1]["matched_by"] == ["fts", "quality"]
    assert boosted[0]["score"] == 0.6 and boosted[0]["matched_by"] == ["fts"]

    results = [
        ref.parse_ranked({"id": "a", "score": 0.9, "rank": 0, "matched_by": ["fts"]}),
        ref.parse_ranked({"id": "b", "score": 0.5, "rank": 1, "matched_by": ["fts"]}),
        ref.parse_ranked({"id": "a", "score": 0.1, "rank": 2, "matched_by": ["vector"]}),
    ]
    reranked = ref.apply_rerank_order(results, ["a"])
    assert [(r["id"], r["score"], r["matched_by"]) for r in reranked] == [
        ("a", 0.1, ["vector"]), ("b", 0.5, ["fts"])]

    # FTS, project, write policy, tier.
    assert ref.sanitize_fts_query("How do we run Kubernetes rollout?") == '"run" "Kubernetes" "rollout"'
    assert ref.sanitize_fts_query("kube-prometheus v1.2.3 foo_bar") == '"kube-prometheus" "v123" "foo_bar"'
    assert ref.normalize_project("  Team-A  ") == "team-a"
    assert ref.normalize_project("   ") == "default"
    assert ref.resolve_project("  ", "Env-Proj") == "env-proj"
    assert ref.resolve_project(None, None) == "default"

    # Deployment environment profiles.
    dev = ref.environment_profile("LoCaL")
    assert dev == {
        "ok": True,
        "environment": "dev",
        "storage_relative": ".local/share/kurultai/dev/store.db",
        "default_log_filter": "kurultai=debug,info",
        "cli_log_filter": "warn",
    }
    staging = ref.environment_profile("STG")
    assert staging["environment"] == "staging"
    assert staging["storage_relative"] == ".local/share/kurultai/staging/store.db"
    assert staging["default_log_filter"] == "kurultai=info,warn"
    assert staging["cli_log_filter"] == "error"
    prod = ref.environment_profile("Production")
    assert prod["environment"] == "prod"
    assert prod["storage_relative"] == ".local/share/kurultai/store.db"
    assert prod["default_log_filter"] == "kurultai=warn,error"
    assert prod["cli_log_filter"] == "error"
    assert ref.environment_profile("QA") == {
        "ok": False,
        "error": "configuration error: invalid environment 'qa' — expected dev, staging, or prod",
    }
    assert ref.environment_profile("Stäging")["error"] == (
        "configuration error: invalid environment 'stäging' — expected dev, staging, or prod"
    )

    # Secret redaction.
    assert ref.redact_secrets("Authorization: Bearer FAKE_TOKEN_FOR_UNIT_TEST_ONLY") == (
        "Authorization: Bearer ***"
    )
    assert ref.redact_secrets("Bearer ") == "Bearer "
    assert ref.redact_secrets("Bearer  next token") == "Bearer  next token"
    assert ref.redact_secrets("Bearer abc\xa0tail") == "Bearer ***\xa0tail"
    assert ref.redact_secrets("Bearer sécret tail") == "Bearer *** tail"
    assert ref.redact_secrets("Bearer a Bearer b") == "Bearer *** Bearer b"
    assert ref.redact_secrets("sk-abcd") == "sk-abcd"
    assert ref.redact_secrets("sk-abcde tail") == "sk-*** tail"
    assert ref.redact_secrets("key sk_live_abcde12345 tail") == "key sk_live_*** tail"
    assert ref.redact_secrets("sk_test_abcde12345") == "sk_test_***"
    assert ref.redact_secrets("sk-abcde sk_live_abcdefgh") == "sk-*** sk_live_***"
    assert ref.redact_secrets("é sk-abcde") == "é sk-***"
    wp = ref.write_policy({"mode": "shared_closed", "transport": "mcp", "agent_id": "cursor",
                           "namespace": "team-a", "metadata": {"write_transport": "spoof"}})
    assert wp["contains_writes"] is True and wp["promote_allowed"] is False
    assert wp["actor"] == "mcp:cursor"
    assert wp["stamped"]["write_transport"] == "mcp" and wp["stamped"]["project_id"] == "team-a"
    assert ref.promote_allowed("cli", "shared_closed") is True
    assert ref.actor_transport("CLi:x") == "mcp"
    assert ref.actor_transport("http:agent") == "http"
    now = 2_000_000_000
    assert ref.tier_classify(now - 1000, now - 1_000_000, now, 7, 48, 180) == "hot"
    assert ref.tier_classify(now - 10 * 86400, now - 10 * 86400, now, 7, 48, 180) == "warm"
    assert ref.tier_classify(now - 181 * 86400, now - 181 * 86400, now, 7, 48, 180) == "cold"

    # Dump parser/chunker/atomizer.
    fields, body = ref.split_frontmatter("\ufeff---\ntitle: \"My Note\"\n---\n# Body\n")
    assert fields == {"title": "My Note"} and body == "# Body\n"
    assert ref.parse_tags(" [ \"alpha\", 'beta', , gamma ] ") == ["alpha", "beta", "gamma"]
    assert ref.parse_hashtag_line_tags("#alpha #beta\n#bad-tag\n#good_1 #alpha\n") == [
        "alpha", "beta", "good_1"]
    atoms = ref.atomize_markdown("notes", "dir/my-note_v1.md", "## Intro\nHello #alpha world.\n")
    assert len(atoms) == 1
    assert atoms[0]["title"] == "my note v1 — Intro"
    assert atoms[0]["source_id"] == "dir/my-note_v1.md#Intro#c0"
    assert atoms[0]["metadata"]["heading"] == "Intro"
    assert atoms[0]["metadata"]["rel_path"] == "dir/my-note_v1.md"
    assert atoms[0]["metadata"]["doc_title"] == "my-note_v1.md"
    assert atoms[0]["id"] == ref.atom_id("notes", atoms[0]["source_id"], atoms[0]["metadata"]["content_hash"])
    assert ref.atomize_markdown("notes", "empty.md", "---\ntitle: X\n---\n") == []
    doc_atoms = ref.atomize_markdown(
        "notes", "dir/index.md",
        "---\ntitle: Runbook\ntype: guide\nsupersedes: old\nrelated: [a, b]\n---\n# Body\n")
    assert doc_atoms[0]["metadata"]["doc_title"] == "Runbook"
    assert doc_atoms[0]["metadata"]["doc_type"] == "guide"
    assert doc_atoms[0]["metadata"]["fm_supersedes"] == "old"
    assert doc_atoms[0]["metadata"]["fm_related"] == "[a, b]"
    assert ref.document_title("dir/x.md", "# Real Title\n") == "Real Title"
    assert ref.document_title("src/lib.rs", "# Not Title\n") == "src/lib.rs"
    assert ref.document_title("dir/x.md", "plain body") == "x.md"
    assert ref.document_title("dir/x.md", "---\n# yaml comment\n---\n# Body H1\n") == "Body H1"

    # Soft label normalization.
    labels = ref.parse_soft_labels([
        {"label_id": 7, "name": "  infra\t", "score": 1.5, "aliases": ["ops"]},
        {"label_id": 8, "name": "   ", "score": 0.5, "aliases": []},
        {"label_id": 9, "name": " low ", "score": -0.25, "aliases": []},
    ])
    normalized = ref.normalize_soft_labels(labels)
    assert [(l["label_id"], l["name"], l["score"], l["aliases"]) for l in normalized] == [
        (7, "infra", 1.0, ["ops"]), (9, "low", 0.0, [])]
    many = ref.parse_soft_labels(
        [{"label_id": i, "name": "   " if i < 2 else "label", "score": 0.5,
          "aliases": []} for i in range(17)])
    capped = ref.normalize_soft_labels(many)
    assert [l["label_id"] for l in capped] == list(range(2, 16))
    assert ref.normalize_soft_labels([]) == []

    # Agent atom view excerpt (summary byte length compared with char cap).
    assert ref.agent_view_excerpt("short", "body", 50) == "shortbody"
    assert ref.agent_view_excerpt("summary", "content", 5) == "summa"
    assert ref.agent_view_excerpt("", "abc", 0) == "a"
    assert ref.agent_view_excerpt("é", "abc", 3) == "éa"
    assert ref.agent_view_excerpt("éé", "z", 3) == "éé"
    assert ref.agent_view_excerpt("hi", "🚀éxyz", 6) == "hi🚀éxy"
    assert ref.agent_view_excerpt("", "", 10) == ""

    # BloodDB vector cosine semantics.
    assert ref.vector_cosine([3, 4], [3, 4]) == {"score": 1.0, "query_energy": 25.0}
    assert ref.vector_cosine([1, 0, 0], [0, 1, 0]) == {"score": 0.0, "query_energy": 1.0}
    assert ref.vector_cosine([1, 2, 3], [-1, -2, -3]) == {"score": -1.0, "query_energy": 14.0}
    assert abs(ref.vector_cosine([4, 3], [3, 4])["score"] - 0.96) < 1e-12
    simd = ref.vector_cosine(list(range(1, 18)), list(range(17, 0, -1)))
    assert simd["query_energy"] == 1785.0
    assert abs(simd["score"] - 19 / 35) < 1e-12
    tiny = ref.vector_cosine([1e-30], [1e-30])
    assert tiny["score"] == 1.0 and tiny["query_energy"] > 0.0
    for bad_query, bad_row in (([], []), ([1, 2], [1]), ([0], [1]), ([1], [0]), ([True], [1])):
        try:
            ref.vector_cosine(bad_query, bad_row)
        except ValueError:
            pass
        else:
            raise AssertionError((bad_query, bad_row))

    # BloodQL.
    plan = ref.parse_bloodql('search "kurultai deploy" project Team-A limit 5 tags ops,release all')
    assert plan == {"ok": True, "plan": {
        "op": "search", "query": "kurultai deploy", "project": "team-a", "limit": 5,
        "trusted_only": False, "tags": ["ops", "release"]}}
    assert ref.parse_bloodql("recall onboarding")["plan"] == {
        "op": "recall", "query": "onboarding", "project": None, "limit": 10,
        "trusted_only": True, "tags": []}
    assert ref.parse_bloodql("cite foo limit 2")["error"]["code"] == "unsupported_clause"
    assert ref.parse_bloodql('search "foo"limit 2')["error"]["code"] == "syntax_error"
    assert ref.parse_bloodql("search foo limit 51")["error"]["code"] == "limit_out_of_range"

    # Config validation (src/config/mod.rs).
    def cfg(**kw):
        out = {"storage_path": "/tmp/kurultai.db", "embed_model": "m", "embed_dim": 1, "sources": []}
        out.update(kw)
        return out

    def src(name, kind="Markdown", enabled=True, extra=None):
        return {"name": name, "kind": kind, "enabled": enabled,
                "poll_interval_secs": 300, "extra": extra or {}}

    assert ref.config_validate(cfg()) == {"ok": True}
    assert ref.config_validate(cfg(embed_backend=" LOCAL ")) == {"ok": True}
    assert ref.config_validate(cfg(storage_path="  "))["error"] == (
        "configuration error: storage.path must not be empty")
    assert ref.config_validate(cfg(embed_dim=0))["error"] == (
        "configuration error: embed.dimension must be > 0")
    assert ref.config_validate(cfg(embed_model=" "))["error"] == (
        "configuration error: embed.model must not be empty")
    assert ref.config_validate(cfg(embed_backend="openai"))["error"] == (
        'configuration error: embed.backend must be "local", "perplexity", or omitted, got "openai"')
    assert ref.config_validate(cfg(sources=[src("a", extra={"root_path": "/x"})])) == {"ok": True}
    assert ref.config_validate(cfg(sources=[
        src("a", extra={"vault_path": "/v"})])) == {"ok": True}
    assert ref.config_validate(cfg(sources=[src("a", enabled=False)])) == {"ok": True}
    assert ref.config_validate(cfg(sources=[src("a", kind="GitHub")])) == {"ok": True}
    assert ref.config_validate(cfg(sources=[src("a", kind="GitHub"), src("a")]))["error"] == (
        "configuration error: duplicate source name: a")
    assert ref.config_validate(cfg(sources=[src("a")]))["error"] == (
        "configuration error: source 'a' (markdown) requires root_path")
    assert ref.config_validate(cfg(sources=[
        src("a", extra={"root_path": "", "vault_path": "/v"})]))["error"] == (
        "configuration error: source 'a' (markdown) requires root_path")
    assert ref.config_validate(cfg(embed_backend="\u00a0LOCAL\u00a0")) == {"ok": True}
    assert ref.config_validate(cfg(storage_path="\u00a0"))["error"] == (
        "configuration error: storage.path must not be empty")
    assert ref.config_validate(cfg(embed_model="\u00a0"))["error"] == (
        "configuration error: embed.model must not be empty")
    assert ref.config_validate(cfg(sources=[
        src("a", extra={"root_path": "\u00a0"})]))["error"] == (
        "configuration error: source 'a' (markdown) requires root_path")

    # MCP init agent target and walkthrough.
    for raw, expected in [
        ("Cursor", "cursor"), ("CLAUDE", "claude"), ("codex", "codex"),
        ("Hermes", "hermes"), ("ALL", "all"), ("none", "none"),
    ]:
        assert ref.agent_target(raw) == {"ok": True, "target": expected}
    assert ref.agent_target("Bogus") == {
        "ok": False,
        "error": "configuration error: unsupported agent 'bogus' — supports: cursor, claude, codex, hermes, all, none",
    }
    assert ref.agent_target("  CLAUDEé ")["error"] == (
        "configuration error: unsupported agent '  claudeé ' — supports: cursor, claude, codex, hermes, all, none")
    assert ref.agent_target("")["error"] == (
        "configuration error: unsupported agent '' — supports: cursor, claude, codex, hermes, all, none")
    base = ref.init_walkthrough("/tmp/kurultai/config.toml", None, [], "none", False)
    assert base["ok"] is True
    text = base["text"]
    assert text.startswith("Config: /tmp/kurultai/config.toml\n\nMCP: skipped (--agent none)\n\nNext: kurultai index --full\n")
    assert '  kurultai index --full\n  kurultai search "welcome"\n' in text
    assert "  # Brain UI → http://127.0.0.1:8421/ui/\n" in text
    assert text.endswith("Store docs on this device:  kurultai init --docs\n")
    wired = ref.init_walkthrough(
        "/Users/test/My Config/config.toml",
        {"dir": "/Users/test/Documents/kurultai", "starter_written": True},
        ["/Users/test/.cursor/mcp.json", "/Users/test/.claude.json"],
        "ALL", True)
    assert wired["ok"] is True
    wtext = wired["text"]
    assert "Docs folder: /Users/test/Documents/kurultai\n  Starter note: welcome.md (tagged so it is searchable)\n\n" in wtext
    assert "MCP wired: /Users/test/.cursor/mcp.json\nMCP wired: /Users/test/.claude.json\nRestart the agent(s) to load the kurultai MCP server.\n" in wtext
    assert "Indexed sources (full).\n\nWithout an API key (FTS-only — works now):\n  kurultai search" in wtext
    assert wtext.endswith("Drop more markdown in the docs folder (YAML tags: required). Then index again.\n")
    existing = ref.init_walkthrough(
        "/tmp/config.toml",
        {"dir": "/tmp/docs", "starter_written": False},
        ["/tmp/should-be-ignored.json"],
        "none", False)
    assert existing["ok"] is True
    etext = existing["text"]
    assert "  Existing notes kept (welcome.md not overwritten)\n" in etext
    assert "MCP wired:" not in etext and "MCP: skipped (--agent none)\n" in etext
    assert "  kurultai index --full\n  kurultai search" in etext
    bad_walkthrough = ref.init_walkthrough("/tmp/c.toml", None, [], "No Such", False)
    assert bad_walkthrough == ref.agent_target("No Such")

    print("reference selftest: ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

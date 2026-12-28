//! Rust oracle printer for the Blood slice ports. Does not change product code.

use chrono::{Duration, TimeZone, Utc};
use kurultai::eval::metrics::{mean, mrr, ndcg_at_k, precision_at_k, recall_at_k};
use kurultai::ingest::dump::{atomize_bytes, compute_quality_score, DumpFormat};
use kurultai::memory::tier::{classify, classify_atom, MemoryTier, TierPolicy, TierRule};
use kurultai::ontology::{extract_references, extract_supersedes};
use kurultai::query::{analyze_gaps, candidate_limit, fuse_rrf_ids, RRF_K};
use kurultai::types::{KnowledgeAtom, SearchResult, TrustLane};

fn print_metrics() {
    let flags = [true, false, true, false];
    println!("metrics.recall.k10.rel2={}", recall_at_k(&flags, 2, 10));
    println!("metrics.recall.k1.rel2={}", recall_at_k(&flags, 2, 1));
    println!("metrics.recall.k10.rel4={}", recall_at_k(&flags, 4, 10));
    println!("metrics.recall.empty={}", recall_at_k(&flags, 0, 10));
    println!("metrics.precision.k4={}", precision_at_k(&flags, 4));
    println!("metrics.precision.k2={}", precision_at_k(&flags, 2));
    println!("metrics.precision.k0={}", precision_at_k(&flags, 0));
    println!("metrics.mrr.first={}", mrr(&[true]));
    println!("metrics.mrr.third={}", mrr(&[false, false, true]));
    println!("metrics.mrr.none={}", mrr(&[false, false]));
    let gains = [3.0, 2.0, 1.0, 0.0];
    println!("metrics.ndcg.perfect={}", ndcg_at_k(&gains, &gains, 4));
    let shuffled = [1.0, 3.0, 2.0, 0.0];
    println!("metrics.ndcg.shuffled={}", ndcg_at_k(&shuffled, &gains, 4));
    println!(
        "metrics.ndcg.zero={}",
        ndcg_at_k(&[0.0, 0.0], &[0.0, 0.0], 2)
    );
    println!("metrics.mean.empty={}", mean(&[]));
    println!("metrics.mean.pair={}", mean(&[1.0, 3.0]));
}

fn print_rrf() {
    println!("rrf.candidate_limit.1={}", candidate_limit(1));
    println!("rrf.candidate_limit.10={}", candidate_limit(10));
    println!("rrf.candidate_limit.50={}", candidate_limit(50));

    let fused = fuse_rrf_ids(
        &[
            (vec![("shared".into(), 0.9), ("fts-only".into(), 0.8)], "fts"),
            (vec![("shared".into(), 0.5), ("vec-only".into(), 0.4)], "vector"),
        ],
        RRF_K,
    );
    for (i, row) in fused.iter().enumerate() {
        println!(
            "rrf.shared.{i}={},{},{}",
            row.id,
            row.score,
            row.matched_by.join("+")
        );
    }

    let ties = fuse_rrf_ids(
        &[
            (vec![("aaa".into(), 1.0)], "fts"),
            (vec![("bbb".into(), 1.0)], "vector"),
        ],
        RRF_K,
    );
    println!("rrf.tie.0={}", ties[0].id);
    println!("rrf.tie.1={}", ties[1].id);

    let dup = fuse_rrf_ids(
        &[(
            vec![("dup".into(), 1.0), ("dup".into(), 0.1), ("other".into(), 0.0)],
            "fts",
        )],
        RRF_K,
    );
    for (i, row) in dup.iter().enumerate() {
        println!(
            "rrf.dup_in_list.{i}={},{},{}",
            row.id,
            row.score,
            row.matched_by.join("+")
        );
    }
}

fn print_extract() {
    let wiki = extract_references("See [[Vector Search]] and [[vector-search|the same thing]].");
    println!("extract.wiki={wiki:?}");
    let mentions = extract_references("ping @alice or mail bob@example.com");
    println!("extract.mentions={mentions:?}");
    let fm = extract_references(
        "---\ntitle: X\nrelated: [Device Auth, Lumen Api]\ndepends_on: Embed Pipeline\n---\nbody",
    );
    println!("extract.frontmatter={fm:?}");
    let section = extract_references("[[Deploy Runbook#Rollback|rollback]]");
    println!("extract.section={section:?}");
    let utf8 = extract_references("Café note [[Vector Search]] ping @álîce");
    println!("extract.utf8={utf8:?}");

    let mut atom = KnowledgeAtom {
        content: "---\nsupersedes: abc123\n---\nbody".into(),
        ..Default::default()
    };
    println!("extract.supersedes.plain={:?}", extract_supersedes(&atom));
    atom.content = "---\nsupersedes: [old-note, [[Deploy Runbook]]]\n---\nx".into();
    println!("extract.supersedes.list={:?}", extract_supersedes(&atom));
    atom.content = "no frontmatter".into();
    println!("extract.supersedes.none={:?}", extract_supersedes(&atom));
    atom.metadata
        .insert("fm_supersedes".into(), "[a1, b2]".into());
    println!("extract.supersedes.meta={:?}", extract_supersedes(&atom));
}

fn print_dump_atoms(label: &str, text: &str, rel: &str) {
    let atoms = atomize_bytes(
        "notes",
        rel,
        text.as_bytes(),
        DumpFormat::Markdown,
        Utc.timestamp_opt(1_700_000_000, 0).unwrap(),
    )
    .unwrap();
    println!("{label}.count={}", atoms.len());
    for (i, atom) in atoms.iter().enumerate() {
        println!("{label}.{i}.title={}", atom.title);
        println!("{label}.{i}.tags={}", atom.tags.join(","));
        println!(
            "{label}.{i}.heading={}",
            atom.metadata.get("heading").cloned().unwrap_or_default()
        );
        println!("{label}.{i}.content={}", atom.content.replace('\n', "\\n"));
        println!("{label}.{i}.quality={}", compute_quality_score(&atom.content));
    }
}

fn print_dump() {
    println!("dump.quality.short={}", compute_quality_score("short"));
    println!(
        "dump.quality.long={}",
        compute_quality_score(
            "This is a longer piece of knowledge content with many distinct words about deployments, migrations, and rollback procedures for the cluster.",
        )
    );
    print_dump_atoms(
        "dump.yaml",
        "---\ntitle: Deploy Guide\ntags: [ops, k8s]\n---\nIntro paragraph with enough content to be useful for operators.\n\n## Database migration\nRun the database migration scripts carefully and verify checksums.\n",
        "ops/deploy.md",
    );
    print_dump_atoms(
        "dump.hashtag",
        "# IT Doc\n\n#ops #deploy\n\nRun the migration scripts before cutover with full detail.\n",
        "itdoc.md",
    );
}

fn print_tier() {
    let now = Utc.timestamp_millis_opt(1_700_000_000_000).unwrap();
    let policy = TierPolicy::default();
    println!(
        "tier.recent_access={}",
        classify(now - Duration::days(30), now - Duration::days(1), now, &policy).as_str()
    );
    println!(
        "tier.fresh_index={}",
        classify(
            now - Duration::hours(12),
            now - Duration::days(30),
            now,
            &policy
        )
        .as_str()
    );
    println!(
        "tier.mid_age={}",
        classify(
            now - Duration::days(30),
            now - Duration::days(30),
            now,
            &policy
        )
        .as_str()
    );
    println!(
        "tier.ancient={}",
        classify(
            now - Duration::days(200),
            now - Duration::days(200),
            now,
            &policy
        )
        .as_str()
    );

    let mut pond = KnowledgeAtom {
        source: "pond".into(),
        trust_lane: TrustLane::Trusted,
        indexed_at: now,
        last_accessed_at: now,
        ..Default::default()
    };
    let cap_cold = TierPolicy {
        rules: vec![TierRule {
            source: Some("pond".into()),
            tag: None,
            trust_lane: None,
            cap: MemoryTier::Cold,
        }],
        ..Default::default()
    };
    println!(
        "tier.rule_caps={}",
        classify_atom(&pond, now, &cap_cold).as_str()
    );

    pond.source = "markdown".into();
    println!(
        "tier.unmatched={}",
        classify_atom(&pond, now, &cap_cold).as_str()
    );

    pond.source = "pond".into();
    pond.indexed_at = now - Duration::days(200);
    pond.last_accessed_at = now - Duration::days(200);
    let cap_warm = TierPolicy {
        rules: vec![TierRule {
            source: Some("pond".into()),
            tag: None,
            trust_lane: None,
            cap: MemoryTier::Warm,
        }],
        ..Default::default()
    };
    println!(
        "tier.never_promote={}",
        classify_atom(&pond, now, &cap_warm).as_str()
    );

    pond.indexed_at = now;
    pond.last_accessed_at = now;
    pond.tags = vec!["session".into()];
    let first = TierPolicy {
        rules: vec![
            TierRule {
                source: Some("pond".into()),
                tag: None,
                trust_lane: None,
                cap: MemoryTier::Warm,
            },
            TierRule {
                source: Some("pond".into()),
                tag: Some("session".into()),
                trust_lane: None,
                cap: MemoryTier::Cold,
            },
        ],
        ..Default::default()
    };
    println!(
        "tier.first_match={}",
        classify_atom(&pond, now, &first).as_str()
    );

    pond.tags.clear();
    pond.trust_lane = TrustLane::Quarantine;
    let multi = TierPolicy {
        rules: vec![TierRule {
            source: None,
            tag: Some("session".into()),
            trust_lane: Some(TrustLane::Quarantine),
            cap: MemoryTier::Cold,
        }],
        ..Default::default()
    };
    println!(
        "tier.multi_field={}",
        classify_atom(&pond, now, &multi).as_str()
    );
}

fn hit(title: &str, content: &str, lane: TrustLane) -> SearchResult {
    SearchResult {
        atom: KnowledgeAtom {
            title: title.into(),
            content: content.into(),
            trust_lane: lane,
            ..Default::default()
        },
        score: 1.0,
        rank: 0,
        matched_by: vec!["fts".into()],
        degraded: Vec::new(),
    }
}

fn print_gaps() {
    let empty = analyze_gaps("what is the flux capacitor retention policy", &[]);
    println!("gaps.empty={empty:?}");
    let thin = analyze_gaps(
        "deploy runbook",
        &[hit("Deploy runbook", "how we deploy", TrustLane::Quarantine)],
    );
    println!("gaps.thin={thin:?}");
    let adequate: Vec<_> = (0..4)
        .map(|_| {
            hit(
                "Embedding cache",
                "the embedding cache stores vectors",
                TrustLane::Trusted,
            )
        })
        .collect();
    let none = analyze_gaps("how does the embedding cache work", &adequate);
    println!("gaps.adequate={none:?}");
}

/// Printable ASCII stays; every other scalar prints as `<codepoint>`.
fn vis(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            ' '..='~' => c.to_string(),
            _ => format!("<{}>", c as u32),
        })
        .collect()
}

fn print_edge_case(name: &str, content: &str) {
    let refs: String = extract_references(content)
        .iter()
        .map(|(slug, name, person)| format!("({}|{}|{person})", vis(slug), vis(name)))
        .collect();
    let atom = KnowledgeAtom {
        content: content.into(),
        ..Default::default()
    };
    println!("edge.extract.{name}.refs={refs}");
    println!(
        "edge.extract.{name}.supersedes={}",
        vis(&extract_supersedes(&atom).join(";"))
    );
}

fn print_edge_extract() {
    print_edge_case("sup_wiki", "---\nsupersedes: [[Old Note]]\n---");
    print_edge_case("sup_deep", "---\nsupersedes: [[[[Deep]]]]\n---");
    print_edge_case("links_double", "---\nlinks: [[x, y]]\n---");
    print_edge_case("related_mixed_quote", "---\nrelated: ['\"Mixed\"']\n---");
    print_edge_case("sup_mixed_quote", "---\nsupersedes: '\"m\"'\n---");
    print_edge_case("related_nbsp", "---\nrelated: \u{a0}Pad\u{a0}, \u{3000}Q\u{3000}\n---");
    print_edge_case("sup_vtff", "---\nsupersedes:\u{b}\u{c}v\u{c}\u{b}\n---");
    print_edge_case("key_nbsp", "---\n\u{a0}related\u{3000}: K\n---");
    print_edge_case("wiki_pad", "[[\u{a0}Padded\u{3000}|alias]] [[\u{b}Sec\u{c}#s]]");
    print_edge_case("wiki_nesting", "[[a[[b]]c]] [[[t]]] [[d#e|f]] [[g|h#i]] [[unclosed [[j");
    print_edge_case("mention_scan", "a @bob\n@carol-d_e, x@no @x @@dd @é1 @ab[[C]]@de [[@in]] @tail");
    print_edge_case("code_slash", "import t from '@types/node'; @acme/ui @dir/ @kim /not");
    print_edge_case("code_words", "@apply @author @autowired @charset @classmethod @component @dataclass @deprecated @entity @example @extend @font-face @forward @import @include @inheritdoc @injectable @input @keyframes @layer @link @media @mixin @namespace @output @override @page @param @property @pytest @return @returns @see @since @staticmethod @supports @tailwind @test @throws @todo @ts-expect-error @ts-ignore @type @types @use @Override @MEDIA @Ts-Ignore @overrides @types-x @font @ts");
    print_edge_case("code_dot", "@Foo.bar @cfg.2 @mod.é @ann. @bea.. @cal. d @dee._x @éx.y @zed.");
    print_edge_case("code_paren", "@Component({}) @Get('/x') @wraps(fn) @fay (really) @gus)");
    let mut code_cap = String::from("@aa/x @override @ab.c @ac(");
    for i in 0..64 {
        code_cap.push_str(&format!(" @p{}", i + 100));
    }
    print_edge_case("code_cap", &code_cap);
    let mut meta_brackets = KnowledgeAtom::default();
    meta_brackets
        .metadata
        .insert("fm_supersedes".into(), "\u{a0}[[m1, '\"m2\"', \u{3000}m3\u{3000}]]\u{a0}".into());
    println!(
        "edge.extract.meta_brackets={}",
        vis(&extract_supersedes(&meta_brackets).join(";"))
    );
}

fn print_edge_dump_case(label: &str, text: &str) {
    let atoms = atomize_bytes(
        "notes",
        "case.md",
        text.as_bytes(),
        DumpFormat::Markdown,
        Utc.timestamp_opt(1_700_000_000, 0).unwrap(),
    )
    .unwrap();
    println!("{label}.count={}", atoms.len());
    for (i, atom) in atoms.iter().enumerate() {
        let heading = atom.metadata.get("heading").cloned().unwrap_or_default();
        println!("{label}.{i}.title={}", vis(&atom.title));
        println!("{label}.{i}.tags={}", vis(&atom.tags.join(",")));
        println!("{label}.{i}.heading={}", vis(&heading));
        println!("{label}.{i}.content={}", vis(&atom.content));
    }
}

fn print_edge_dump() {
    print_edge_dump_case("edge.dump.heading_nbsp", "## \u{a0}Title\u{a0}\nx");
    print_edge_dump_case("edge.dump.body_ideographic", "\u{3000}lead\u{3000}text\u{3000}");
    print_edge_dump_case("edge.dump.body_vtff", "\u{b}\u{c}hello\u{b} world\u{c}");
    print_edge_dump_case("edge.dump.tags_double_bracket", "---\ntags: [[a], [b]]\n---\nx");
    print_edge_dump_case("edge.dump.tags_mixed_quote", "---\ntags: ['\"x\"']\n---\nx");
    print_edge_dump_case("edge.dump.yaml_nbsp", "---\n\u{a0}title\u{a0}:\u{a0}T\u{a0}\ntags:\u{3000}[\u{a0}p\u{a0}]\u{3000}\n---\nx");
    print_edge_dump_case("edge.dump.fm_eof_nbsp", "---\ntitle: E\n---\u{a0}\u{3000}");
    print_edge_dump_case("edge.dump.hashtag_nbsp", "#a\u{a0}#b\u{3000}#c\n\ntext");
}

fn print_edge_gaps() {
    println!(
        "edge.gaps.dotted_i={}",
        vis(&analyze_gaps("İSTANBUL", &[hit("i̇stanbul", "", TrustLane::Trusted)]).join(";"))
    );
    println!(
        "edge.gaps.final_sigma={}",
        vis(&analyze_gaps("ΟΔΟΣ", &[hit("οδος", "", TrustLane::Trusted)]).join(";"))
    );
    println!(
        "edge.gaps.final_sigma_title={}",
        vis(&analyze_gaps("οδος", &[hit("ΟΔΟΣ", "", TrustLane::Trusted)]).join(";"))
    );
    println!(
        "edge.gaps.missing_terms={}",
        vis(&analyze_gaps("İSTANBUL ΟΔΟΣ ΑΣΒΓ ΑΣΒΓΣ'", &[]).join(";"))
    );
}

fn main() {
    print_metrics();
    print_rrf();
    print_extract();
    print_dump();
    print_tier();
    print_gaps();
    print_edge_extract();
    print_edge_dump();
    print_edge_gaps();
}

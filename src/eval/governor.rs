//! Offline 4-axis governor eval (deterministic reconcile checks + optional live OpenRouter).

use crate::governor::{
    GovernorCandidate, GovernorOp, MemoryGovernor, RawMemoryPlan, ReconciledPlan,
};
use serde::Deserialize;
use std::path::Path;
use std::time::Instant;

#[derive(Debug, Deserialize)]
pub struct GovernorGoldenFile {
    pub version: u32,
    pub cases: Vec<GovernorGoldenCase>,
}

#[derive(Debug, Deserialize)]
pub struct GovernorGoldenCase {
    pub id: String,
    pub axis: String,
    pub task: String,
    pub candidates: Vec<GovernorGoldenCandidate>,
    #[serde(default)]
    pub expected: GovernorGoldenExpect,
}

#[derive(Debug, Deserialize, Default)]
pub struct GovernorGoldenCandidate {
    pub id: String,
    pub title: String,
    pub summary: String,
    #[serde(default = "default_vis")]
    pub visibility: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

fn default_vis() -> String {
    "personal".into()
}

#[derive(Debug, Deserialize, Default)]
pub struct GovernorGoldenExpect {
    #[serde(default)]
    pub min_unused: usize,
    #[serde(default)]
    pub shadow_or_unused: Vec<String>,
    #[serde(default)]
    pub shadow_contains: Vec<String>,
    #[serde(default)]
    pub active_contains: Vec<String>,
    #[serde(default)]
    pub unused_contains: Vec<String>,
}

#[derive(Debug, Default)]
pub struct GovernorEvalReport {
    pub axis_accuracy: std::collections::HashMap<String, (u32, u32)>,
    pub precedence_violations: u32,
    pub hallucinated_ids: u32,
    pub latency_ms_p50: Option<u64>,
    pub latency_ms_p95: Option<u64>,
    pub cost_usd_per_call: Option<f64>,
    pub live_pending: bool,
}

pub fn load_golden(path: &Path) -> anyhow::Result<GovernorGoldenFile> {
    let raw = std::fs::read_to_string(path)?;
    Ok(serde_json::from_str(&raw)?)
}

/// Stub judge for CI: maps expectations directly (validates runner + fixture shape).
pub struct FixtureJudge;

#[async_trait::async_trait]
impl MemoryGovernor for FixtureJudge {
    fn name(&self) -> &str {
        "fixture"
    }

    fn is_live(&self) -> bool {
        true
    }

    async fn plan(
        &self,
        _op: GovernorOp,
        _task: &str,
        candidates: &[GovernorCandidate],
    ) -> Result<ReconciledPlan, crate::error::KurultaiError> {
        let ids: Vec<String> = candidates.iter().map(|c| c.id.clone()).collect();
        // Trivial partition for structural tests: first id active, rest unused.
        Ok(RawMemoryPlan {
            active: ids.iter().take(1).cloned().collect(),
            shadow: vec![],
            unused: ids.iter().skip(1).cloned().collect(),
        }
        .reconcile(&ids))
    }
}

pub async fn run_offline_stub(path: &Path) -> anyhow::Result<GovernorEvalReport> {
    let golden = load_golden(path)?;
    let gov = FixtureJudge;
    let mut report = GovernorEvalReport::default();
    let mut latencies = Vec::new();
    for case in golden.cases {
        let cands: Vec<GovernorCandidate> = case
            .candidates
            .iter()
            .map(|c| GovernorCandidate {
                id: c.id.clone(),
                title: c.title.clone(),
                summary: c.summary.clone(),
                excerpt: c.summary.clone(),
                tags: c.tags.clone(),
                source: "eval".into(),
                visibility: c.visibility.clone(),
                trust_lane: "trusted".into(),
                project: "default".into(),
            })
            .collect();
        let t0 = Instant::now();
        let plan = gov
            .plan(GovernorOp::Ask, &case.task, &cands)
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        latencies.push(t0.elapsed().as_millis() as u64);
        let roles: std::collections::HashMap<String, crate::governor::GovernorRole> =
            plan.ordered.into_iter().collect();
        let pass = check_expect(&case.expected, &roles, plan.unused_count);
        let entry = report
            .axis_accuracy
            .entry(case.axis.clone())
            .or_insert((0, 0));
        entry.1 += 1;
        if pass {
            entry.0 += 1;
        }
    }
    latencies.sort_unstable();
    if !latencies.is_empty() {
        report.latency_ms_p50 = Some(latencies[latencies.len() / 2]);
        let idx = ((latencies.len() as f64) * 0.95).ceil() as usize;
        report.latency_ms_p95 = Some(latencies[idx.min(latencies.len() - 1)]);
    }
    report.live_pending = !crate::security::KeyHolder::global().is_set();
    Ok(report)
}

fn check_expect(
    exp: &GovernorGoldenExpect,
    roles: &std::collections::HashMap<String, crate::governor::GovernorRole>,
    unused_count: usize,
) -> bool {
    if exp.min_unused > 0 && unused_count < exp.min_unused {
        return false;
    }
    for id in &exp.active_contains {
        if !matches!(
            roles.get(id.as_str()),
            Some(crate::governor::GovernorRole::Active)
        ) {
            return false;
        }
    }
    for id in &exp.unused_contains {
        if !matches!(
            roles.get(id.as_str()),
            Some(crate::governor::GovernorRole::Unused)
        ) {
            return false;
        }
    }
    for id in &exp.shadow_contains {
        if !matches!(
            roles.get(id.as_str()),
            Some(crate::governor::GovernorRole::Shadow)
        ) {
            return false;
        }
    }
    for id in &exp.shadow_or_unused {
        let ok = matches!(
            roles.get(id.as_str()),
            Some(crate::governor::GovernorRole::Shadow)
                | Some(crate::governor::GovernorRole::Unused)
        );
        if !ok {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn golden_fixture_runs() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/governor/golden.json");
        let report = run_offline_stub(&path).await.unwrap();
        assert!(report.axis_accuracy.len() >= 4);
    }
}

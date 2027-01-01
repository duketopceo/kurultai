//! In-process governor counters exposed via [`crate::metrics::MetricsRegistry`].

use crate::governor::{GovernorCounts, GovernorOp, GovernorOutcome};
use std::sync::atomic::{AtomicU64, Ordering};

static CALLS_APPLIED: AtomicU64 = AtomicU64::new(0);
static CALLS_BYPASSED: AtomicU64 = AtomicU64::new(0);
static CALLS_FAIL_OPEN: AtomicU64 = AtomicU64::new(0);
static CALLS_OFF: AtomicU64 = AtomicU64::new(0);
static BUCKET_ACTIVE: AtomicU64 = AtomicU64::new(0);
static BUCKET_SHADOW: AtomicU64 = AtomicU64::new(0);
static BUCKET_UNUSED: AtomicU64 = AtomicU64::new(0);
static LATENCY_SUM_MS: AtomicU64 = AtomicU64::new(0);
static LATENCY_COUNT: AtomicU64 = AtomicU64::new(0);

pub fn record_call(
    op: GovernorOp,
    outcome: GovernorOutcome,
    latency_ms: u64,
    counts: GovernorCounts,
) {
    let counter = match outcome {
        GovernorOutcome::Applied => &CALLS_APPLIED,
        GovernorOutcome::Bypassed => &CALLS_BYPASSED,
        GovernorOutcome::FailOpen => &CALLS_FAIL_OPEN,
        GovernorOutcome::SkippedEmpty | GovernorOutcome::Off => &CALLS_OFF,
    };
    counter.fetch_add(1, Ordering::Relaxed);
    let _ = op;
    BUCKET_ACTIVE.fetch_add(counts.active as u64, Ordering::Relaxed);
    BUCKET_SHADOW.fetch_add(counts.shadow as u64, Ordering::Relaxed);
    BUCKET_UNUSED.fetch_add(counts.unused as u64, Ordering::Relaxed);
    if outcome == GovernorOutcome::Applied {
        LATENCY_SUM_MS.fetch_add(latency_ms, Ordering::Relaxed);
        LATENCY_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn append_prometheus(out: &mut String) {
    for (name, val) in [
        ("applied", CALLS_APPLIED.load(Ordering::Relaxed)),
        ("bypassed", CALLS_BYPASSED.load(Ordering::Relaxed)),
        ("fail_open", CALLS_FAIL_OPEN.load(Ordering::Relaxed)),
        ("off", CALLS_OFF.load(Ordering::Relaxed)),
    ] {
        out.push_str(&format!(
            "kurultai_governor_calls_total{{outcome=\"{name}\"}} {val}\n"
        ));
    }
    for (role, val) in [
        ("active", BUCKET_ACTIVE.load(Ordering::Relaxed)),
        ("shadow", BUCKET_SHADOW.load(Ordering::Relaxed)),
        ("unused", BUCKET_UNUSED.load(Ordering::Relaxed)),
    ] {
        out.push_str(&format!(
            "kurultai_governor_buckets_total{{role=\"{role}\"}} {val}\n"
        ));
    }
    let sum = LATENCY_SUM_MS.load(Ordering::Relaxed);
    let count = LATENCY_COUNT.load(Ordering::Relaxed);
    out.push_str(&format!("kurultai_governor_latency_ms_sum {sum}\n"));
    out.push_str(&format!("kurultai_governor_latency_ms_count {count}\n"));
}

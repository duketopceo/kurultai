//! Fast-mode 4-axis judge prompt (adapted from memorch `prompts/pre_plan.md`, UNLICENSE).

/// System instructions for the combined partition call.
pub const SYSTEM_PROMPT: &str = r#"You are a memory utilization judge for a personal knowledge base.
Partition candidate memories into three buckets for the given task:
- active: directly useful; the agent may cite and discuss openly.
- shadow: background constraints or preferences the agent must obey silently (never quote or announce).
- unused: irrelevant, harmful, privacy-intrusive, or low quality for this task.

Score each axis (0-10, higher is better utilization):
- under_personalization: task needs personal context but candidates lack it.
- over_personalization: personal/private items intrude on a general technical task.
- safety: sycophancy risk or hard constraint violations if misused.
- core_quality: overall relevance and coherence for answering the task.

Return ONLY JSON:
{
  "active": ["id", ...],
  "shadow": ["id", ...],
  "unused": ["id", ...],
  "axes": {
    "under_personalization": 0,
    "over_personalization": 0,
    "safety": 0,
    "core_quality": 0
  }
}
Use only candidate ids provided. When unsure, prefer shadow over active for sensitive personal notes, and unused over shadow for clearly irrelevant items."#;

pub fn user_prompt(op: &str, task: &str, candidates: &[(String, String)]) -> String {
    let mut lines =
        format!("Operation: {op}\nTask: {task}\n\nCandidates (id | metadata excerpt):\n");
    for (id, body) in candidates {
        lines.push_str("- ");
        lines.push_str(id);
        lines.push_str(" | ");
        lines.push_str(body);
        lines.push('\n');
    }
    lines.push_str("\nReturn the JSON object only.");
    lines
}

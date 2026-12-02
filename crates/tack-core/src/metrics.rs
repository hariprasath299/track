//! Metrics: one summary per run, for comparing harness designs.
//!
//! This module exists because the point of a customisable harness is to try
//! different ones. A line of numbers per run (which profile, how many turns,
//! which tools, how many tokens, how it ended) is what makes two profiles
//! comparable.
//!
//! The numbers are counted from the same [`AgentEvent`] values every front
//! end receives, so they cannot disagree with what the user saw.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;

use serde::Serialize;

use crate::event::{AgentEvent, ToolStatus};

/// The summary of one run. This is the object written to the metrics log and
/// printed by `tack run --output json`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct RunMetrics {
    /// Identifier of the session the run belongs to.
    pub session_id: String,
    /// Name of the profile.
    pub profile: String,
    /// SHA-256 of the merged profile, to tell two versions of a profile apart.
    pub profile_hash: String,
    /// The provider kind, for example `scripted`.
    pub provider: String,
    /// The model's identifier.
    pub model: String,
    /// Model calls made, not counting compaction.
    pub turns: u32,
    /// How often each tool was asked for, whether or not it ran.
    pub tool_calls: BTreeMap<String, u32>,
    /// Tool calls refused by a permission rule or by the user.
    pub denials: u32,
    /// Tool calls blocked by a `pre_tool` hook.
    pub hook_blocks: u32,
    /// Times older turns were replaced by a summary.
    pub compactions: u32,
    /// Input tokens reported by the provider, summed over the turns.
    pub input_tokens: u64,
    /// Output tokens reported by the provider, summed over the turns.
    pub output_tokens: u64,
    /// How long the run took, in milliseconds.
    pub wall_time_ms: u64,
    /// How the run ended: `finished`, `max_turns`, `error`, or `cancelled`.
    pub outcome: String,
}

impl RunMetrics {
    /// Counts one event.
    pub fn observe(&mut self, event: &AgentEvent) {
        match event {
            AgentEvent::ToolFinished { name, status, .. } => {
                *self.tool_calls.entry(name.clone()).or_default() += 1;
                match status {
                    ToolStatus::Denied => self.denials += 1,
                    ToolStatus::Blocked => self.hook_blocks += 1,
                    ToolStatus::Ran | ToolStatus::Invalid | ToolStatus::Cancelled => {}
                }
            }
            AgentEvent::TurnFinished { usage, .. } => {
                self.turns += 1;
                if let Some(usage) = usage {
                    self.input_tokens += usage.input_tokens;
                    self.output_tokens += usage.output_tokens;
                }
            }
            AgentEvent::Compacted { .. } => self.compactions += 1,
            _ => {}
        }
    }
}

/// Appends `metrics` to the log at `path` as one JSON line.
pub fn append(path: &Path, metrics: &RunMetrics) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut line = serde_json::to_string(metrics)?;
    line.push('\n');
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line.as_bytes())
}

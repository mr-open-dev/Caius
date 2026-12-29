//! Decides when to write the handoff. A fixed percentage is not enough: a run that adds 20% per
//! step has to stop earlier than one that adds 1%. So the watch learns how fast each limit fills
//! up and asks whether the *next* step still fits.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Limit {
    /// Tokens of the conversation against the window of the model.
    Context,
    /// Model calls allowed in one run.
    Calls,
    /// Minutes allowed for one run.
    Time,
    /// Money allowed for one run.
    Cost,
    /// What the plan or key still allows, as reported by the provider.
    Quota,
}

impl Limit {
    pub fn words(self) -> &'static str {
        match self {
            Limit::Context => "context window",
            Limit::Calls => "model calls for this run",
            Limit::Time => "time for this run",
            Limit::Cost => "cost limit",
            Limit::Quota => "usage limit of the provider",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Signal {
    /// Nothing to do.
    Calm,
    /// The end is in sight: finish the current step and start nothing large.
    Prepare { limit: Limit, used: f64, steps_left: Option<f64> },
    /// Write HANDOFF.md now, while there is still room.
    Write { limit: Limit, used: f64, why: String },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Rules {
    /// Share of a limit at which the run is told to wrap up.
    pub prepare_at: f64,
    /// Share at which the handoff is written, no matter how slow the run is.
    pub write_at: f64,
    /// Write when fewer steps than this still fit.
    pub steps_left: f64,
}

impl Default for Rules {
    fn default() -> Self {
        Self { prepare_at: 0.75, write_at: 0.90, steps_left: 1.5 }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
struct Gauge {
    used: f64,
    max: f64,
    /// Typical growth of one step, with recent steps counting more.
    step: Option<f64>,
    /// Largest growth seen. One big file can do more than the average says.
    peak: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Watch {
    pub rules: Rules,
    gauges: BTreeMap<Limit, Gauge>,
    written: bool,
}

impl Watch {
    pub fn new(rules: Rules) -> Self {
        Self { rules, ..Default::default() }
    }

    /// Call after each step with the current value and the maximum of one limit.
    pub fn observe(&mut self, limit: Limit, used: f64, max: f64) -> Signal {
        if !(used.is_finite() && max.is_finite() && max > 0.0) {
            return Signal::Calm;
        }
        let g = self.gauges.entry(limit).or_default();
        let grown = used - g.used;
        if g.max > 0.0 && grown > 0.0 {
            g.step = Some(g.step.map_or(grown, |s| s * 0.6 + grown * 0.4));
            g.peak = g.peak.max(grown);
        } else if grown < 0.0 {
            // The conversation was compacted or the quota started again: the danger is over.
            g.peak = 0.0;
            self.written = false;
        }
        (g.used, g.max) = (used, max);
        self.judge(limit)
    }

    fn judge(&mut self, limit: Limit) -> Signal {
        let g = &self.gauges[&limit];
        let share = g.used / g.max;
        let left = g.max - g.used;
        let steps_left = g.step.map(|s| left / s.max(1e-9));
        // Below half, a single large step is no reason to stop.
        let tight = share >= 0.5 && (steps_left.is_some_and(|s| s < self.rules.steps_left) || g.peak > left);
        if share >= self.rules.write_at || tight {
            if self.written {
                return Signal::Calm;
            }
            self.written = true;
            let why = if tight && share < self.rules.write_at {
                format!(
                    "The next step may not fit: {:.0}% of the {} is used and recent steps were large.",
                    share * 100.0,
                    limit.words()
                )
            } else {
                format!("{:.0}% of the {} is used.", (share * 100.0).min(100.0), limit.words())
            };
            return Signal::Write { limit, used: share, why };
        }
        if share >= self.rules.prepare_at || share >= 0.5 && steps_left.is_some_and(|s| s < self.rules.steps_left * 2.5)
        {
            return Signal::Prepare { limit, used: share, steps_left };
        }
        Signal::Calm
    }

    /// The provider refused a request. A short wait is normal; a long one means the plan is used up.
    pub fn refused(&mut self, code: &str, message: &str, retry_after: Option<u64>) -> Signal {
        let m = message.to_lowercase();
        let empty = [
            "quota",
            "usage limit",
            "credit",
            "billing",
            "limit reached",
            "insufficient",
            "weekly",
            "5-hour",
            "resets at",
        ]
        .iter()
        .any(|w| m.contains(w));
        let hard = match code {
            "rate_limited" => empty || retry_after.is_some_and(|s| s > 300),
            "context_too_long" => true,
            _ => empty,
        };
        if !hard || self.written {
            return Signal::Calm;
        }
        self.written = true;
        let limit = if code == "context_too_long" { Limit::Context } else { Limit::Quota };
        let wait = retry_after.map(|s| format!(" It can be used again in about {}.", ago(s))).unwrap_or_default();
        Signal::Write {
            limit,
            used: 1.0,
            why: format!("The provider stopped the run: {}.{wait}", message.trim().trim_end_matches('.')),
        }
    }

    /// Reads what providers say about the plan in their answer headers. Works for the `anthropic-ratelimit-*`
    /// and `x-ratelimit-*` families. Limits that refill within a minute are ignored.
    pub fn headers<'a>(&mut self, headers: impl IntoIterator<Item = (&'a str, &'a str)>) -> Signal {
        let all: BTreeMap<String, &str> = headers.into_iter().map(|(k, v)| (k.to_lowercase(), v)).collect();
        let mut worst = Signal::Calm;
        for (k, v) in &all {
            // Share of a plan that is used, such as `anthropic-ratelimit-unified-5h-utilization: 0.93`.
            if k.contains("ratelimit")
                && k.ends_with("utilization")
                && let Ok(share) = v.parse::<f64>()
            {
                worst = stronger(worst, self.observe(Limit::Quota, share, 1.0));
            }
            if let Some(base) =
                k.strip_suffix("-remaining").or_else(|| k.contains("ratelimit-remaining").then_some(k.as_str()))
            {
                let limit = if base == k { k.replace("remaining", "limit") } else { format!("{base}-limit") };
                let slow = ["day", "week", "month", "5h", "7d", "unified"].iter().any(|w| k.contains(w));
                if let (Ok(left), Some(Ok(max)), true) =
                    (v.parse::<f64>(), all.get(&limit).map(|m| m.parse::<f64>()), slow)
                {
                    worst = stronger(worst, self.observe(Limit::Quota, max - left, max));
                }
            }
        }
        worst
    }

    /// Share of the fullest limit and the steps that still fit, for a meter in the interface.
    pub fn fullest(&self) -> Option<(Limit, f64, Option<f64>)> {
        self.gauges
            .iter()
            .map(|(l, g)| (*l, g.used / g.max, g.step.map(|s| (g.max - g.used).max(0.0) / s.max(1e-9))))
            .max_by(|a, b| a.1.total_cmp(&b.1))
    }

    pub fn written(&self) -> bool {
        self.written
    }
}

fn stronger(a: Signal, b: Signal) -> Signal {
    let rank = |s: &Signal| match s {
        Signal::Calm => 0,
        Signal::Prepare { .. } => 1,
        Signal::Write { .. } => 2,
    };
    if rank(&b) > rank(&a) { b } else { a }
}

fn ago(s: u64) -> String {
    match s {
        0..=90 => format!("{s} seconds"),
        91..=5400 => format!("{} minutes", s.div_ceil(60)),
        5401..=172_800 => format!("{} hours", s.div_ceil(3600)),
        _ => format!("{} days", s.div_ceil(86_400)),
    }
}

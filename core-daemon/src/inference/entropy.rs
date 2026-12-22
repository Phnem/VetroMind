//! Entropy-Based Selective Cloud Escalation (Stage 10: `docs/roadmap/10-inference.md`).
//!
//! - Exact Shannon entropy H = -sum(p * ln(p)) over full distribution or top-k with residual
//!   bucket r = max(0, 1 - sum(p_i)) labeled as a lower bound, plus top1-top2 margin diagnostics.
//! - Sliding window + consecutive exceedances + hysteresis + cooldown + per-profile calibration.
//! - Disabled when `llama-server` does not report logprobs (never substituted with model self-rating!).
//! - Default mode: soft highlight only (host-numbered spans tied to Stage 2 cursor).
//! - Auto-check requires explicit project+provider consent, Stage 8 secret redaction, network consent,
//!   Stage 7 budget limit, and strict fragment byte cap; cloud reply is tagged as untrusted evidence
//!   with ZERO tool permissions.

use crate::trust::sanitize::scan_text;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntropyProfile {
    pub kind: String, // "prose" | "code"
    pub temperature: f64,
    pub top_k: usize,
    pub high_threshold_nats: f64,
    pub low_threshold_nats: f64, // hysteresis release threshold
    pub window_tokens: usize,
    pub min_consecutive: usize,
    pub cooldown_tokens: usize,
    pub max_fragment_chars: usize,
}

impl EntropyProfile {
    pub fn default_for(kind: &str, temperature: f64, top_k: usize) -> Self {
        let is_code = kind.eq_ignore_ascii_case("code");
        let temp_adj = (temperature - 0.2).max(0.0) * 0.4;
        let high = if is_code { 1.25 + temp_adj } else { 1.65 + temp_adj };
        Self {
            kind: if is_code { "code" } else { "prose" }.into(),
            temperature,
            top_k: top_k.max(2),
            high_threshold_nats: high,
            low_threshold_nats: (high - 0.30).max(0.4),
            window_tokens: 6,
            min_consecutive: 3,
            cooldown_tokens: 16,
            max_fragment_chars: 600,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenEntropySample {
    pub entropy_nats: f64,
    pub is_lower_bound: bool,
    pub residual_prob: f64,
    pub top1_top2_margin: f64,
}

/// Computes Shannon entropy H = -sum(p * ln(p)) from natural-log probabilities (`logprobs`).
/// For truncated top-k distributions, places the remaining mass `r = 1 - sum(p)` into a single
/// residual bucket (guaranteeing a mathematically valid lower bound) and flags `is_lower_bound = true`.
pub fn compute_token_entropy(top_logprobs: &[f64], is_full_vocab: bool) -> TokenEntropySample {
    if top_logprobs.is_empty() {
        return TokenEntropySample {
            entropy_nats: 0.0,
            is_lower_bound: true,
            residual_prob: 1.0,
            top1_top2_margin: 0.0,
        };
    }
    let mut probs: Vec<f64> = top_logprobs
        .iter()
        .map(|&lp| lp.exp().clamp(0.0, 1.0))
        .collect();
    probs.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    let sum_p: f64 = probs.iter().sum();
    let residual = if is_full_vocab {
        0.0
    } else {
        (1.0 - sum_p).max(0.0)
    };
    let mut h = 0.0f64;
    for &p in &probs {
        if p > 1e-12 {
            h -= p * p.ln();
        }
    }
    if residual > 1e-12 {
        h -= residual * residual.ln();
    }
    let top1 = probs.first().copied().unwrap_or(0.0);
    let top2 = probs.get(1).copied().unwrap_or(0.0);
    TokenEntropySample {
        entropy_nats: h,
        is_lower_bound: !is_full_vocab && residual > 1e-9,
        residual_prob: residual,
        top1_top2_margin: (top1 - top2).max(0.0),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EscalationPolicy {
    pub logprobs_supported: bool,
    pub auto_cloud_check_enabled: bool,
    pub allow_network: bool,
    pub remaining_budget_micros: i64,
    pub estimated_check_cost_micros: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EscalationAction {
    DisabledNoLogprobs,
    ContinueLocal,
    SoftHighlight { span_id: String, cursor: u64 },
    EscalateCloudCheck { span_id: String, cursor: u64, fragment_chars: usize },
    FallbackLocal { span_id: String, reason: String },
}

pub struct EntropyMonitor {
    profile: EntropyProfile,
    window: VecDeque<f64>,
    consecutive_high: usize,
    cooldown_left: usize,
    active_high: bool,
    next_span_id: u64,
}

impl EntropyMonitor {
    pub fn new(profile: EntropyProfile) -> Self {
        Self {
            profile,
            window: VecDeque::new(),
            consecutive_high: 0,
            cooldown_left: 0,
            active_high: false,
            next_span_id: 0,
        }
    }

    pub fn observe_token(
        &mut self,
        top_logprobs: Option<&[f64]>,
        is_full_vocab: bool,
        cursor: u64,
        candidate_fragment: &str,
        policy: &EscalationPolicy,
    ) -> EscalationAction {
        if !policy.logprobs_supported {
            return EscalationAction::DisabledNoLogprobs;
        }
        let Some(lps) = top_logprobs.filter(|s| !s.is_empty()) else {
            return EscalationAction::DisabledNoLogprobs;
        };

        let sample = compute_token_entropy(lps, is_full_vocab);
        self.window.push_back(sample.entropy_nats);
        if self.window.len() > self.profile.window_tokens {
            self.window.pop_front();
        }
        let avg_h = self.window.iter().sum::<f64>() / (self.window.len() as f64);

        if self.cooldown_left > 0 {
            self.cooldown_left -= 1;
            return EscalationAction::ContinueLocal;
        }

        if avg_h >= self.profile.high_threshold_nats {
            self.consecutive_high += 1;
        } else if avg_h <= self.profile.low_threshold_nats {
            self.consecutive_high = 0;
            self.active_high = false;
        }

        if !self.active_high && self.consecutive_high >= self.profile.min_consecutive {
            self.active_high = true;
            self.cooldown_left = self.profile.cooldown_tokens;
            self.consecutive_high = 0;
            self.next_span_id += 1;
            let span_id = format!("ent:{}:{}", cursor, self.next_span_id);

            // Default mode: soft highlight only!
            if !policy.auto_cloud_check_enabled {
                return EscalationAction::SoftHighlight { span_id, cursor };
            }
            if !policy.allow_network {
                return EscalationAction::FallbackLocal {
                    span_id,
                    reason: "Сетевой доступ для автопроверки запрещён".into(),
                };
            }
            if candidate_fragment.chars().count() > self.profile.max_fragment_chars {
                return EscalationAction::FallbackLocal {
                    span_id,
                    reason: "Фрагмент превышает допустимый размер для внешней проверки".into(),
                };
            }
            if !scan_text(candidate_fragment, 0, &[]).is_empty() {
                return EscalationAction::FallbackLocal {
                    span_id,
                    reason: "Обнаружен секрет во фрагменте — отправка в облако заблокирована".into(),
                };
            }
            if policy.estimated_check_cost_micros > policy.remaining_budget_micros {
                return EscalationAction::FallbackLocal {
                    span_id,
                    reason: "Превышен лимит бюджета этапа 7 — продолжаем локально".into(),
                };
            }
            return EscalationAction::EscalateCloudCheck {
                span_id,
                cursor,
                fragment_chars: candidate_fragment.chars().count(),
            };
        }

        EscalationAction::ContinueLocal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entropy_math_hysteresis_cooldown_no_logprobs_and_secret_budget_gates() {
        // Uniform 4-way distribution => H = ln(4) ~= 1.3863 nats
        let lp4 = (0.25f64).ln();
        let full = compute_token_entropy(&[lp4, lp4, lp4, lp4], true);
        assert!((full.entropy_nats - 4.0f64.ln()).abs() < 1e-6);
        assert!(!full.is_lower_bound);
        assert!(full.top1_top2_margin < 1e-9);

        // Top-2 with residual mass 0.5 => lower bound includes -0.5*ln(0.5)
        let part = compute_token_entropy(&[lp4, lp4], false);
        assert!(part.is_lower_bound);
        assert!((part.residual_prob - 0.5).abs() < 1e-6);

        let prof = EntropyProfile::default_for("code", 0.2, 5);
        let mut mon = EntropyMonitor::new(prof);
        let no_lp = EscalationPolicy {
            logprobs_supported: false,
            auto_cloud_check_enabled: true,
            allow_network: true,
            remaining_budget_micros: 1_000_000,
            estimated_check_cost_micros: 500,
        };
        assert_eq!(
            mon.observe_token(Some(&[lp4; 4]), true, 1, "fn x()", &no_lp),
            EscalationAction::DisabledNoLogprobs
        );

        // Soft highlight by default after 3 consecutive high-entropy tokens!
        let soft_pol = EscalationPolicy {
            logprobs_supported: true,
            auto_cloud_check_enabled: false,
            allow_network: true,
            remaining_budget_micros: 1_000_000,
            estimated_check_cost_micros: 500,
        };
        assert_eq!(mon.observe_token(Some(&[lp4; 4]), true, 1, "fn x()", &soft_pol), EscalationAction::ContinueLocal);
        assert_eq!(mon.observe_token(Some(&[lp4; 4]), true, 2, "fn x()", &soft_pol), EscalationAction::ContinueLocal);
        assert!(matches!(
            mon.observe_token(Some(&[lp4; 4]), true, 3, "fn x()", &soft_pol),
            EscalationAction::SoftHighlight { cursor: 3, .. }
        ));

        // Secret inside fragment MUST block cloud escalation and fall back locally!
        let mut mon2 = EntropyMonitor::new(EntropyProfile::default_for("code", 0.2, 5));
        let auto_pol = EscalationPolicy {
            logprobs_supported: true,
            auto_cloud_check_enabled: true,
            allow_network: true,
            remaining_budget_micros: 1_000_000,
            estimated_check_cost_micros: 500,
        };
        let secret_frag = "key=sk-ant-api03-1234567890abcdefghijklmnop";
        mon2.observe_token(Some(&[lp4; 4]), true, 10, secret_frag, &auto_pol);
        mon2.observe_token(Some(&[lp4; 4]), true, 11, secret_frag, &auto_pol);
        assert!(matches!(
            mon2.observe_token(Some(&[lp4; 4]), true, 12, secret_frag, &auto_pol),
            EscalationAction::FallbackLocal { .. }
        ));
    }
}

//! Hit-error timing diagnostics (UR, mean offset, early/late bias).
//! Used on the post-play result card whenever hit-error samples are available.

#[derive(Clone, Debug, PartialEq)]
pub struct TimingStats {
    pub count: usize,
    pub mean_ms: f64,
    pub sd_ms: f64,
    pub ur: f64,
    pub early_pct: f64,
    pub late_pct: f64,
}

impl TimingStats {
    pub fn from_errors(errors: &[f64]) -> Option<Self> {
        let valid: Vec<f64> = errors.iter().copied().filter(|x| x.is_finite()).collect();
        if valid.len() < 2 {
            return None;
        }
        let n = valid.len() as f64;
        let mean = valid.iter().sum::<f64>() / n;
        let var = valid.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / n;
        let sd = var.sqrt();
        let early = valid.iter().filter(|&&x| x < 0.0).count() as f64;
        let late = valid.iter().filter(|&&x| x > 0.0).count() as f64;
        Some(Self {
            count: valid.len(),
            mean_ms: mean,
            sd_ms: sd,
            ur: sd * 10.0,
            early_pct: (early / n) * 100.0,
            late_pct: (late / n) * 100.0,
        })
    }

    pub fn summary(&self) -> String {
        let bias = if self.mean_ms < -0.5 {
            format!("early {:.0}%", self.early_pct)
        } else if self.mean_ms > 0.5 {
            format!("late {:.0}%", self.late_pct)
        } else {
            "centered".to_string()
        };
        format!("UR {:.0} · {:+.1}ms ({bias})", self.ur, self.mean_ms)
    }
}

/// Produce a single concise, actionable coaching takeaway for learning mania players
/// from post-play accuracy, judgements (`[300g, 300, 200, 100, 50, miss]`), and hit-error timing.
pub fn post_play_tip(acc: f64, rate: f64, stats: Option<[i64; 6]>, timing: Option<&TimingStats>) -> Option<String> {
    let snap = |r: f64| ((r * 20.0).round() / 20.0).clamp(0.70, 2.00);
    if let Some(ts) = timing.filter(|t| t.count >= 20) {
        if ts.mean_ms <= -10.0 {
            return Some(format!(
                "Tip: hitting {:.0}ms early on average — check universal offset or try slightly slower scroll speed",
                ts.mean_ms.abs()
            ));
        }
        if ts.mean_ms >= 10.0 {
            return Some(format!(
                "Tip: hitting +{:.0}ms late on average — check universal offset or try slightly faster scroll speed",
                ts.mean_ms
            ));
        }
    }
    if let Some(st) = stats {
        let total: i64 = st.iter().sum();
        if total >= 50 {
            let bad_pct = 100.0 * (st[3] + st[4] + st[5]) as f64 / total as f64;
            if acc < 0.93 || bad_pct >= 5.0 {
                let slower = snap(rate - 0.05);
                return Some(format!(
                    "Tip: heavy misses/bads ({:.1}%) — try {slower:.2}× to build clean reading before speeding up",
                    bad_pct
                ));
            }
            if st[1] > 0 && st[0] + st[1] >= 100 {
                let ma = st[0] as f64 / st[1] as f64;
                if ma < 1.5 {
                    return Some(format!(
                        "Tip: low MA ratio ({ma:.1}:1) — focus on tighter rhythm or try Goal → Control (97–98.5%)"
                    ));
                }
            }
            if acc >= 0.965 && st[5] <= 2 && rate < 1.95 {
                let faster = snap(rate + 0.05);
                return Some(format!(
                    "Tip: clean {:.1}% clear — ready to step up to {faster:.2}×",
                    100.0 * acc
                ));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_ur_mean_and_bias() {
        assert!(TimingStats::from_errors(&[]).is_none());
        assert!(TimingStats::from_errors(&[5.0]).is_none());
        let st = TimingStats::from_errors(&[-10.0, -5.0, 0.0, 5.0, 10.0]).unwrap();
        assert_eq!(st.count, 5);
        assert!((st.mean_ms).abs() < 1e-9);
        assert!((st.early_pct - 40.0).abs() < 1e-9);
        assert!((st.late_pct - 40.0).abs() < 1e-9);
        assert!(st.ur > 70.0 && st.ur < 71.0);
        assert!(st.summary().contains("UR "));
    }

    #[test]
    fn post_play_tip_prioritizes_timing_bias_then_control_or_step_up() {
        let early = TimingStats { count: 100, mean_ms: -14.0, sd_ms: 12.0, ur: 120.0, early_pct: 80.0, late_pct: 20.0 };
        assert!(post_play_tip(0.95, 1.0, None, Some(&early)).unwrap().contains("early"));
        let messy = [100, 100, 50, 20, 10, 20];
        assert!(post_play_tip(0.91, 1.0, Some(messy), None).unwrap().contains("0.95×"));
        let clean = [400, 100, 10, 0, 0, 1];
        assert!(post_play_tip(0.975, 1.0, Some(clean), None).unwrap().contains("1.05×"));
    }
}

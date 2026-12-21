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
}

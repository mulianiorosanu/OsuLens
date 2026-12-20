//! Faithful port of Dan-Overlay's pattern family classifier (`src/07_model/classifier.py`)
//! and LN subfamily classifier (`_classify_ln_family` from `pipeline.py`).

use crate::features::Features;
use crate::sunny_sr::SunnyResult;
use serde_json::Value;
use std::sync::OnceLock;

static CLASSIFIER_MODEL_JSON: &str = include_str!("../../../calib/dan4k/classifier_model.json");
static FAMILY_PROFILES_JSON: &str = include_str!("../../../calib/dan4k/family_profiles.json");

struct FitModel {
    features: Vec<String>,
    classes: Vec<String>,
    mean: Vec<f64>,
    scale: Vec<f64>,
    coef: Vec<Vec<f64>>,
    intercept: Vec<f64>,
}

fn fit_model() -> Option<&'static FitModel> {
    static CACHE: OnceLock<Option<FitModel>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let v: Value = serde_json::from_str(CLASSIFIER_MODEL_JSON).ok()?;
            let features = v["features"].as_array()?.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
            let classes = v["classes"].as_array()?.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
            let mean = v["mean"].as_array()?.iter().filter_map(Value::as_f64).collect();
            let scale = v["scale"].as_array()?.iter().filter_map(Value::as_f64).collect();
            let coef = v["coef"]
                .as_array()?
                .iter()
                .map(|row| row.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default())
                .collect();
            let intercept = v["intercept"].as_array()?.iter().filter_map(Value::as_f64).collect();
            Some(FitModel { features, classes, mean, scale, coef, intercept })
        })
        .as_ref()
}

fn subtype_cfg() -> (f64, f64, f64) {
    static CACHE: OnceLock<(f64, f64, f64)> = OnceLock::new();
    *CACHE.get_or_init(|| {
        let v: Value = serde_json::from_str(FAMILY_PROFILES_JSON).unwrap_or(Value::Null);
        let st = &v["tech_subtypes"];
        (
            st["chaos_transition_floor"].as_f64().unwrap_or(0.38),
            st["control_hand_floor"].as_f64().unwrap_or(0.10),
            st["control_chord_floor"].as_f64().unwrap_or(0.18),
        )
    })
}

#[derive(Clone, Debug, Default)]
pub struct Classification {
    pub family: String,
    pub confidence: f64,
    pub scores: Vec<(String, f64)>,
    pub subtype: String,
    pub subtype_confidence: f64,
}

fn classify_tech_subtype(features: &Features, sunny: &SunnyResult) -> (String, f64) {
    let (chaos_floor, control_hand_floor, control_chord_floor) = subtype_cfg();
    let bar_total = sunny.jbar_max + sunny.pbar_max + 1.0;
    let tech_dom = if sunny.xbar_max + bar_total > 0.0 {
        sunny.xbar_max / (sunny.xbar_max + bar_total)
    } else {
        0.0
    };
    let chaos_score = features.transition_var * 42.0
        + features.density_cv * 26.0
        + features.nps_active_cv * 20.0
        + tech_dom * 18.0
        - features.anchor_ratio * 10.0;
    let control_score = features.hand_ratio * 45.0
        + features.jump_ratio * 10.0
        + features.chord_complexity * 12.0
        + tech_dom * 15.0
        + (1.0 - features.density_cv).max(0.0) * 8.0
        + features.anchor_ratio * 6.0;
    let hybrid_score = tech_dom * 22.0
        + features.jump_ratio * 14.0
        + features.density_cv * 10.0
        + features.transition_var * 10.0
        + (0.9 - (features.stream_purity - 0.45).abs()).max(0.0) * 5.0;

    let mut ranked = [
        ("chaos_tech", chaos_score),
        ("control_tech", control_score),
        ("hybrid_tech", hybrid_score),
    ];
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut subtype = ranked[0].0;
    let total = (chaos_score + control_score + hybrid_score).max(1e-9);
    let mut conf = ((ranked[0].1 - ranked[1].1) / (total * 0.18).max(1.0)).clamp(0.15, 1.0);

    if subtype == "chaos_tech" && features.transition_var < chaos_floor {
        subtype = "hybrid_tech";
        conf = conf.min(0.45);
    } else if subtype == "control_tech"
        && features.hand_ratio < control_hand_floor
        && features.chord_complexity < control_chord_floor
    {
        subtype = "hybrid_tech";
        conf = conf.min(0.45);
    }
    (subtype.to_string(), (conf * 1000.0).round() / 1000.0)
}

pub fn classify_family(sunny: &SunnyResult, features: &Features, fitted: bool) -> Classification {
    if fitted {
        if let Some(m) = fit_model() {
            let z: Vec<f64> = m
                .features
                .iter()
                .enumerate()
                .map(|(i, k)| {
                    let s = if m.scale[i].abs() > 1e-9 { m.scale[i] } else { 1.0 };
                    (features.get(k) - m.mean[i]) / s
                })
                .collect();
            let raw: Vec<(&str, f64)> = m
                .classes
                .iter()
                .enumerate()
                .map(|(ci, cls)| {
                    let dot: f64 = m.coef[ci].iter().zip(z.iter()).map(|(a, b)| a * b).sum();
                    (cls.as_str(), m.intercept[ci] + dot)
                })
                .collect();
            let top = raw.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
            let exps: Vec<(&str, f64)> = raw.iter().map(|&(c, s)| (c, (s - top).exp())).collect();
            let total: f64 = exps.iter().map(|p| p.1).sum::<f64>().max(1e-12);
            let mut probs: Vec<(String, f64)> = exps.into_iter().map(|(c, v)| (c.to_string(), v / total)).collect();
            probs.sort_by(|a, b| b.1.total_cmp(&a.1));
            let best_fam = probs[0].0.clone();
            let best_p = probs[0].1;
            let tech_p = probs.iter().find(|p| p.0 == "tech").map(|p| p.1).unwrap_or(0.0);
            let (subtype, subtype_conf) = if best_fam == "tech" || (best_fam == "stamina" && tech_p >= 0.25) {
                classify_tech_subtype(features, sunny)
            } else {
                ("generic".to_string(), 0.0)
            };
            return Classification {
                family: best_fam,
                confidence: (best_p * 1000.0).round() / 1000.0,
                scores: probs.into_iter().map(|(k, v)| (k, (v * 100.0).round() / 100.0)).collect(),
                subtype,
                subtype_confidence: subtype_conf,
            };
        }
    }

    // Hand-tuned fallback (used for ISOR routing parity & when fitted=false)
    let bar_total = sunny.jbar_max + sunny.pbar_max + 1.0;
    let jack_dom = sunny.jbar_max / bar_total;
    let stream_dom = sunny.pbar_max / bar_total;
    let tech_dom = sunny.xbar_max / (sunny.xbar_max + bar_total).max(1e-9);
    let peak_ratio = if sunny.d83 > 0.1 { sunny.d93 / sunny.d83.max(0.01) } else { 1.0 };

    let density_cv = features.density_cv.min(2.0);
    let chord_frac = features.jump_ratio + features.hand_ratio + features.quad_ratio;
    let rep_margin = (0.83 - features.transition_var).max(0.0);
    let is_rep = (rep_margin * 12.0).min(1.0);
    let jack_baseline = if features.bpm > 0.0 {
        (1.0 - (60_000.0 / features.bpm) / 250.0).clamp(0.0, 0.9)
    } else {
        0.3
    };
    let jack_excess = (features.jack_ratio - jack_baseline).max(0.0);
    let bpm_signal = ((features.bpm - 140.0) / 80.0).clamp(0.0, 1.5);

    let jack_score = is_rep * 50.0
        + features.jack_density * 45.0
        + chord_frac * 20.0
        + jack_excess * 15.0
        + features.vibro_density * 20.0
        + features.anchor_ratio * 15.0
        + jack_dom * 10.0;
    let stream_score = features.stream_purity * 45.0
        + (1.0 - chord_frac * 3.0).max(0.0) * 15.0
        - chord_frac * 12.0
        + stream_dom * 20.0
        + (1.0 - density_cv).max(0.0) * 15.0
        + (0.5 - features.jack_density).max(0.0) * 10.0;
    let tech_score = density_cv * 55.0
        + features.pattern_irregularity * 25.0
        + features.nps_active_cv * 20.0
        + tech_dom * 20.0
        + features.transition_var * 12.0
        + chord_frac * 8.0;
    let speed_raw = bpm_signal * 42.0
        + features.stream_purity * 22.0
        + (1.0 - density_cv).max(0.0) * 10.0
        + (peak_ratio - 1.02).max(0.0) * 12.0;
    let speed_score = speed_raw
        * (1.0 - chord_frac * 1.8).max(0.25)
        * (1.0 - (density_cv - 0.30).max(0.0) * 2.5).max(0.5);
    let drain_s = features.duration_s;
    let drain_gate = (drain_s - 60.0).max(0.0) / 120.0;
    let short_pen = (1.0 - drain_s / 90.0).max(0.0);
    let chord_req = ((chord_frac - 0.15) / 0.20).clamp(0.0, 1.0);
    let mut stamina_score = (drain_gate * 28.0
        + chord_frac * 25.0
        - features.stream_purity * 20.0
        + features.nps_active_ratio * 12.0
        + (1.0 - density_cv).max(0.0) * 8.0
        + features.nps_sustained_top30 * 0.3
        + (drain_s / 150.0).min(1.0) * 12.0)
        * chord_req
        * (1.0 - short_pen * 0.5).max(0.4);
    if is_rep > 0.15 {
        stamina_score *= (1.0 - is_rep * 0.7).max(0.3);
    }

    let mut ranked = vec![
        ("stream".to_string(), stream_score),
        ("jack".to_string(), jack_score),
        ("tech".to_string(), tech_score),
        ("speed".to_string(), speed_score),
        ("stamina".to_string(), stamina_score),
    ];
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let top_s = ranked[0].1;
    let second_s = ranked[1].1;
    let total: f64 = ranked.iter().map(|p| p.1).sum();
    let mut conf = ((top_s - second_s) / (total * 0.10).max(1.0)).min(1.0);
    let mut family = if conf < 0.15 {
        conf = conf.max(0.1);
        "hybrid".to_string()
    } else {
        ranked[0].0.clone()
    };

    if (family == "hybrid" || family == "stream")
        && features.stream_purity < 0.75
        && stream_score > 0.0
        && tech_score / stream_score > 0.75
    {
        family = "tech".to_string();
        conf = conf.max(0.3);
    }
    if family == "stream"
        && features.bpm >= 155.0
        && features.stream_purity > 0.70
        && chord_frac < 0.30
        && stream_score > 0.0
        && speed_score / stream_score > 0.35
    {
        family = "speed".to_string();
        conf = conf.max(0.25);
    }
    if family == "jack" && sunny.total_notes_eff > 15000 {
        family = if stamina_score > tech_score { "stamina" } else { "hybrid" }.to_string();
        conf = conf.min(0.5);
    }
    if (family == "stream" || family == "tech") && drain_s > 120.0 && chord_frac > 0.25 {
        let m = stream_score.max(tech_score);
        if stamina_score > m * 0.85 {
            family = "stamina".to_string();
            conf = conf.max(0.35);
        }
    }

    let (subtype, subtype_conf) = if family == "tech" || (family == "hybrid" && tech_score >= top_s * 0.85) {
        classify_tech_subtype(features, sunny)
    } else {
        ("generic".to_string(), 0.0)
    };
    Classification {
        family,
        confidence: (conf * 1000.0).round() / 1000.0,
        scores: ranked.into_iter().map(|(k, v)| (k, (v * 100.0).round() / 100.0)).collect(),
        subtype,
        subtype_confidence: subtype_conf,
    }
}

/// Classify LN subfamily (`allround`, `jack_technical`, `inverse`, `speed_density`).
pub fn classify_ln_family(features: &Features) -> &'static str {
    if features.hold_occupancy >= 0.75 && features.simultaneous_hold >= 0.55 {
        "inverse"
    } else if features.jack_density >= 0.14 || features.pattern_irregularity >= 0.16 {
        "jack_technical"
    } else if features.release_density >= 10.0 || features.nps_p90 >= 22.0 {
        "speed_density"
    } else {
        "allround"
    }
}

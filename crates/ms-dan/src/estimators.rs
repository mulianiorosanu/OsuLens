//! Faithful ports of all Dan-Overlay 4K dan estimators:
//! - Reform (Legacy SR Ruler v3, `sr_means.json`)
//! - Reform (MinaCalc Roles v2, `role_scales.json`)
//! - Reform (ISOR Engine + dual-band RBF Ridge + P2 + Anchors, `vsrg_ridge_model.json`)
//! - Dan Celestial (ISOR ruler `celestial_ruler.json` + Legacy `celestial_profiles.json`)
//! - Dan Signicial (`signicial_profiles.json`)
//! - Dan Shoegazer (`shoegazer_profiles.json`)
//! - LN Course (`ln_course_profiles.json` + OLS regression)

use crate::features::{ChokeInfo, Features};
use crate::minacalc::MsdScores;
use crate::strain::{BioResult, STREAM_NAMES};
use crate::sunny_sr::SunnyResult;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

static SR_MEANS_JSON: &str = include_str!("../../../calib/dan4k/sr_means.json");
static CELESTIAL_RULER_JSON: &str = include_str!("../../../calib/dan4k/celestial_ruler.json");
static CELESTIAL_PROFILES_JSON: &str = include_str!("../../../calib/dan4k/celestial_profiles.json");
static SIGNICIAL_PROFILES_JSON: &str = include_str!("../../../calib/dan4k/signicial_profiles.json");
static SHOEGAZER_PROFILES_JSON: &str = include_str!("../../../calib/dan4k/shoegazer_profiles.json");
static LN_COURSE_PROFILES_JSON: &str = include_str!("../../../calib/dan4k/ln_course_profiles.json");
static ROLE_SCALES_JSON: &str = include_str!("../../../calib/dan4k/role_scales.json");
static RIDGE_MODEL_JSON: &str = include_str!("../../../calib/dan4k/vsrg_ridge_model.json");

pub const DAN_ORDER: [&str; 20] = [
    "1st", "2nd", "3rd", "4th", "5th", "6th", "7th", "8th", "9th", "10th",
    "Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Zeta", "Eta", "Theta", "Iota", "Kappa",
];

fn dan_display(key: &str) -> &'static str {
    match key {
        "1st" => "1st Dan", "2nd" => "2nd Dan", "3rd" => "3rd Dan", "4th" => "4th Dan", "5th" => "5th Dan",
        "6th" => "6th Dan", "7th" => "7th Dan", "8th" => "8th Dan", "9th" => "9th Dan", "10th" => "10th Dan",
        "Alpha" => "Alpha", "Beta" => "Beta", "Gamma" => "Gamma", "Delta" => "Delta", "Epsilon" => "Epsilon",
        "Zeta" => "Zeta", "Eta" => "Eta", "Theta" => "Theta", "Iota" => "Iota", "Kappa" => "Kappa",
        _ => "1st Dan",
    }
}

fn dan_short_greek(key: &str) -> &'static str {
    match key {
        "1st" => "1", "2nd" => "2", "3rd" => "3", "4th" => "4", "5th" => "5",
        "6th" => "6", "7th" => "7", "8th" => "8", "9th" => "9", "10th" => "10",
        "Alpha" => "α", "Beta" => "β", "Gamma" => "γ", "Delta" => "δ", "Epsilon" => "ε",
        "Zeta" => "ζ", "Eta" => "η", "Theta" => "θ", "Iota" => "ι", "Kappa" => "κ",
        _ => "?",
    }
}

fn dan_index(key: &str) -> usize {
    DAN_ORDER.iter().position(|&d| d == key).unwrap_or(0)
}

fn dp_to_label(dp: f64) -> (&'static str, &'static str) {
    let idx = ((dp as isize) - 1).clamp(0, (DAN_ORDER.len() - 1) as isize) as usize;
    let short = DAN_ORDER[idx];
    (dan_display(short), short)
}

fn dp_to_sublevel_inclusive(dp: f64) -> &'static str {
    let frac = if dp >= 1.0 { ((dp - dp.floor()) * 100.0).round() / 100.0 } else { 0.0 };
    if frac <= 0.20 { "Low" }
    else if frac <= 0.40 { "Mid-Low" }
    else if frac <= 0.60 { "Mid" }
    else if frac <= 0.80 { "Mid-High" }
    else { "High" }
}

fn sublevel_strict(pos: f64) -> &'static str {
    if pos < 0.20 { "Low" }
    else if pos < 0.40 { "Mid-Low" }
    else if pos < 0.60 { "Mid" }
    else if pos < 0.80 { "Mid-High" }
    else { "High" }
}

fn sigmoid(x: f64, k: f64, x0: f64) -> f64 {
    let z = (k * (x - x0)).clamp(-50.0, 50.0);
    1.0 / (1.0 + (-z).exp())
}

fn softplus(x: f64, beta: f64) -> f64 {
    let z = beta * x;
    if z > 50.0 { x } else if z < -50.0 { z.exp() / beta } else { z.exp().ln_1p() / beta }
}

fn build_boundaries(means: &[f64]) -> Vec<(f64, f64, usize)> {
    let n = means.len();
    let mut mono = means.to_vec();
    for i in 1..n {
        if mono[i] <= mono[i - 1] {
            mono[i] = mono[i - 1] + 0.001;
        }
    }
    (0..n)
        .map(|i| {
            let lo = if i > 0 { 0.5 * (mono[i - 1] + mono[i]) } else { mono[0] - 0.5 * (if n > 1 { mono[1] - mono[0] } else { 1.0 }) };
            let hi = if i + 1 < n { 0.5 * (mono[i] + mono[i + 1]) } else { mono[n - 1] + 0.5 * (if n > 1 { mono[n - 1] - mono[n - 2] } else { 1.0 }) };
            (lo, hi, i + 1)
        })
        .collect()
}

fn interp_boundaries(val: f64, bounds: &[(f64, f64, usize)], min_dp: f64, max_dp: f64) -> f64 {
    if bounds.is_empty() {
        return 1.0;
    }
    if val < bounds[0].0 {
        return min_dp.max(bounds[0].2 as f64);
    }
    let last = bounds[bounds.len() - 1];
    if val >= last.1 {
        return max_dp.min(last.2 as f64 + 0.99);
    }
    for &(lo, hi, dp_int) in bounds {
        if val >= lo && val < hi {
            let t = (val - lo) / (hi - lo).max(1e-6);
            return dp_int as f64 + t;
        }
    }
    last.2 as f64
}

fn confidence_from_frac(frac: f64) -> f64 {
    let c = 0.5 * (1.0 + (std::f64::consts::PI * (frac - 0.5) * 2.0).cos());
    ((c.clamp(0.1, 1.0)) * 1000.0).round() / 1000.0
}

fn confidence_from_dp_frac(dp: f64) -> f64 {
    let frac = dp - dp.floor();
    let dist = (frac - 0.5).abs();
    (0.5 * (1.0 + (std::f64::consts::PI * dist / 0.5).cos())).clamp(0.0, 1.0)
}

fn pava_strict(values: &[f64]) -> Vec<f64> {
    let mut blocks: Vec<Vec<f64>> = values.iter().map(|&v| vec![v]).collect();
    let mut changed = true;
    while changed {
        changed = false;
        let mut i = 0;
        while i + 1 < blocks.len() {
            let m_i = blocks[i].iter().sum::<f64>() / blocks[i].len() as f64;
            let m_j = blocks[i + 1].iter().sum::<f64>() / blocks[i + 1].len() as f64;
            if m_i > m_j {
                let next = blocks.remove(i + 1);
                blocks[i].extend(next);
                changed = true;
            } else {
                i += 1;
            }
        }
    }
    let mut out = Vec::with_capacity(values.len());
    for b in blocks {
        let m = b.iter().sum::<f64>() / b.len() as f64;
        for _ in 0..b.len() {
            let v = match out.last() {
                Some(&prev) if m <= prev => prev + 0.005,
                _ => m,
            };
            out.push(v);
        }
    }
    out
}

// ── Public output types ───────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct ReformEstimate {
    pub engine: &'static str,
    pub dp: f64,
    pub label: String,
    pub short: String,
    pub sublevel: String,
    pub confidence: f64,
    pub ruler_used: String,
    pub beyond: bool,
    pub corrections: Vec<String>,
    pub detail: String,
}

#[derive(Clone, Debug)]
pub struct RoleDan {
    pub role: String,
    pub dan: String,
    pub label: String,
    pub sublevel: String,
    pub position: f64,
    pub confidence: f64,
    pub msd: f64,
}

#[derive(Clone, Debug)]
pub struct MinaCalcRoleEstimate {
    pub dp: f64,
    pub label: String,
    pub short: String,
    pub sublevel: String,
    pub confidence: f64,
    pub primary_role: String,
    pub composite_dan: String,
    pub bottleneck_role: String,
    pub is_generalist: bool,
    pub breakdown_text: String,
    pub roles: Vec<RoleDan>,
    pub explanation: String,
}

#[derive(Clone, Debug)]
pub struct CelestialEstimate {
    pub source: &'static str,
    pub tier: String,
    pub category: String,
    pub short: String,
    pub label: String,
    pub dp: f64,
    pub confidence: f64,
    pub beyond: bool,
}

#[derive(Clone, Debug)]
pub struct SignicialEstimate {
    pub stage_key: String,
    pub label: String,
    pub short: String,
    pub subtitle: String,
    pub dp: f64,
    pub confidence: f64,
    pub beyond: bool,
}

#[derive(Clone, Debug)]
pub struct ShoegazerEstimate {
    pub stage_key: String,
    pub label: String,
    pub short: String,
    pub dp: f64,
    pub confidence: f64,
    pub beyond: bool,
}

#[derive(Clone, Debug)]
pub struct LnCourseEstimate {
    pub stage_key: String,
    pub label: String,
    pub short: String,
    pub dp: f64,
    pub confidence: f64,
    pub ln_family: String,
    pub ln_family_label: String,
    pub beyond: bool,
}

// ── 1. Legacy Primary SR Ruler (sr_ruler_v3) ──────────────────────────────────

struct SrMeansTable {
    general: Vec<f64>,
    skillsets: HashMap<String, Vec<f64>>,
}

fn sr_means() -> &'static SrMeansTable {
    static CACHE: OnceLock<SrMeansTable> = OnceLock::new();
    CACHE.get_or_init(|| {
        let v: Value = serde_json::from_str(SR_MEANS_JSON).expect("sr_means.json");
        let gen: Vec<f64> = DAN_ORDER.iter().map(|&d| v["general"][d].as_f64().unwrap_or(1.0)).collect();
        let mut skillsets = HashMap::new();
        if let Some(obj) = v["skillsets"].as_object() {
            for (k, val) in obj {
                let row: Vec<f64> = DAN_ORDER
                    .iter()
                    .enumerate()
                    .map(|(i, &d)| val[d].as_f64().unwrap_or(gen[i]))
                    .collect();
                skillsets.insert(k.clone(), row);
            }
        }
        SrMeansTable { general: gen, skillsets }
    })
}

fn legacy_sr_to_dp(sr: f64, skillset: Option<&str>) -> f64 {
    let t = sr_means();
    let row = skillset.and_then(|s| t.skillsets.get(s)).unwrap_or(&t.general);
    let bounds = build_boundaries(row);
    interp_boundaries(sr, &bounds, 0.5, 20.99)
}

fn jack_peak_bonus(sunny: &SunnyResult, family: &str) -> f64 {
    if family != "jack" || sunny.total_notes_eff > 15_000 {
        return 0.0;
    }
    let (start, scale, cap) = if sunny.sr >= 11.0 {
        (64.5, 0.031, if sunny.sr < 12.0 { 0.35 } else { 0.20 })
    } else if sunny.sr >= 9.0 {
        (58.0, 0.020, 0.25)
    } else if sunny.sr >= 7.0 {
        (50.0, 0.020, 0.30)
    } else {
        (48.0, 0.015, 0.20)
    };
    ((sunny.jbar_max - start).max(0.0) * scale).min(cap)
}

pub fn estimate_reform_legacy(
    sunny: &SunnyResult,
    features: &Features,
    family: &str,
    family_conf: f64,
    msd: Option<&MsdScores>,
) -> ReformEstimate {
    let sr = sunny.sr;
    let fam_to_skill = |f: &str| match f {
        "jack" => Some("jack"),
        "speed" | "stream" => Some("speed"),
        "stamina" => Some("stamina"),
        "tech" => Some("tech"),
        _ => None,
    };
    let mut ruler = if family_conf >= 0.50 { fam_to_skill(family) } else { None };
    let pbar_taper = if sunny.pbar_max > 55.0 { ((65.0 - sunny.pbar_max) / 10.0).clamp(0.0, 1.0) } else { 1.0 };
    let sr_taper = if sr > 10.5 { ((11.5 - sr) / 1.0).clamp(0.0, 1.0) } else { 1.0 };
    let sj_taper = pbar_taper * sr_taper;
    let is_speedjack = sunny.jbar_max >= 70.0 && sunny.jbar_share >= 0.55 && sj_taper > 0.0;

    let mut corrections = Vec::new();
    let mut dp: f64;
    if is_speedjack {
        let jb = jack_peak_bonus(sunny, "jack");
        let extra = ((sunny.jbar_max - 72.0).max(0.0) * 0.060).min(0.65) * sj_taper;
        let tot = jb + extra;
        dp = legacy_sr_to_dp(sr + tot, Some("jack"));
        ruler = Some("jack");
        corrections.push(format!("speedjack_rescue:+{tot:.3}"));
    } else {
        let jb = jack_peak_bonus(sunny, family);
        let mut sb = 0.0;
        if family == "stamina" && features.bpm >= 240.0 && features.duration_s >= 120.0 {
            let chord = features.jump_ratio + features.hand_ratio + features.quad_ratio;
            if features.stream_purity >= 0.40 && chord <= 0.40 && features.density_cv <= 0.30 {
                sb = ((features.bpm - 240.0) * 0.005).min(0.20);
                let dp_no = legacy_sr_to_dp(sr + jb, ruler);
                for _ in 0..3 {
                    let dp_yes = legacy_sr_to_dp(sr + jb + sb, ruler);
                    if (dp_yes as i32) - (dp_no as i32) >= 2 {
                        sb = (sb * 0.5 * 10000.0).round() / 10000.0;
                    } else {
                        break;
                    }
                }
            }
        }
        if jb > 0.0 {
            corrections.push(format!("jack_peak_bonus:+{jb:.3}"));
        }
        if sb > 0.0 {
            corrections.push(format!("stamina_rescue:+{sb:.3}"));
        }
        dp = legacy_sr_to_dp(sr + jb + sb, ruler);
    }

    // Post-merge marathon penalty
    if features.duration_s > 300.0 {
        if let Some(m) = msd {
            let roles = [
                m.jackspeed.max(m.chordjack),
                m.stream.max(m.jumpstream),
                0.7 * m.stamina + 0.3 * m.handstream,
                m.technical,
            ];
            let sum: f64 = roles.iter().sum();
            let top = roles.into_iter().fold(0.0_f64, f64::max);
            if sum > 0.0 && top / sum < 0.45 {
                let taper = if sr < 6.5 { 1.0 } else if sr >= 7.0 { 0.0 } else { (7.0 - sr) / 0.5 };
                let pen = (((features.duration_s - 300.0) / 60.0) * 0.080).min(0.65) * taper;
                if pen > 0.001 {
                    dp = (dp - pen).max(1.0);
                    corrections.push(format!("marathon_penalty:-{pen:.3}"));
                }
            }
        }
    }

    let ln_mult = if features.ln_ratio <= 0.18 { 1.0 } else if features.ln_ratio <= 0.35 { 0.75 } else if features.ln_ratio <= 0.55 { 0.45 } else { 0.15 };
    let note_conf = (features.note_count as f64 / 200.0).min(1.0);
    let conf = ((family_conf * ln_mult * note_conf).min(1.0) * 1000.0).round() / 1000.0;
    let dp = (dp.clamp(0.5, 20.99) * 100.0).round() / 100.0;
    let (label, short) = dp_to_label(dp);
    let sublevel = dp_to_sublevel_inclusive(dp);

    ReformEstimate {
        engine: "sr_ruler_v3",
        dp,
        label: label.to_string(),
        short: short.to_string(),
        sublevel: sublevel.to_string(),
        confidence: conf,
        ruler_used: ruler.unwrap_or("general").to_string(),
        beyond: dp > 20.5,
        corrections,
        detail: format!("SR {:.2} · ruler {}", sr, ruler.unwrap_or("general")),
    }
}

// ── 2. ISOR Engine (triangulation + lin_base + dual-band RBF Ridge + P2 + anchors) ──

struct RidgeModel {
    lin_base: HashMap<String, [f64; 4]>,
    lin_blend_k: f64,
    lin_blend_x0: f64,
    high_mean: Vec<f64>,
    high_scale: Vec<f64>,
    high_beta: Vec<f64>,
    high_intercept: f64,
    low_mean: Vec<f64>,
    low_scale: Vec<f64>,
    low_beta: Vec<f64>,
    low_intercept: f64,
    rbf_low: Option<(Vec<f64>, Vec<f64>, Vec<Vec<f64>>, f64, Vec<f64>, f64)>,
    low_entropy: bool,
    p2: Option<(Vec<String>, f64, (Vec<f64>, Vec<f64>, Vec<f64>), (Vec<f64>, Vec<f64>, Vec<f64>))>,
    anchors: Option<(Vec<f64>, f64, Vec<f64>)>,
}

fn ridge_model() -> Option<&'static RidgeModel> {
    static CACHE: OnceLock<Option<RidgeModel>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let v: Value = serde_json::from_str(RIDGE_MODEL_JSON).ok()?;
            if !v["dual"].as_bool().unwrap_or(false) {
                return None;
            }
            let fvec = |val: &Value| -> Vec<f64> {
                val.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default()
            };
            let mut lin_base = HashMap::new();
            if let Some(obj) = v["lin_base"].as_object() {
                for (k, arr) in obj {
                    let fv = fvec(arr);
                    if fv.len() == 4 {
                        lin_base.insert(k.clone(), [fv[0], fv[1], fv[2], fv[3]]);
                    }
                }
            }
            let rbf_low = v.get("rbf_low").and_then(|r| {
                let centers: Vec<Vec<f64>> = r["centers"].as_array()?.iter().map(fvec).collect();
                Some((
                    fvec(&r["mean"]),
                    fvec(&r["scale"]),
                    centers,
                    r["gamma"].as_f64()?,
                    fvec(&r["beta"]),
                    r["beta0"].as_f64().unwrap_or(0.0),
                ))
            });
            let p2 = v.get("p2").and_then(|q| {
                let keys = q["texture_keys"].as_array()?.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
                let alpha = q["alpha"].as_f64().unwrap_or(0.0);
                let mid = (fvec(&q["mid"]["mean"]), fvec(&q["mid"]["scale"]), fvec(&q["mid"]["beta"]));
                let gate = (fvec(&q["gate"]["mean"]), fvec(&q["gate"]["scale"]), fvec(&q["gate"]["beta"]));
                Some((keys, alpha, mid, gate))
            });
            let anchors = v.get("anchors").and_then(|a| {
                Some((fvec(&a["centers"]), a["w"].as_f64().unwrap_or(0.5), fvec(&a["coef"])))
            });
            Some(RidgeModel {
                lin_base,
                lin_blend_k: v["lin_blend"]["k"].as_f64().unwrap_or(4.0),
                lin_blend_x0: v["lin_blend"]["x0"].as_f64().unwrap_or(10.0),
                high_mean: fvec(&v["high"]["mean"]),
                high_scale: fvec(&v["high"]["scale"]),
                high_beta: fvec(&v["high"]["beta"]),
                high_intercept: v["high"]["intercept"].as_f64().unwrap_or(0.0),
                low_mean: fvec(&v["low"]["mean"]),
                low_scale: fvec(&v["low"]["scale"]),
                low_beta: fvec(&v["low"]["beta"]),
                low_intercept: v["low"]["intercept"].as_f64().unwrap_or(0.0),
                rbf_low,
                low_entropy: v["low_entropy"].as_bool().unwrap_or(false),
                p2,
                anchors,
            })
        })
        .as_ref()
}

const ISOR_SR_JACK: [f64; 20] = [2.34, 2.35, 3.17, 3.48, 3.98, 4.75, 4.97, 5.84, 5.85, 6.30, 6.45, 6.78, 6.95, 7.85, 8.76, 9.35, 10.38, 10.96, 12.27, 13.13];
const ISOR_SR_SPEED: [f64; 20] = [2.94, 3.50, 3.78, 4.16, 4.86, 5.10, 5.25, 5.45, 5.70, 6.00, 6.55, 6.80, 7.45, 7.76, 9.16, 9.55, 10.05, 10.67, 11.16, 12.05];
const ISOR_SR_STAM: [f64; 20] = [3.38, 3.48, 3.79, 4.69, 5.23, 5.65, 5.75, 6.15, 6.26, 6.45, 6.58, 6.88, 7.35, 7.85, 8.92, 9.60, 9.96, 10.81, 11.66, 12.41];
const ISOR_SR_TECH: [f64; 20] = [2.84, 3.08, 3.09, 3.90, 4.18, 4.50, 5.43, 5.69, 6.31, 6.55, 6.62, 6.85, 7.30, 8.17, 9.22, 9.60, 10.25, 10.64, 11.69, 12.10];
const ISOR_SR_GEN: [f64; 20] = [2.94, 3.23, 3.51, 4.16, 4.71, 5.12, 5.36, 5.80, 6.00, 6.25, 6.50, 6.80, 7.35, 7.85, 9.00, 9.40, 10.13, 10.74, 11.68, 12.25];

const ISOR_MSD: [f64; 20] = [13.5, 15.5, 16.8, 18.5, 20.5, 22.0, 23.5, 24.8, 25.8, 26.8, 27.5, 28.5, 30.5, 33.0, 36.0, 37.8, 40.5, 43.5, 46.5, 50.0];

fn isor_choke_ruler(sk: &str) -> Vec<(f64, f64, usize)> {
    static CACHE: OnceLock<HashMap<&'static str, Vec<(f64, f64, usize)>>> = OnceLock::new();
    let map = CACHE.get_or_init(|| {
        let mut m = HashMap::new();
        let raw: [(&'static str, [f64; 20]); 5] = [
            ("speed", [11.5, 13.0, 14.5, 16.0, 18.0, 18.5, 19.2, 19.8, 20.4, 21.0, 25.2, 26.5, 28.0, 30.0, 31.8, 35.0, 36.5, 41.5, 45.0, 49.0]),
            ("stamina", [12.9, 15.4, 15.5, 17.8, 23.0, 20.6, 22.3, 23.5, 24.5, 24.0, 24.4, 25.5, 28.5, 31.4, 34.0, 38.6, 42.7, 40.3, 45.9, 50.0]),
            ("jack", [10.5, 12.0, 10.5, 13.1, 14.3, 14.4, 17.9, 19.5, 20.5, 24.8, 24.8, 26.5, 27.2, 31.0, 34.0, 35.2, 39.1, 45.0, 49.3, 53.7]),
            ("tech", [10.5, 12.0, 10.5, 13.1, 14.3, 14.4, 17.9, 19.5, 20.5, 21.8, 22.5, 23.8, 26.0, 26.8, 29.8, 36.0, 39.2, 39.3, 42.4, 46.6]),
            ("general", [11.5, 13.5, 14.5, 16.0, 18.5, 19.5, 20.5, 21.5, 22.5, 22.8, 24.2, 25.0, 27.0, 30.0, 32.5, 35.5, 38.5, 42.0, 46.0, 50.5]),
        ];
        for (k, vals) in raw {
            let mono = pava_strict(&vals);
            m.insert(k, build_boundaries(&mono));
        }
        m
    });
    map.get(sk).or_else(|| map.get("general")).cloned().unwrap_or_default()
}

fn isor_interp(val: f64, bounds: &[(f64, f64, usize)]) -> f64 {
    if val < bounds[0].0 {
        let t = ((val - (bounds[0].0 - 1.0)) / 1.0).max(0.0);
        return 1.0 + t * 0.20;
    }
    let last = bounds[bounds.len() - 1];
    if val >= last.1 {
        return 20.99;
    }
    for &(lo, hi, dp_int) in bounds {
        if val >= lo && val < hi {
            let t = (val - lo) / (hi - lo).max(1e-6);
            return dp_int as f64 + t;
        }
    }
    20.0
}

fn isor_sr_means(sk: &str) -> &'static [f64; 20] {
    match sk {
        "jack" => &ISOR_SR_JACK,
        "speed" => &ISOR_SR_SPEED,
        "stamina" => &ISOR_SR_STAM,
        "tech" => &ISOR_SR_TECH,
        _ => &ISOR_SR_GEN,
    }
}

fn ridge_feature_vector(
    bio: &BioResult,
    msd: &MsdScores,
    sunny: &SunnyResult,
    features: &Features,
    choke: &ChokeInfo,
    dp_sr: f64,
    dp_choke: f64,
    dp_msd: f64,
    mod_sr: f64,
) -> Vec<f64> {
    let mut v = Vec::with_capacity(98);
    // 7 stream aggregates
    for i in 0..7 {
        v.push(bio.summaries[i].aggregate);
    }
    let speed_agg = bio.summaries[0].aggregate;
    let jack_agg = bio.summaries[2].aggregate;
    let chordjack_agg = bio.summaries[3].aggregate;
    let stamina_agg = bio.summaries[5].aggregate;
    let log_raw = (1.0 + bio.raw_agg.max(0.0)).ln();
    v.push(log_raw);
    let st = &bio.stats;
    v.extend_from_slice(&[
        st.chord_rate, st.three_rate, st.overlap_rate, st.rotation_rate,
        st.fast_jack_rate, st.anchor_rate, st.hand_bias, st.avg_nps, st.active_duration_s,
    ]);
    // 7 stream q97
    for i in 0..7 {
        v.push(bio.summaries[i].q97);
    }
    // 4 msd role shares
    let r_jack = msd.jackspeed.max(msd.chordjack);
    let r_speed = msd.stream.max(msd.jumpstream);
    let r_stam = 0.7 * msd.stamina + 0.3 * msd.handstream;
    let r_tech = msd.technical;
    let r_tot = (r_jack + r_speed + r_stam + r_tech).max(1e-9);
    v.extend_from_slice(&[r_jack / r_tot, r_speed / r_tot, r_stam / r_tot, r_tech / r_tot]);
    // 4 sunny strains
    v.extend_from_slice(&[sunny.jbar_max, sunny.pbar_max, sunny.xbar_max, sunny.abar_mean]);
    // 8 msd raw
    v.extend_from_slice(&[
        msd.overall, msd.stream, msd.jumpstream, msd.handstream,
        msd.stamina, msd.jackspeed, msd.chordjack, msd.technical,
    ]);
    let purity = features.stream_purity;
    // 7 + 8 interactions
    v.extend_from_slice(&[
        st.chord_rate * st.fast_jack_rate,
        st.overlap_rate * st.rotation_rate,
        jack_agg / (chordjack_agg + 1e-6),
        speed_agg * purity,
        st.anchor_imbalance,
        st.peak_to_sustain_gap,
        st.break_density,
        st.fast_jack_rate * (100.0 / (st.same_hand_q10 + 10.0)),
        st.rotation_rate * features.timing_irregularity,
        choke.burst_ratio * st.peak_to_sustain_gap,
        st.avg_nps * features.duration_s / 60.0,
        features.quad_ratio * features.hand_ratio,
        st.rotation_rate * (1.0 - st.overlap_rate),
        choke.choke_10s_nps / (st.avg_nps + 1.0),
        (dp_sr - dp_msd).abs(),
    ]);
    // 12 non-linear cross-projections
    v.extend_from_slice(&[
        log_raw.max(0.0).sqrt(),
        log_raw * log_raw,
        sunny.sr / (dp_sr + 1e-6),
        dp_choke / (dp_msd + 1e-6),
        mod_sr - sunny.sr,
        (dp_sr + dp_choke + dp_msd) / 3.0,
        (dp_msd - dp_sr).max(0.0),
        (dp_sr - dp_msd).max(0.0),
        (dp_choke - dp_sr).max(0.0),
        (sunny.jbar_max - sunny.pbar_max).abs(),
        sunny.jbar_max / (sunny.pbar_max + 1e-6),
        msd.overall / (sunny.sr * 3.5 + 1e-6),
    ]);
    // 6 fatigue / high-BPM features
    let bpm_excess = (features.bpm - 240.0).max(0.0) / 100.0;
    v.extend_from_slice(&[
        bpm_excess,
        bpm_excess * stamina_agg,
        bpm_excess * speed_agg,
        stamina_agg / (dp_choke + 1e-6),
        jack_agg / (dp_choke + 1e-6),
        speed_agg / (dp_sr + 1e-6),
    ]);
    // 4 rate-mod / duration stamina features
    v.extend_from_slice(&[
        (dp_choke - dp_sr) * purity,
        (dp_msd - dp_sr) * purity,
        (1.0 + features.duration_s.max(0.0)).ln() / 181.0_f64.ln(),
        features.bpm / (st.avg_nps * 12.0 + 1e-6),
    ]);
    // 5 subrank scalars + q10 norm
    v.extend_from_slice(&[
        dp_sr, dp_choke, dp_msd, mod_sr, sunny.sr,
        ((st.same_hand_q10 - 60.0) / 40.0).clamp(0.0, 1.0),
    ]);
    // 15 sustain_v1 keys
    v.extend_from_slice(&[
        st.nps1k_q50, st.nps1k_q75, st.nps1k_q90,
        st.nps4k_q50, st.nps4k_q75, st.nps4k_q90,
        st.nps1k_flatness, st.log_nps1k_mean,
        st.dt_row_q25, st.dt_row_q50, st.dt_row_q75,
        st.dt_hand_q25, st.dt_hand_median,
        st.dt_same_q25, st.dt_same_median,
    ]);
    let _ = STREAM_NAMES;
    v
}

pub fn estimate_reform_isor(
    sunny: &SunnyResult,
    features: &Features,
    choke: &ChokeInfo,
    bio: &BioResult,
    entropy: f64,
    msd: Option<&MsdScores>,
    routing_family: &str,
    display_conf: f64,
) -> ReformEstimate {
    let raw_sr = sunny.sr;
    let burst_act = sigmoid(choke.burst_ratio, 5.0, 1.35);
    let jbar_int = sigmoid(sunny.jbar_max, 0.08, 60.0);
    let mut delta_burst = 0.08 * burst_act * jbar_int;

    let fam_lower = routing_family.to_ascii_lowercase();
    let jack_fam = if matches!(fam_lower.as_str(), "jack" | "tech" | "hybrid") { 1.0 } else { 0.0 };
    let jack_gate = jack_fam * sigmoid(sunny.jbar_max, 0.5, 55.0);
    let jack_factor = sigmoid(sunny.jbar_max, 0.10, 70.0);
    let mut delta_jack = 0.05 * jack_factor * (choke.jack_burst_density * 2.0).min(1.0) * jack_gate;

    let fatigue_spike = (0.40 * sigmoid(raw_sr, 2.0, 9.7) * softplus(1.15 - choke.burst_ratio, 20.0)).min(0.06);
    let mara_sig = sigmoid(features.duration_s, 0.02, 200.0);
    let cv_pen = 1.0 - (features.density_cv / 0.4).min(1.0);
    let delta_fatigue = (fatigue_spike + 0.08 * mara_sig * cv_pen).min(0.12);

    let mut delta_bpm = 0.06 * sigmoid(features.stream_purity, 20.0, 0.85) * sigmoid(features.bpm, 0.08, 200.0);
    let taper = (1.0 - (raw_sr - 9.0).max(0.0) * 0.12).max(0.25);
    delta_burst *= taper;
    delta_jack *= taper;
    delta_bpm *= taper;

    let mod_sr = raw_sr * (1.0 + delta_burst + delta_jack + delta_bpm - delta_fatigue);

    // Skillset routing weights
    let jbar_g = sigmoid(sunny.jbar_max, 0.5, 55.0);
    let jd_g = sigmoid(features.jack_density, 40.0, 0.15);
    let mut sk_w: Vec<(&'static str, f64)> = if fam_lower.contains("jack") {
        vec![("jack", 1.0)]
    } else if fam_lower.contains("tech") {
        vec![("jack", jbar_g), ("tech", 1.0 - jbar_g)]
    } else {
        let rescue = 1.0 - (1.0 - jbar_g) * (1.0 - jd_g);
        let (lo, thr) = if fam_lower == "stream" || fam_lower == "speed" {
            ("speed", 0.35)
        } else if fam_lower == "chordstream" || fam_lower == "stamina" {
            ("speed", 0.25)
        } else {
            ("general", 0.35)
        };
        let t = sigmoid(features.jump_ratio, 12.0, thr);
        vec![(lo, (1.0 - t) * (1.0 - rescue)), ("stamina", t * (1.0 - rescue)), ("jack", rescue)]
    };
    let tot_w: f64 = sk_w.iter().map(|p| p.1).sum();
    if tot_w <= 1e-9 {
        sk_w = vec![("general", 1.0)];
    } else {
        for p in &mut sk_w {
            p.1 /= tot_w;
        }
    }
    let sk_key = sk_w.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|p| p.0).unwrap_or("general");

    let mut dp_sr = 0.0;
    let mut dp_choke = 0.0;
    for &(k, wk) in &sk_w {
        if wk <= 1e-9 {
            continue;
        }
        let srb = build_boundaries(isor_sr_means(k));
        let chb = isor_choke_ruler(k);
        dp_sr += wk * isor_interp(mod_sr, &srb);
        dp_choke += wk * isor_interp(choke.choke_10s_nps, &chb);
    }

    let (dp_msd, has_msd) = if let Some(m) = msd {
        if m.overall > 0.0 {
            let mb = build_boundaries(&ISOR_MSD);
            (isor_interp(m.overall, &mb), true)
        } else {
            (dp_sr, false)
        }
    } else {
        (dp_sr, false)
    };

    let (w_sr, w_choke, w_msd) = if has_msd {
        let choke_flat = sigmoid(13.0 - choke.choke_10s_nps, 1.0, 0.0);
        let sr_sig = sigmoid(raw_sr - 3.0, 2.0, 0.0);
        let ws = (0.50 + 0.25 * choke_flat * sr_sig).min(0.80);
        let dis = sigmoid((dp_sr - dp_choke).abs() - 1.2, 2.0, 0.0);
        let wm = (0.20 + 0.15 * dis).min(0.35);
        let wc = (1.0 - ws - wm).max(0.05);
        let tot = ws + wc + wm;
        (ws / tot, wc / tot, wm / tot)
    } else {
        (0.60, 0.40, 0.0)
    };

    let mut tri_dp = w_sr * dp_sr + w_choke * dp_choke + w_msd * dp_msd;
    let low_g = sigmoid(4.5 - tri_dp, 4.0, 0.0);
    let low_d = sigmoid(16.0 - choke.choke_10s_nps, 0.5, 2.0);
    tri_dp = (tri_dp - 0.20 * low_g * low_d * (tri_dp - 1.5).max(0.0)).max(1.0);

    let win = sigmoid(tri_dp - 9.8, 8.0, 0.0) * sigmoid(12.8 - tri_dp, 8.0, 0.0);
    let alpha_sig = sigmoid(choke.choke_10s_nps, 3.0, 25.2) * sigmoid(features.hand_ratio, 20.0, 0.15);
    let beta_sig = sigmoid(choke.choke_10s_nps, 3.0, 27.2);
    let chord_sig = sigmoid(features.hand_ratio, 25.0, 0.12) - 0.5;
    tri_dp += win * (0.20 * alpha_sig + 0.25 * beta_sig + 0.35 * chord_sig);
    tri_dp = (tri_dp * 100.0).round() / 100.0;

    let mut base = tri_dp;
    let mut corrections = Vec::new();
    if let Some(rm) = ridge_model() {
        if let Some(coef) = rm.lin_base.get(sk_key).or_else(|| rm.lin_base.get("general")) {
            let base_lin = coef[0] + coef[1] * dp_sr + coef[2] * dp_choke + coef[3] * dp_msd;
            let w = sigmoid(tri_dp, rm.lin_blend_k, rm.lin_blend_x0);
            base = w * base_lin + (1.0 - w) * tri_dp;
        }
    }

    // Top-scale cosine gate
    if base > 18.8 {
        let gt = ((base - 18.8) / 0.4).min(1.0);
        let gt = 0.5 * (1.0 - (std::f64::consts::PI * gt).cos());
        let lift = (20.2 - dp_sr).max(0.0).min(0.6);
        base = gt * (dp_sr + lift) + (1.0 - gt) * base;
    }

    let mut final_dp = base;
    if let (Some(rm), Some(m)) = (ridge_model(), msd) {
        if features.ln_ratio <= 0.18 && base >= 1.2 {
            let v = ridge_feature_vector(bio, m, sunny, features, choke, dp_sr, dp_choke, dp_msd, mod_sr);
            if v.len() == rm.high_beta.len() {
                let mut corr_h = rm.high_intercept;
                for i in 0..v.len() {
                    let s = if rm.high_scale[i].abs() > 1e-12 { rm.high_scale[i] } else { 1.0 };
                    corr_h += ((v[i] - rm.high_mean[i]) / s) * rm.high_beta[i];
                }
                corr_h = corr_h.clamp(-1.0, 1.0);

                let corr_l = if let Some((ref mu, ref sd, ref centers, gamma, ref beta, b0)) = rm.rbf_low {
                    let mut vl = v.clone();
                    if rm.low_entropy && vl.len() + 1 == mu.len() {
                        vl.push(entropy);
                    }
                    if vl.len() == mu.len() {
                        let z: Vec<f64> = (0..vl.len()).map(|i| (vl[i] - mu[i]) / if sd[i].abs() > 1e-12 { sd[i] } else { 1.0 }).collect();
                        let mut acc = b0;
                        for (i, &zv) in z.iter().enumerate() {
                            acc += zv * beta[i];
                        }
                        for (ci, center) in centers.iter().enumerate() {
                            let d2: f64 = z.iter().zip(center.iter()).map(|(a, b)| (a - b) * (a - b)).sum();
                            acc += (-gamma * d2).exp() * beta[z.len() + ci];
                        }
                        acc.clamp(-1.0, 1.0)
                    } else {
                        0.0
                    }
                } else if v.len() == rm.low_beta.len() {
                    let mut acc = rm.low_intercept;
                    for i in 0..v.len() {
                        let s = if rm.low_scale[i].abs() > 1e-12 { rm.low_scale[i] } else { 1.0 };
                        acc += ((v[i] - rm.low_mean[i]) / s) * rm.low_beta[i];
                    }
                    acc.clamp(-1.0, 1.0)
                } else {
                    0.0
                };

                // P2 overrated-population head
                if let Some((ref tkeys, alpha, (ref mm, ref ms, ref mb), (ref gm, ref gs, ref gb))) = rm.p2 {
                    if alpha > 0.0 {
                        let mut vx = v.clone();
                        for tk in tkeys {
                            vx.push(features.get(tk));
                        }
                        if vx.len() == mm.len() && mb.len() == vx.len() + 1 {
                            let mut cm = mb[vx.len()];
                            for i in 0..vx.len() {
                                cm += ((vx[i] - mm[i]) / if ms[i].abs() > 1e-12 { ms[i] } else { 1.0 }) * mb[i];
                            }
                            cm = cm.clamp(-1.0, 1.0);
                            let mut vg = vx;
                            vg.push(base);
                            vg.push(base * base / 10.0);
                            if vg.len() == gm.len() && gb.len() == vg.len() + 1 {
                                let mut lg = gb[vg.len()];
                                for i in 0..vg.len() {
                                    lg += ((vg[i] - gm[i]) / if gs[i].abs() > 1e-12 { gs[i] } else { 1.0 }) * gb[i];
                                }
                                let p = 1.0 / (1.0 + (-lg.clamp(-30.0, 30.0)).exp());
                                corr_h = (1.0 - alpha * p) * corr_h + alpha * p * cm;
                            }
                        }
                    }
                }

                let gate = sigmoid(base, 4.0, 10.0);
                let corr = gate * corr_h + (1.0 - gate) * corr_l;
                final_dp = base + corr;
                corrections.push(format!("ridge:{corr:+.3}"));
            }
        }
    }

    final_dp = final_dp.min(20.99);
    if let Some(rm) = ridge_model() {
        if let Some((ref centers, w, ref coefs)) = rm.anchors {
            let mut h = 0.0;
            for (&c, &a) in centers.iter().zip(coefs.iter()) {
                h += a * (-((base - c) / w).powi(2)).exp();
            }
            if h.abs() > 0.001 {
                corrections.push(format!("anchor:{h:+.3}"));
            }
            final_dp = (final_dp + h).clamp(0.0, 20.99);
        }
    }

    let dp = (final_dp.clamp(0.0, 20.99) * 100.0).round() / 100.0;
    let (label, short) = dp_to_label(dp);
    let sublevel = dp_to_sublevel_inclusive(dp);

    ReformEstimate {
        engine: "isor",
        dp,
        label: label.to_string(),
        short: short.to_string(),
        sublevel: sublevel.to_string(),
        confidence: (display_conf.clamp(0.0, 1.0) * 1000.0).round() / 1000.0,
        ruler_used: sk_key.to_string(),
        beyond: dp > 20.5,
        corrections,
        detail: format!("dp_sr {dp_sr:.2} · choke {dp_choke:.2} · msd {dp_msd:.2}"),
    }
}

// ── 3. MinaCalc Role-Based Estimator (minacalc_roles_v2) ──────────────────────

pub fn estimate_reform_minacalc(msd: &MsdScores, features: &Features) -> Option<MinaCalcRoleEstimate> {
    static SCALES: OnceLock<Option<Value>> = OnceLock::new();
    let data = SCALES.get_or_init(|| serde_json::from_str(ROLE_SCALES_JSON).ok()).as_ref()?;
    let thresholds = data["thresholds"].as_object()?;
    let scales = data["scales"].as_object()?;

    let rs: [(&str, f64); 4] = [
        ("jack", msd.jackspeed.max(msd.chordjack)),
        ("speed", msd.stream.max(msd.jumpstream)),
        ("tech", msd.technical),
        ("stamina", 0.7 * msd.stamina + 0.3 * msd.handstream),
    ];

    let band_pos = |val: f64, lo: f64, center: f64, hi: f64| -> f64 {
        let p = if val <= center {
            0.5 * (val - lo) / (center - lo).max(0.001)
        } else {
            0.5 + 0.5 * (val - center) / (hi - center).max(0.001)
        };
        p.clamp(0.0, 1.0)
    };
    let anchor_q = |n: i64, flag: &str, disp: f64| -> f64 {
        if n < 2 || flag == "weak" { 0.65 } else if flag == "dispersed" || disp > 3.0 { 0.80 } else { 1.0 }
    };

    let mut role_dans = Vec::new();
    for &(role, val) in &rs {
        let Some(rt) = thresholds.get(role).and_then(Value::as_object) else { continue };
        let mut bands = Vec::new();
        for &d in &DAN_ORDER {
            if let Some(t) = rt.get(d) {
                bands.push((
                    d,
                    t["lower"].as_f64().unwrap_or(0.0),
                    t["center"].as_f64().unwrap_or(0.0),
                    t["upper"].as_f64().unwrap_or(0.0),
                    t["sample_count"].as_i64().unwrap_or(1),
                    t["risk_flag"].as_str().unwrap_or("weak"),
                    t["dispersion"].as_f64().unwrap_or(0.0),
                ));
            }
        }
        if bands.is_empty() {
            continue;
        }
        let containing: Vec<_> = bands.iter().filter(|b| val >= b.1 && val <= b.3).collect();
        let (dan, pos, conf) = if containing.len() == 1 {
            let b = containing[0];
            let p = band_pos(val, b.1, b.2, b.3);
            let hw = ((b.3 - b.1) * 0.5).max(0.001);
            let bc = (1.0 - (val - b.2).abs() / hw).clamp(0.0, 1.0);
            (b.0, p, bc * anchor_q(b.4, b.5, b.6))
        } else if containing.len() > 1 {
            let b = containing.iter().min_by(|a, b| (val - a.2).abs().total_cmp(&(val - b.2).abs())).unwrap();
            let p = band_pos(val, b.1, b.2, b.3);
            let hw = ((b.3 - b.1) * 0.5).max(0.001);
            let bc = (1.0 - (val - b.2).abs() / hw).clamp(0.0, 1.0);
            (b.0, p, bc * anchor_q(b.4, b.5, b.6) * 0.70)
        } else {
            let b = bands.iter().min_by(|a, b| (val - a.2).abs().total_cmp(&(val - b.2).abs())).unwrap();
            let p = band_pos(val, b.1, b.2, b.3);
            let hw = ((b.3 - b.1) * 0.5).max(0.001);
            let bc = (1.0 - (val - b.2).abs() / hw).clamp(0.0, 1.0) * 0.5;
            (b.0, p, bc * anchor_q(b.4, b.5, b.6))
        };
        role_dans.push(RoleDan {
            role: role.to_string(),
            dan: dan.to_string(),
            label: dan_display(dan).to_string(),
            sublevel: sublevel_strict(pos).to_string(),
            position: (pos * 1000.0).round() / 1000.0,
            confidence: (conf * 1000.0).round() / 1000.0,
            msd: (val * 100.0).round() / 100.0,
        });
    }
    if role_dans.is_empty() {
        return None;
    }

    // Primary role enhanced
    let mut combined: HashMap<&str, f64> = HashMap::new();
    for rd in &role_dans {
        let max_anchor = scales
            .get(&rd.role)
            .and_then(Value::as_object)
            .map(|o| o.values().filter_map(|e| e["role_score"].as_f64()).fold(1.0_f64, f64::max))
            .unwrap_or(1.0);
        let norm = rd.msd / max_anchor.max(0.001);
        let mut score = norm * (0.1 + 0.9 * rd.confidence);
        let bonus = match rd.role.as_str() {
            "jack" if features.jack_density > 0.10 => 0.15,
            "speed" if features.stream_purity > 0.65 => 0.15,
            "stamina" if features.stamina_index > 0.50 => 0.10,
            "tech" if features.pattern_irregularity > 0.10 => 0.10,
            _ => 0.0,
        };
        score += bonus;
        combined.insert(rd.role.as_str(), score);
    }
    let max_non_jack = rs.iter().filter(|p| p.0 != "jack").map(|p| p.1).fold(0.0_f64, f64::max);
    if max_non_jack > rs[0].1 + 6.0 {
        if let Some(rd) = role_dans.iter().find(|r| r.role == "jack") {
            let max_anchor = scales.get("jack").and_then(Value::as_object)
                .map(|o| o.values().filter_map(|e| e["role_score"].as_f64()).fold(1.0_f64, f64::max)).unwrap_or(1.0);
            combined.insert("jack", (rd.msd / max_anchor.max(0.001)) * (0.1 + 0.9 * rd.confidence));
        }
    }
    let primary = combined
        .iter()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(&k, _)| k)
        .unwrap_or("jack");
    let primary_rd = role_dans.iter().find(|r| r.role == primary)?;

    // Structural microshift
    let mut shift = 0.0_f64;
    match primary {
        "jack" => {
            if features.jack_density > 0.25 { shift += 0.25; }
            else if features.jack_density > 0.15 && features.chord_complexity < 0.10 { shift += 0.15; }
            if features.jack_density < 0.03 { shift -= 0.25; }
            if features.jack_ratio >= 0.55 {
                shift += (features.density_cv.min(1.0) * 0.45 * features.jack_ratio).min(0.25);
            }
        }
        "speed" => {
            if features.stream_purity > 0.80 { shift += 0.15; }
            if features.density_cv > 0.50 { shift -= 0.20; }
        }
        "stamina" => {
            if features.stamina_index > 0.70 { shift += 0.20; }
            if features.duration_s < 60.0 { shift -= 0.30; }
            else if features.duration_s < 90.0 { shift -= 0.10; }
        }
        "tech" => {
            if features.pattern_irregularity > 0.15 { shift += 0.15; }
            if features.transition_var > 0.65 { shift += 0.10; }
        }
        _ => {}
    }
    shift = shift.clamp(-0.5, 0.5);

    let eff = dan_index(&primary_rd.dan) as f64 + primary_rd.position + shift;
    let adj_idx = (eff.floor() as isize).clamp(0, (DAN_ORDER.len() - 1) as isize) as usize;
    let adj_pos = (eff - eff.floor()).clamp(0.0, 0.99);
    let adj_dan = DAN_ORDER[adj_idx];

    // Composite dan
    let mut sorted_roles: Vec<_> = role_dans.iter().map(|r| (dan_index(&r.dan), r.position, r.confidence, r.role.as_str())).collect();
    sorted_roles.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let bottom = sorted_roles[0];
    let top_idx = sorted_roles[sorted_roles.len() - 1].0;
    let spread = top_idx.saturating_sub(bottom.0);
    let is_generalist = spread <= 1;
    let comp_idx = if spread <= 2 {
        let tw: f64 = sorted_roles.iter().map(|e| e.2.max(0.05)).sum();
        let wi: f64 = sorted_roles.iter().map(|e| (e.0 as f64 + e.1) * e.2.max(0.05)).sum();
        (wi / tw).round() as usize
    } else {
        let best = sorted_roles.iter().max_by(|a, b| a.2.total_cmp(&b.2)).unwrap();
        if spread >= 5 { best.0.saturating_sub(1) } else { best.0 }
    }
    .min(DAN_ORDER.len() - 1);
    let composite_dan = DAN_ORDER[comp_idx];

    let use_comp = primary_rd.confidence < 0.5 && comp_idx == 7 && adj_idx <= 5;
    let final_dan = if use_comp { composite_dan } else { adj_dan };
    let final_pos = if use_comp { 0.5 } else { adj_pos };
    let final_idx = dan_index(final_dan);

    let agreeing = role_dans.iter().filter(|r| (dan_index(&r.dan) as isize - final_idx as isize).abs() <= 1).count();
    let agree_conf = agreeing as f64 / role_dans.len().max(1) as f64;
    let struct_mod = match primary {
        "jack" if features.jack_density < 0.03 => 0.60,
        "jack" if features.jack_density < 0.06 => 0.80,
        "speed" if features.stream_purity < 0.25 => 0.70,
        "speed" if features.stream_purity < 0.40 => 0.85,
        "stamina" if features.duration_s < 50.0 => 0.70,
        "stamina" if features.stamina_index < 0.15 => 0.75,
        "tech" if features.pattern_irregularity < 0.04 => 0.80,
        _ => 1.0,
    };

    let breakdown_text = role_dans
        .iter()
        .map(|r| format!("{}:{}", r.role.chars().next().unwrap_or('?').to_ascii_uppercase(), dan_short_greek(&r.dan)))
        .collect::<Vec<_>>()
        .join(" · ");

    let dp = (((1.0 + final_idx as f64 + final_pos) * 100.0).round() / 100.0).clamp(1.0, 20.99);
    let explanation = format!("{final_dan} by {primary} dominance · {breakdown_text}");

    Some(MinaCalcRoleEstimate {
        dp,
        label: dan_display(final_dan).to_string(),
        short: final_dan.to_string(),
        sublevel: sublevel_strict(final_pos).to_string(),
        confidence: (agree_conf * struct_mod * 1000.0).round() / 1000.0,
        primary_role: primary.to_string(),
        composite_dan: composite_dan.to_string(),
        bottleneck_role: bottom.3.to_string(),
        is_generalist,
        breakdown_text,
        roles: role_dans,
        explanation,
    })
}

// ── 4. Dan Celestial (35 slots: 7 tiers × 5 ranks) ────────────────────────────

const CEL_TIERS: [&str; 7] = ["Beginner", "Intermediate", "Expert", "Mastery", "Ascension", "Transcendence", "Singularity"];
const CEL_TIER_SHORT: [&str; 7] = ["B", "Int", "E", "M", "A", "T", "S"];
const CEL_CATS: [&str; 5] = ["I", "II", "III", "IV", "V"];

fn cel_slot(dp: f64) -> (&'static str, &'static str, &'static str) {
    let idx = ((dp as isize) - 1).clamp(0, 34) as usize;
    (CEL_TIERS[idx / 5], CEL_TIER_SHORT[idx / 5], CEL_CATS[idx % 5])
}

pub fn estimate_celestial_isor(isor_dp: f64) -> Option<CelestialEstimate> {
    static BOUNDS: OnceLock<Option<Vec<(f64, f64, usize)>>> = OnceLock::new();
    let bounds = BOUNDS
        .get_or_init(|| {
            let v: Value = serde_json::from_str(CELESTIAL_RULER_JSON).ok()?;
            let means: Vec<f64> = v["slot_means"].as_array()?.iter().filter_map(Value::as_f64).collect();
            if means.len() != 35 { return None; }
            Some(build_boundaries(&means))
        })
        .as_ref()?;
    let (dp_raw, beyond, t) = if isor_dp < bounds[0].0 {
        (1.0, false, 0.0)
    } else if isor_dp >= bounds[34].1 {
        ((35.0 + (isor_dp - bounds[34].1) / 2.0).min(35.99), true, 1.0)
    } else {
        let mut res = (1.0, false, 0.5);
        for &(lo, hi, slot) in bounds {
            if isor_dp >= lo && isor_dp < hi {
                let frac = (isor_dp - lo) / (hi - lo).max(1e-6);
                res = (slot as f64 + frac, false, frac);
                break;
            }
        }
        res
    };
    let dp = dp_raw.clamp(0.5, 35.99);
    let (tier, ts, cat) = cel_slot(dp);
    Some(CelestialEstimate {
        source: "isor_ruler",
        tier: tier.to_string(),
        category: cat.to_string(),
        short: format!("{ts}-{cat}"),
        label: format!("{tier} {cat}"),
        dp: (dp * 1000.0).round() / 1000.0,
        confidence: confidence_from_frac(t),
        beyond,
    })
}

pub fn estimate_celestial_legacy(sr: f64, family: &str, msd: Option<&MsdScores>) -> Option<CelestialEstimate> {
    static PROFILES: OnceLock<Option<Value>> = OnceLock::new();
    let prof = PROFILES.get_or_init(|| serde_json::from_str(CELESTIAL_PROFILES_JSON).ok()).as_ref()?;
    let chart_type = match family {
        "jack" | "speed" | "stamina" | "tech" => Some(family),
        _ => None,
    };
    if sr > 0.0 {
        let mut means = Vec::with_capacity(35);
        let mut ok = true;
        for &tier in &CEL_TIERS {
            for &cat in &CEL_CATS {
                let slot = &prof[tier][cat];
                let gen = slot["sr_mean"].as_f64();
                let ty = chart_type.and_then(|ct| slot["sr_by_type"][ct].as_f64());
                match ty.or(gen) {
                    Some(v) if v > 0.0 => means.push(v),
                    _ => { ok = false; break; }
                }
            }
            if !ok { break; }
        }
        if ok && means.len() == 35 {
            let bounds = build_boundaries(&means);
            let dp_raw = interp_boundaries(sr, &bounds, 0.5, 35.99);
            let beyond = sr >= bounds[34].1;
            let dp = dp_raw.clamp(0.5, 35.99);
            let (tier, ts, cat) = cel_slot(dp);
            let idx = ((dp as isize) - 1).clamp(0, 34) as usize;
            let (lo, hi, _) = bounds[idx];
            let frac = ((sr - lo) / (hi - lo).max(0.001)).clamp(0.0, 1.0);
            return Some(CelestialEstimate {
                source: "legacy_sr",
                tier: tier.to_string(),
                category: cat.to_string(),
                short: format!("{ts}-{cat}"),
                label: format!("{tier} {cat}"),
                dp: (dp * 1000.0).round() / 1000.0,
                confidence: confidence_from_frac(frac),
                beyond,
            });
        }
    }
    // MSD fallback
    let m = msd?;
    if m.max_skill() < 0.5 {
        return None;
    }
    const SKILLS: [&str; 7] = ["stream", "jumpstream", "handstream", "stamina", "jackspeed", "chordjack", "technical"];
    let mut best = None::<(usize, f64, f64, f64)>;
    for (ti, &tier) in CEL_TIERS.iter().enumerate() {
        for (ci, &cat) in CEL_CATS.iter().enumerate() {
            let slot = &prof[tier][cat];
            let po = slot["overall_msd"].as_f64().unwrap_or(0.0);
            if po <= 0.0 { continue; }
            let mo = m.max_skill();
            let mut sdist = 0.0;
            let mut tw = 0.0;
            for sk in SKILLS {
                let pv = slot["skillsets"][sk].as_f64().unwrap_or(0.0);
                let mv = m.get(sk);
                let w = pv / po.max(0.001);
                sdist += w * (mv - pv).powi(2);
                tw += w;
            }
            if tw > 0.0 { sdist /= tw; }
            let dist = ((mo - po).powi(2) * 4.0 + sdist).max(0.0).sqrt();
            if best.is_none_or(|b| dist < b.1) {
                let bw = (slot["upper"].as_f64().unwrap_or(po) - slot["lower"].as_f64().unwrap_or(po)).max(0.001);
                best = Some((ti * 5 + ci, dist, po, bw));
            }
        }
    }
    let (slot_idx, dist, po, bw) = best?;
    let (tier, ts, cat) = cel_slot(slot_idx as f64 + 1.0);
    let dp = (slot_idx as f64 + 1.0 + ((m.max_skill() - po) / bw * 0.5).clamp(-0.5, 0.5)).clamp(0.5, 35.99);
    let conf = (-(dist / bw).powi(2)).exp().clamp(0.0, 1.0);
    Some(CelestialEstimate {
        source: "legacy_msd",
        tier: tier.to_string(),
        category: cat.to_string(),
        short: format!("{ts}-{cat}"),
        label: format!("{tier} {cat}"),
        dp: (dp * 1000.0).round() / 1000.0,
        confidence: (conf * 1000.0).round() / 1000.0,
        beyond: false,
    })
}

// ── 5. Dan Signicial (18 stages) ──────────────────────────────────────────────

const SIG_KEYS: [&str; 18] = [
    "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X",
    "XI", "XII", "XIII", "XIV", "LastStage", "ExtraStageI", "ExtraStageII", "ExtraStageIII",
];

fn sig_meta(key: &str) -> (&'static str, &'static str, &'static str) {
    match key {
        "I" => ("Stage I", "I", "Prelude"),
        "II" => ("Stage II", "II", "Abnormality"),
        "III" => ("Stage III", "III", "Termination"),
        "IV" => ("Stage IV", "IV", "Resuscitation"),
        "V" => ("Stage V", "V", "Disturbance"),
        "VI" => ("Stage VI", "VI", "Revitalization"),
        "VII" => ("Stage VII", "VII", "Motivation"),
        "VIII" => ("Stage VIII", "VIII", "Misfortune"),
        "IX" => ("Stage IX", "IX", "Catastrophe"),
        "X" => ("Stage X", "X", "Finale"),
        "XI" => ("Alpha", "α", ""),
        "XII" => ("Beta", "β", ""),
        "XIII" => ("Gamma", "γ", ""),
        "XIV" => ("Delta", "δ", ""),
        "LastStage" => ("Epsilon", "ε", ""),
        "ExtraStageI" => ("Zeta", "ζ", ""),
        "ExtraStageII" => ("Eta", "η", ""),
        "ExtraStageIII" => ("Theta", "θ", ""),
        _ => ("Stage I", "I", ""),
    }
}

pub fn estimate_signicial(sr: f64, family: &str, msd: Option<&MsdScores>) -> Option<SignicialEstimate> {
    static PROFILES: OnceLock<Option<Value>> = OnceLock::new();
    let prof = PROFILES.get_or_init(|| serde_json::from_str(SIGNICIAL_PROFILES_JSON).ok()).as_ref()?;
    let chart_type = match family {
        "jack" | "speed" | "stamina" | "tech" => Some(family),
        _ => None,
    };
    let mut dp = None;
    if sr > 0.0 {
        let mut pairs = Vec::new();
        for (i, &k) in SIG_KEYS.iter().enumerate() {
            let Some(slot) = prof.get(k) else { continue };
            let gen = slot["sr_mean"].as_f64();
            let val = if let Some(ct) = chart_type {
                match (slot["sr_by_type"][ct].as_f64(), gen) {
                    (Some(t), Some(g)) => Some(0.6 * t + 0.4 * g),
                    (Some(t), None) => Some(t),
                    (None, g) => g,
                }
            } else {
                gen
            };
            if let Some(v) = val.filter(|&x| x > 0.0) {
                pairs.push((v, i + 1));
            }
        }
        if pairs.len() >= 2 {
            let means: Vec<f64> = pairs.iter().map(|p| p.0).collect();
            let bounds = build_boundaries(&means);
            let mapped: Vec<(f64, f64, usize)> = bounds.into_iter().zip(pairs.iter()).map(|((lo, hi, _), p)| (lo, hi, p.1)).collect();
            dp = Some(interp_boundaries(sr, &mapped, 0.5, 18.99));
        }
    }
    if dp.is_none() {
        if let Some(m) = msd {
            let ov = m.max_skill();
            if ov >= 1.0 {
                let mut ruler = Vec::new();
                for (i, &k) in SIG_KEYS.iter().enumerate() {
                    if let Some(mv) = prof[k]["overall_msd"].as_f64().filter(|&x| x > 0.0) {
                        ruler.push((mv, i + 1));
                    }
                }
                if ruler.len() >= 2 {
                    dp = Some(msd_ruler_interp(ov, &ruler));
                }
            }
        }
    }
    let dp_raw = dp?;
    let beyond = dp_raw > 18.99;
    let dp_c = dp_raw.max(1.0);
    let idx = ((dp_c.floor() as isize) - 1).clamp(0, (SIG_KEYS.len() - 1) as isize) as usize;
    let key = SIG_KEYS[idx];
    let (label, short, subtitle) = sig_meta(key);
    Some(SignicialEstimate {
        stage_key: key.to_string(),
        label: label.to_string(),
        short: short.to_string(),
        subtitle: subtitle.to_string(),
        dp: (dp_c * 1000.0).round() / 1000.0,
        confidence: (confidence_from_dp_frac(dp_c) * 1000.0).round() / 1000.0,
        beyond,
    })
}

fn msd_ruler_interp(overall: f64, ruler: &[(f64, usize)]) -> f64 {
    if overall <= ruler[0].0 {
        return ruler[0].1 as f64;
    }
    let last = ruler[ruler.len() - 1];
    let prev = ruler[ruler.len() - 2];
    if overall >= last.0 {
        let step = last.0 - prev.0;
        return if step > 0.0 { last.1 as f64 + (overall - last.0) / step } else { last.1 as f64 };
    }
    for w in ruler.windows(2) {
        if overall >= w[0].0 && overall <= w[1].0 {
            let frac = (overall - w[0].0) / (w[1].0 - w[0].0).max(1e-9);
            return w[0].1 as f64 + frac * (w[1].1 as f64 - w[0].1 as f64);
        }
    }
    last.1 as f64
}

// ── 6. Dan Shoegazer (12 stages) ──────────────────────────────────────────────

const SHOE_KEYS: [&str; 12] = ["1st", "2nd", "3rd", "4th", "5th", "6th", "7th", "8th", "9th", "10th", "Luminal", "Tachyon"];

fn shoe_meta(key: &str) -> (&'static str, &'static str) {
    match key {
        "1st" => ("1st Dan", "1"), "2nd" => ("2nd Dan", "2"), "3rd" => ("3rd Dan", "3"), "4th" => ("4th Dan", "4"),
        "5th" => ("5th Dan", "5"), "6th" => ("6th Dan", "6"), "7th" => ("7th Dan", "7"), "8th" => ("8th Dan", "8"),
        "9th" => ("9th Dan", "9"), "10th" => ("10th Dan", "10"), "Luminal" => ("Luminal", "☆"), "Tachyon" => ("Tachyon", "ε"),
        _ => ("1st Dan", "1"),
    }
}

pub fn estimate_shoegazer(sr: f64, msd: Option<&MsdScores>) -> Option<ShoegazerEstimate> {
    static PROFILES: OnceLock<Option<Value>> = OnceLock::new();
    let prof = PROFILES.get_or_init(|| serde_json::from_str(SHOEGAZER_PROFILES_JSON).ok()).as_ref()?;
    let mut dp = None;
    if sr > 0.0 {
        let mut pairs = Vec::new();
        for (i, &k) in SHOE_KEYS.iter().enumerate() {
            if let Some(v) = prof[k]["sr_mean"].as_f64().filter(|&x| x > 0.0) {
                pairs.push((v, i + 1));
            }
        }
        if pairs.len() >= 2 {
            let means: Vec<f64> = pairs.iter().map(|p| p.0).collect();
            let bounds = build_boundaries(&means);
            let mapped: Vec<(f64, f64, usize)> = bounds.into_iter().zip(pairs.iter()).map(|((lo, hi, _), p)| (lo, hi, p.1)).collect();
            dp = Some(interp_boundaries(sr, &mapped, 0.5, 12.99));
        }
    }
    if dp.is_none() {
        if let Some(m) = msd {
            let ov = m.max_skill();
            if ov >= 1.0 {
                let mut ruler = Vec::new();
                for (i, &k) in SHOE_KEYS.iter().enumerate() {
                    if let Some(mv) = prof[k]["overall_msd"].as_f64().filter(|&x| x > 0.0) {
                        ruler.push((mv, i + 1));
                    }
                }
                if ruler.len() >= 2 {
                    dp = Some(msd_ruler_interp(ov, &ruler));
                }
            }
        }
    }
    let dp_raw = dp?;
    let beyond = dp_raw > 12.99;
    let dp_c = dp_raw.max(1.0);
    let idx = ((dp_c as isize) - 1).clamp(0, (SHOE_KEYS.len() - 1) as isize) as usize;
    let key = SHOE_KEYS[idx];
    let (label, short) = shoe_meta(key);
    Some(ShoegazerEstimate {
        stage_key: key.to_string(),
        label: label.to_string(),
        short: short.to_string(),
        dp: (dp_c * 1000.0).round() / 1000.0,
        confidence: (confidence_from_dp_frac(dp_c) * 1000.0).round() / 1000.0,
        beyond,
    })
}

// ── 7. LN Course (16 stages + OLS regression) ─────────────────────────────────

const LN_KEYS: [&str; 16] = [
    "1st", "2nd", "3rd", "4th", "5th", "6th", "7th", "8th", "9th", "10th",
    "Yoake", "Yuugure", "Yoru", "Yami", "Yume", "Yokaze",
];

fn ln_meta(key: &str) -> (&'static str, &'static str) {
    match key {
        "1st" => ("1st Dan", "1"), "2nd" => ("2nd Dan", "2"), "3rd" => ("3rd Dan", "3"), "4th" => ("4th Dan", "4"),
        "5th" => ("5th Dan", "5"), "6th" => ("6th Dan", "6"), "7th" => ("7th Dan", "7"), "8th" => ("8th Dan", "8"),
        "9th" => ("9th Dan", "9"), "10th" => ("10th Dan", "10"),
        "Yoake" => ("夜明け Yoake", "夜明"), "Yuugure" => ("夕暮れ Yuugure", "夕暮"),
        "Yoru" => ("夜 Yoru", "夜"), "Yami" => ("闇 Yami", "闇"),
        "Yume" => ("夢 Yume", "夢"), "Yokaze" => ("夜風 Yokaze", "風"),
        _ => ("1st Dan", "1"),
    }
}

fn ln_family_label(key: &str) -> &'static str {
    match key {
        "jack_technical" => "Jack/Technical LN",
        "inverse" => "Inverse/Wall LN",
        "speed_density" => "Speed/Density LN",
        _ => "All-round LN",
    }
}

pub fn estimate_ln_course(sr: f64, ln_family: &str, features: &Features, msd: Option<&MsdScores>) -> Option<LnCourseEstimate> {
    static PROFILES: OnceLock<Option<Value>> = OnceLock::new();
    let prof = PROFILES.get_or_init(|| serde_json::from_str(LN_COURSE_PROFILES_JSON).ok()).as_ref()?;
    let global = prof["global"].as_object()?;
    let mut dp = None;
    if sr > 0.0 {
        let mut pairs = Vec::new();
        for (i, &k) in LN_KEYS.iter().enumerate() {
            if let Some(v) = global.get(k).and_then(|s| s["sr_mean"].as_f64()).filter(|&x| x > 0.0) {
                pairs.push((v, i + 1));
            }
        }
        if pairs.len() >= 2 {
            let means: Vec<f64> = pairs.iter().map(|p| p.0).collect();
            let bounds = build_boundaries(&means);
            let mapped: Vec<(f64, f64, usize)> = bounds.into_iter().zip(pairs.iter()).map(|((lo, hi, _), p)| (lo, hi, p.1)).collect();
            let dp_sr = interp_boundaries(sr, &mapped, 0.5, 16.99);
            if let (Some(coefs), Some(order)) = (prof["regression"]["coefs"].as_array(), prof["regression"]["feature_order"].as_array()) {
                if coefs.len() == order.len() {
                    let mut reg = 0.0;
                    for (cv, fv) in coefs.iter().zip(order.iter()) {
                        let c = cv.as_f64().unwrap_or(0.0);
                        let x = match fv.as_str().unwrap_or("") {
                            "dp_sr" => dp_sr,
                            "hold_occupancy" => features.hold_occupancy,
                            "simultaneous_hold" => features.simultaneous_hold,
                            "release_density" => features.release_density,
                            "ln_duration_cv" => features.ln_duration_cv,
                            "dp_sr_x_hold_occ" => dp_sr * features.hold_occupancy,
                            "bias" => 1.0,
                            _ => 0.0,
                        };
                        reg += c * x;
                    }
                    dp = Some(reg.clamp(1.0, 16.99));
                }
            }
            if dp.is_none() {
                dp = Some(dp_sr);
            }
        }
    }
    if dp.is_none() {
        if let Some(m) = msd {
            let ov = m.max_skill();
            if ov >= 1.0 {
                let mut ruler = Vec::new();
                for (i, &k) in LN_KEYS.iter().enumerate() {
                    if let Some(mv) = global.get(k).and_then(|s| s["overall_msd"].as_f64()).filter(|&x| x > 0.0) {
                        ruler.push((mv, i + 1));
                    }
                }
                if ruler.len() >= 2 {
                    dp = Some(msd_ruler_interp(ov, &ruler));
                }
            }
        }
    }
    let dp_raw = dp?;
    let beyond = dp_raw > 16.99;
    let dp_c = dp_raw.max(1.0);
    let idx = ((dp_c as isize) - 1).clamp(0, (LN_KEYS.len() - 1) as isize) as usize;
    let key = LN_KEYS[idx];
    let (label, short) = ln_meta(key);
    Some(LnCourseEstimate {
        stage_key: key.to_string(),
        label: label.to_string(),
        short: short.to_string(),
        dp: (dp_c * 1000.0).round() / 1000.0,
        confidence: (confidence_from_dp_frac(dp_c) * 1000.0).round() / 1000.0,
        ln_family: ln_family.to_string(),
        ln_family_label: ln_family_label(ln_family).to_string(),
        beyond,
    })
}

// ── 8. 7K Dan Estimator (`sr_means_7k.json`) ─────────────────────────────────

static SR_MEANS_7K_JSON: &str = include_str!("../../../calib/dan4k/sr_means_7k.json");

pub const DAN_7K_ORDER: [&str; 15] = [
    "0th", "1st", "2nd", "3rd", "4th", "5th", "6th", "7th", "8th", "9th", "10th",
    "Gamma", "Azimuth", "Zenith", "Stellium",
];

#[derive(Clone, Debug)]
pub struct Dan7kEstimate {
    pub sunny_sr: f64,
    pub dp: f64,
    pub tier: String,
    pub label: String,
    pub sublevel: String,
    pub ruler: String,
    pub beyond: bool,
}

struct SrMeans7kTable {
    general: Vec<f64>,
    by_skillset: HashMap<String, Vec<f64>>,
}

fn parse_7k_row(obj: Option<&serde_json::Map<String, Value>>) -> Vec<f64> {
    DAN_7K_ORDER
        .iter()
        .map(|&tier| {
            obj.and_then(|g| g.get(tier))
                .and_then(|o| o.get("mean").or_else(|| o.get("median")))
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
        })
        .collect()
}

fn sr_means_7k() -> &'static SrMeans7kTable {
    static TABLE: OnceLock<SrMeans7kTable> = OnceLock::new();
    TABLE.get_or_init(|| {
        let v: Value = serde_json::from_str(SR_MEANS_7K_JSON).unwrap_or(Value::Null);
        let general = parse_7k_row(v.get("general").and_then(Value::as_object));
        let mut by_skillset = HashMap::new();
        if let Some(sk_map) = v.get("by_skillset").and_then(Value::as_object) {
            for (k, val) in sk_map {
                let row = parse_7k_row(val.as_object());
                if row.len() == DAN_7K_ORDER.len() && row.iter().all(|&x| x > 0.0) {
                    by_skillset.insert(k.clone(), row);
                }
            }
        }
        SrMeans7kTable { general, by_skillset }
    })
}

/// Estimate a 7K chart's position on the 15-tier 7K ladder using `sr_means_7k.json`
/// (`general` ruler, or a skillset-specific ruler when available for `skillset`).
pub fn estimate_7k_with_skillset(sunny_sr: f64, skillset: Option<&str>) -> Option<Dan7kEstimate> {
    let table = sr_means_7k();
    let (means, ruler) = match skillset.and_then(|s| table.by_skillset.get(s).map(|r| (r, s))) {
        Some((row, name)) => (row, name),
        None => (&table.general, "general"),
    };
    if means.len() < 2 || !sunny_sr.is_finite() || sunny_sr <= 0.0 {
        return None;
    }
    let last = means.len() - 1;
    let raw_idx = if sunny_sr <= means[0] {
        let slope = (means[1] - means[0]).max(0.1);
        ((sunny_sr - means[0]) / slope).max(-0.5)
    } else if sunny_sr >= means[last] {
        let slope = (means[last] - means[last - 1]).max(0.1);
        last as f64 + ((sunny_sr - means[last]) / slope).min(0.99)
    } else {
        let mut pos = 0.0;
        for i in 0..last {
            if sunny_sr >= means[i] && sunny_sr <= means[i + 1] {
                let span = (means[i + 1] - means[i]).max(1e-6);
                pos = i as f64 + (sunny_sr - means[i]) / span;
                break;
            }
        }
        pos
    };
    let beyond = sunny_sr > means[last] + 0.05;
    let idx = (raw_idx.floor() as isize).clamp(0, last as isize) as usize;
    let frac = (raw_idx - idx as f64).clamp(0.0, 1.0);
    let tier = DAN_7K_ORDER[idx];
    let label = if tier.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("{tier} Dan")
    } else {
        tier.to_string()
    };
    let sublevel = sublevel_strict(frac).to_string();
    Some(Dan7kEstimate {
        sunny_sr: (sunny_sr * 100.0).round() / 100.0,
        dp: ((raw_idx + 1.0).max(0.0) * 100.0).round() / 100.0,
        tier: tier.to_string(),
        label,
        sublevel,
        ruler: ruler.to_string(),
        beyond,
    })
}

/// Estimate a 7K chart's position on the 15-tier 7K ladder (0th–10th, Gamma, Azimuth, Zenith, Stellium)
/// using `calib/dan4k/sr_means_7k.json` and linear interpolation between adjacent tier means.
pub fn estimate_7k(sunny_sr: f64) -> Option<Dan7kEstimate> {
    estimate_7k_with_skillset(sunny_sr, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_7k_handles_bounds_and_order() {
        assert!(estimate_7k(0.0).is_none());
        assert!(estimate_7k(f64::NAN).is_none());
        let low = estimate_7k(3.7).expect("0th tier");
        assert_eq!(low.tier, "0th");
        assert!(!low.beyond);
        let mid = estimate_7k(7.5).expect("mid tier");
        assert!(mid.dp > low.dp);
        let top = estimate_7k(12.0).expect("beyond Stellium");
        assert_eq!(top.tier, "Stellium");
        assert!(top.beyond);
    }
}

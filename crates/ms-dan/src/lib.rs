//! Dan-Overlay 4K dan estimation port for DanLens.
//!
//! Calculates **every** 4K dan estimate for a selected chart:
//! - Reform (ISOR engine + dual-band RBF Ridge + P2 + anchors)
//! - Reform (Legacy Sunny SR ruler v3)
//! - Reform (MinaCalc Roles v2, when `msd.exe` is available)
//! - Dan Celestial (both ISOR ruler and Legacy profile)
//! - Dan Signicial (18 stages)
//! - Dan Shoegazer (12 stages)
//! - LN Course (16 stages + OLS regression, computed for all 4K maps with LN route tagging)

pub mod classifier;
pub mod estimators;
pub mod features;
pub mod minacalc;
pub mod strain;
pub mod sunny_sr;

pub use estimators::{
    CelestialEstimate, Dan7kEstimate, LnCourseEstimate, MinaCalcRoleEstimate, ReformEstimate,
    RoleDan, ShoegazerEstimate, SignicialEstimate,
};
pub use minacalc::MsdScores;

use ms_calc::chart::Chart;

/// A Dan-Overlay recognized skillset preset mapped to DanLens's playlist skill keys.
#[derive(Clone, Copy, Debug)]
pub struct SkillsetPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub skills: &'static [&'static str],
    pub group: &'static str,
}

/// All 4K skillsets / pattern families recognized by Dan-Overlay, mapped to DanLens's
/// `ms_model::skills` keys for playlist suggestions.
pub const SKILLSET_PRESETS: &[SkillsetPreset] = &[
    SkillsetPreset {
        id: "stream",
        label: "Stream",
        description: "Single-note streams & rolls",
        skills: &["stream"],
        group: "Core Family",
    },
    SkillsetPreset {
        id: "speed",
        label: "Speed",
        description: "Fast single-note streams & jumpstreams",
        skills: &["stream", "jumpstream"],
        group: "Core Family",
    },
    SkillsetPreset {
        id: "jumpstream",
        label: "Jumpstream",
        description: "1-2 chord streams",
        skills: &["jumpstream"],
        group: "MSD Skillset",
    },
    SkillsetPreset {
        id: "handstream",
        label: "Handstream",
        description: "Dense 3-note chordstreams",
        skills: &["handstream"],
        group: "MSD Skillset",
    },
    SkillsetPreset {
        id: "stamina",
        label: "Stamina",
        description: "Sustained high-density endurance",
        skills: &["stamina"],
        group: "Core Family",
    },
    SkillsetPreset {
        id: "jack",
        label: "Jack / Jackspeed",
        description: "Fast same-column bursts & minijacks",
        skills: &["jackspeed"],
        group: "Core Family",
    },
    SkillsetPreset {
        id: "chordjack",
        label: "Chordjack",
        description: "Dense repetitive chordjacks",
        skills: &["chordjack"],
        group: "MSD Skillset",
    },
    SkillsetPreset {
        id: "vibro",
        label: "Vibro",
        description: "Extreme-speed same-column jacks",
        skills: &["vibro"],
        group: "Pattern",
    },
    SkillsetPreset {
        id: "tech",
        label: "Tech",
        description: "Irregular patterns & rhythm control",
        skills: &["technical"],
        group: "Core Family",
    },
    SkillsetPreset {
        id: "chaos_tech",
        label: "Chaos Tech",
        description: "High-variance transitions & timing breaks",
        skills: &["technical/rhythmtech"],
        group: "Tech Subtype",
    },
    SkillsetPreset {
        id: "control_tech",
        label: "Control Tech",
        description: "Hand-heavy & chord-control tech",
        skills: &["technical/patterntech"],
        group: "Tech Subtype",
    },
    SkillsetPreset {
        id: "trills",
        label: "Trills",
        description: "Jumptrills, split trills & 1H trills",
        skills: &["trills"],
        group: "Pattern",
    },
    SkillsetPreset {
        id: "ln_allround",
        label: "LN All-Round",
        description: "Mixed long-note patterns",
        skills: &["ln/general"],
        group: "LN Subfamily",
    },
    SkillsetPreset {
        id: "ln_inverse",
        label: "LN Inverse",
        description: "High-occupancy inverse / wall LN",
        skills: &["ln/inverse"],
        group: "LN Subfamily",
    },
    SkillsetPreset {
        id: "ln_jack_tech",
        label: "LN Jack / Tech",
        description: "Technical holds & irregular LN rhythms",
        skills: &["ln/tech"],
        group: "LN Subfamily",
    },
    SkillsetPreset {
        id: "ln_speed",
        label: "LN Speed / Release",
        description: "Fast release-heavy LN",
        skills: &["ln/release"],
        group: "LN Subfamily",
    },
    SkillsetPreset {
        id: "hybrid",
        label: "Hybrid / All-Round",
        description: "Balanced multi-skillset charts",
        skills: &["stream", "jumpstream", "technical", "chordjack"],
        group: "Core Family",
    },
];

pub fn find_preset(id: &str) -> Option<&'static SkillsetPreset> {
    SKILLSET_PRESETS.iter().find(|p| p.id == id)
}

/// Estimate the effective Reform dan performed on a 4K map given the player's accuracy (`0.0..=1.0`).
/// Anchored at 96.0% (the standard Reform dan pass threshold).
pub fn reform_for_acc(base_dp: f64, acc: f64) -> (String, String, f64) {
    let pct = (acc * 100.0).clamp(0.0, 100.0);
    let delta = if pct >= 96.0 {
        (pct - 96.0) * 0.18
    } else {
        (pct - 96.0) * 0.22
    };
    let eff = (base_dp + delta).clamp(1.0, 20.99);
    let idx = ((eff as isize) - 1).clamp(0, (estimators::DAN_ORDER.len() - 1) as isize) as usize;
    let short = estimators::DAN_ORDER[idx];
    let frac = ((eff - eff.floor()) * 100.0).round() / 100.0;
    let sub = if frac <= 0.20 {
        "Low"
    } else if frac <= 0.40 {
        "Mid-Low"
    } else if frac <= 0.60 {
        "Mid"
    } else if frac <= 0.80 {
        "Mid-High"
    } else {
        "High"
    };
    let label = if short.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("{short} Dan · {sub}")
    } else {
        format!("{short} · {sub}")
    };
    (label, short.to_string(), (eff * 100.0).round() / 100.0)
}

#[derive(Clone, Debug)]
pub struct DanReport {
    pub sunny_sr: f64,
    pub pbar_max: f64,
    pub jbar_max: f64,
    pub xbar_max: f64,
    pub abar_mean: f64,
    pub choke_10s_nps: f64,
    pub bpm: f64,
    pub drain_s: f64,
    pub notes: usize,
    pub ln_ratio: f64,
    pub ln_route: &'static str,
    pub family: String,
    pub family_confidence: f64,
    pub family_scores: Vec<(String, f64)>,
    pub tech_subtype: String,
    pub msd: Option<MsdScores>,
    pub reform_isor: Option<ReformEstimate>,
    pub reform_legacy: Option<ReformEstimate>,
    pub reform_minacalc: Option<MinaCalcRoleEstimate>,
    pub celestial_isor: Option<CelestialEstimate>,
    pub celestial_legacy: Option<CelestialEstimate>,
    pub signicial: Option<SignicialEstimate>,
    pub shoegazer: Option<ShoegazerEstimate>,
    pub ln_course: Option<LnCourseEstimate>,
    pub recognized_skillsets: Vec<&'static str>,
    pub engine_notes: Vec<String>,
}

/// Analyze a 7K `Chart` at playback `rate` using Sunny SR and `calib/dan4k/sr_means_7k.json`
/// (selecting a skillset-specific ruler such as `tech`, `speed`, or `stream` when provided).
pub fn analyze_7k_skill(chart: &Chart, rate: f64, skillset: Option<&str>) -> Option<Dan7kEstimate> {
    if chart.keys != 7 || chart.t.len() < 2 {
        return None;
    }
    let sunny = sunny_sr::calculate(chart, rate)?;
    estimators::estimate_7k_with_skillset(sunny.sr, skillset)
}

/// Analyze a 7K `Chart` at playback `rate` using Sunny SR and `calib/dan4k/sr_means_7k.json`.
pub fn analyze_7k(chart: &Chart, rate: f64) -> Option<Dan7kEstimate> {
    analyze_7k_skill(chart, rate, None)
}

/// Analyze a 4K `Chart` at playback `rate` and compute ALL Dan-Overlay 4K estimates.
/// Returns `None` for non-4K charts or charts with fewer than 2 notes.
pub fn analyze(chart: &Chart, rate: f64) -> Option<DanReport> {
    if chart.keys != 4 || chart.t.len() < 2 {
        return None;
    }
    let r = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };

    let sunny = sunny_sr::calculate(chart, r)?;
    let (feats, notes, rows) = features::extract_features(chart, r);
    let choke = features::extract_choke(&notes, feats.duration_s);
    let bio = strain::biomech_numeric(&rows);
    let entropy = strain::mask_transition_entropy(&rows);
    let msd = minacalc::calc(chart, r);

    let cls_routing = classifier::classify_family(&sunny, &feats, false);
    let cls_display = classifier::classify_family(&sunny, &feats, true);

    let mut engine_notes = Vec::new();
    if msd.is_none() {
        engine_notes.push("msd.exe unavailable — MinaCalc roles & Ridge corrector skipped (SR-only mode)".to_string());
    }

    let ln_route = if feats.ln_ratio > 0.18 { "ln" } else { "rice" };
    let ln_fam = classifier::classify_ln_family(&feats);

    let reform_isor = Some(estimators::estimate_reform_isor(
        &sunny,
        &feats,
        &choke,
        &bio,
        entropy,
        msd.as_ref(),
        &cls_routing.family,
        cls_display.confidence,
    ));
    let reform_legacy = Some(estimators::estimate_reform_legacy(
        &sunny,
        &feats,
        &cls_display.family,
        cls_display.confidence,
        msd.as_ref(),
    ));
    let reform_minacalc = msd.as_ref().and_then(|m| estimators::estimate_reform_minacalc(m, &feats));

    let celestial_isor = reform_isor.as_ref().and_then(|ri| estimators::estimate_celestial_isor(ri.dp));
    let celestial_legacy = estimators::estimate_celestial_legacy(sunny.sr, &cls_display.family, msd.as_ref());
    let signicial = estimators::estimate_signicial(sunny.sr, &cls_display.family, msd.as_ref());
    let shoegazer = estimators::estimate_shoegazer(sunny.sr, msd.as_ref());
    let ln_course = estimators::estimate_ln_course(sunny.sr, ln_fam, &feats, msd.as_ref());

    // Build list of recognized skillset preset IDs for this chart.
    let mut recognized = Vec::new();
    let mut push_unique = |id: &'static str| {
        if !recognized.contains(&id) {
            recognized.push(id);
        }
    };
    push_unique(match cls_display.family.as_str() {
        "jack" => "jack",
        "speed" => "speed",
        "stream" => "stream",
        "stamina" => "stamina",
        "tech" => "tech",
        _ => "hybrid",
    });
    if cls_display.subtype == "chaos_tech" {
        push_unique("chaos_tech");
    } else if cls_display.subtype == "control_tech" {
        push_unique("control_tech");
    }
    if feats.vibro_density >= 0.08 {
        push_unique("vibro");
    }
    if feats.motion_one_hand_trill + feats.motion_cross_trill >= 0.12 {
        push_unique("trills");
    }
    if let Some(m) = &msd {
        push_unique(match m.dominant_skill() {
            "stream" => "stream",
            "jumpstream" => "jumpstream",
            "handstream" => "handstream",
            "stamina" => "stamina",
            "jackspeed" => "jack",
            "chordjack" => "chordjack",
            "technical" => "tech",
            _ => "hybrid",
        });
    }
    if ln_route == "ln" {
        push_unique(match ln_fam {
            "inverse" => "ln_inverse",
            "jack_technical" => "ln_jack_tech",
            "speed_density" => "ln_speed",
            _ => "ln_allround",
        });
    }

    Some(DanReport {
        sunny_sr: (sunny.sr * 100.0).round() / 100.0,
        pbar_max: (sunny.pbar_max * 10.0).round() / 10.0,
        jbar_max: (sunny.jbar_max * 10.0).round() / 10.0,
        xbar_max: (sunny.xbar_max * 10.0).round() / 10.0,
        abar_mean: (sunny.abar_mean * 100.0).round() / 100.0,
        choke_10s_nps: choke.choke_10s_nps,
        bpm: (feats.bpm * 10.0).round() / 10.0,
        drain_s: feats.duration_s,
        notes: feats.note_count,
        ln_ratio: feats.ln_ratio,
        ln_route,
        family: cls_display.family,
        family_confidence: cls_display.confidence,
        family_scores: cls_display.scores,
        tech_subtype: cls_display.subtype,
        msd,
        reform_isor,
        reform_legacy,
        reform_minacalc,
        celestial_isor,
        celestial_legacy,
        signicial,
        shoegazer,
        ln_course,
        recognized_skillsets: recognized,
        engine_notes,
    })
}

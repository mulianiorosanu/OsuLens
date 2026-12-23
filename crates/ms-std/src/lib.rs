//! osu!standard beatmap analysis powered by rosu-pp v4 and lightweight hitobject features.
use rosu_pp::any::{DifficultyAttributes, PerformanceAttributes, Strains};
use rosu_pp::model::mode::GameMode;
use rosu_pp::{Beatmap, Difficulty, Performance};
use serde::{Deserialize, Serialize};

/// osu!standard difficulty mod bitflags (matching osu!/rosu-pp GameMods legacy bits).
pub fn mods_bits(tag: &str) -> u32 {
    let mut bits = 0u32;
    for part in tag.split(|c| c == '+' || c == ',' || c == ' ') {
        match part.trim().to_ascii_uppercase().as_str() {
            "NF" => bits |= 1 << 0,
            "EZ" => bits |= 1 << 1,
            "HD" => bits |= 1 << 3,
            "HR" => bits |= 1 << 4,
            "SD" => bits |= 1 << 5,
            "DT" => bits |= 1 << 6,
            "HT" => bits |= 1 << 8,
            "NC" => bits |= (1 << 9) | (1 << 6),
            "FL" => bits |= 1 << 10,
            "SO" => bits |= 1 << 12,
            "PF" => bits |= (1 << 14) | (1 << 5),
            _ => {}
        }
    }
    bits
}

/// Strip speed-altering bits when applying an explicit custom clock_rate so rates don't stack.
fn non_rate_bits(tag: &str) -> u32 {
    mods_bits(tag) & !((1 << 6) | (1 << 8) | (1 << 9))
}

/// Resolve effective clock rate, mod bitflags, and whether an explicit custom `clock_rate` must be applied.
fn resolve_mods_and_rate(rate: f64, mods: &str) -> (f64, u32, bool) {
    let eff_rate = if rate.is_finite() && rate > 0.05 { rate } else { 1.0 };
    let upper = mods.to_ascii_uppercase();
    let bits = if (eff_rate - 0.75).abs() < 1e-3 && upper.contains("HT") {
        mods_bits(mods)
    } else if (eff_rate - 1.5).abs() < 1e-3 && (upper.contains("DT") || upper.contains("NC")) {
        mods_bits(mods)
    } else {
        non_rate_bits(mods)
    };
    let custom_rate = bits & ((1 << 6) | (1 << 8)) == 0 && (eff_rate - 1.0).abs() >= 1e-4;
    (eff_rate, bits, custom_rate)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PpMilestone {
    pub acc: f64,
    pub total: f64,
    pub aim: f64,
    pub speed: f64,
    pub acc_pp: f64,
    pub fl: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ModPp {
    pub mods: String,
    pub stars: f64,
    pub ss_pp: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BpmStats {
    pub min: f64,
    pub main: f64,
    pub max: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SkillTag {
    pub label: String,
    pub score: f64, // 0..=1 relative prominence
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StdReport {
    pub title: String,
    pub artist: String,
    pub version: String,
    pub creator: String,
    pub bid: Option<i64>,
    pub rate: f64,
    pub mods: String,
    pub span: Option<(f64, f64)>, // (first_ms, last_ms) in chart time
    pub drain_secs: f64,

    // Effective (mod + rate adjusted) difficulty settings
    pub ar: f64,
    pub cs: f64,
    pub od: f64,
    pub hp: f64,
    pub bpm: BpmStats,

    // Official rosu-pp attributes
    pub stars: f64,
    pub aim: f64,
    pub speed: f64,
    pub flashlight: f64,
    pub slider_factor: f64,
    pub speed_note_count: f64,
    pub aim_difficult_strains: f64,
    pub speed_difficult_strains: f64,
    pub aim_difficult_sliders: f64,
    pub max_combo: u32,
    pub n_circles: u32,
    pub n_sliders: u32,
    pub n_spinners: u32,
    pub n_objects: u32,

    // PP milestones (FC) and common mod SS comparisons
    pub pp_milestones: Vec<PpMilestone>,
    pub mod_ss_pp: Vec<ModPp>,

    // Normalized & raw strain timelines (400 ms / rate sections, downsampled to <= 120 buckets for UI)
    pub timeline: Vec<f64>,
    pub aim_curve: Vec<f32>,   // 0..=1 relative to overall peak
    pub speed_curve: Vec<f32>, // 0..=1 relative to overall peak
    pub aim_share: f64,        // 0..=1 share of aim vs (aim + speed)

    // Pattern / skillset classification
    pub primary_skill: String,
    pub skills: Vec<SkillTag>,
    pub summary_tags: Vec<String>,
}

/// Parse `Mode:` from the `[General]` section of raw `.osu` bytes.
/// Files without a `Mode:` line default to `0` (osu!standard) per the osu! file format spec.
pub fn parse_mode(data: &[u8]) -> u8 {
    let text = String::from_utf8_lossy(data);
    for line in text.lines() {
        let t = line.trim();
        if let Some(m) = t.strip_prefix("Mode:") {
            return m.trim().parse::<u8>().unwrap_or(0);
        }
        if t.starts_with('[') && t != "[General]" && !t.is_empty() {
            break;
        }
    }
    0
}

/// Read only the header (first 4 KB) of an `.osu` file to detect its game mode without loading storyboards.
pub fn read_osu_mode(path: &std::path::Path) -> Option<u8> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity(4096);
    file.take(4096).read_to_end(&mut buf).ok()?;
    Some(parse_mode(&buf))
}

/// Detect whether raw `.osu` bytes declare `Mode: 0` (osu!standard).
/// Files without a `Mode:` line default to 0 per the osu! file format spec.
pub fn is_osu_standard(data: &[u8]) -> bool {
    parse_mode(data) == 0
}

#[derive(Default)]
struct HeaderMeta {
    title: String,
    artist: String,
    version: String,
    creator: String,
    bid: Option<i64>,
    cs: f64,
    ar: Option<f64>,
    od: f64,
    hp: f64,
    first_ms: Option<f64>,
    last_ms: f64,
    uninherited_bpms: Vec<(f64, f64)>, // (time_ms, bpm)
    obj_times: Vec<f64>,
}

fn parse_header(data: &[u8]) -> HeaderMeta {
    let text = String::from_utf8_lossy(data);
    let mut m = HeaderMeta { cs: 5.0, od: 5.0, hp: 5.0, ..HeaderMeta::default() };
    let mut section = "";
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line;
            continue;
        }
        match section {
            "[Metadata]" => {
                if let Some(v) = line.strip_prefix("Title:") {
                    m.title = v.trim().to_string();
                } else if let Some(v) = line.strip_prefix("Artist:") {
                    m.artist = v.trim().to_string();
                } else if let Some(v) = line.strip_prefix("Version:") {
                    m.version = v.trim().to_string();
                } else if let Some(v) = line.strip_prefix("Creator:") {
                    m.creator = v.trim().to_string();
                } else if let Some(v) = line.strip_prefix("BeatmapID:") {
                    m.bid = v.trim().parse::<i64>().ok().filter(|&b| b > 0);
                }
            }
            "[Difficulty]" => {
                if let Some(v) = line.strip_prefix("CircleSize:") {
                    if let Ok(x) = v.trim().parse() {
                        m.cs = x;
                    }
                } else if let Some(v) = line.strip_prefix("ApproachRate:") {
                    m.ar = v.trim().parse().ok();
                } else if let Some(v) = line.strip_prefix("OverallDifficulty:") {
                    if let Ok(x) = v.trim().parse() {
                        m.od = x;
                    }
                } else if let Some(v) = line.strip_prefix("HPDrainRate:") {
                    if let Ok(x) = v.trim().parse() {
                        m.hp = x;
                    }
                }
            }
            "[TimingPoints]" => {
                let parts: Vec<&str> = line.split(',').collect();
                if parts.len() >= 2 {
                    let uninherited = parts.get(6).map_or(true, |u| u.trim() != "0");
                    if uninherited {
                        if let (Ok(t), Ok(bl)) = (parts[0].trim().parse::<f64>(), parts[1].trim().parse::<f64>()) {
                            if bl > 0.0 && bl.is_finite() {
                                let bpm = 60_000.0 / bl;
                                if (10.0..=1000.0).contains(&bpm) {
                                    m.uninherited_bpms.push((t, bpm));
                                }
                            }
                        }
                    }
                }
            }
            "[HitObjects]" => {
                let parts: Vec<&str> = line.split(',').collect();
                if let Some(t) = parts.get(2).and_then(|s| s.trim().parse::<f64>().ok()) {
                    m.first_ms.get_or_insert(t);
                    m.last_ms = m.last_ms.max(t);
                    m.obj_times.push(t);
                }
            }
            _ => {}
        }
    }
    m
}

fn effective_cs(base_cs: f64, bits: u32) -> f64 {
    if bits & (1 << 4) != 0 {
        (base_cs * 1.3).min(10.0)
    } else if bits & (1 << 1) != 0 {
        base_cs * 0.5
    } else {
        base_cs
    }
}

fn compute_bpm_stats(points: &[(f64, f64)], first_ms: f64, last_ms: f64, rate: f64) -> BpmStats {
    if points.is_empty() {
        return BpmStats::default();
    }
    let mut min_b = f64::INFINITY;
    let mut max_b = 0.0f64;
    let mut weighted: Vec<(f64, f64)> = Vec::with_capacity(points.len());
    for i in 0..points.len() {
        let (t, bpm) = points[i];
        let next_t = points.get(i + 1).map_or(last_ms.max(t + 1.0), |p| p.0);
        let start = t.max(first_ms);
        let end = next_t.min(last_ms.max(start));
        let dur = (end - start).max(0.0);
        let r_bpm = bpm * rate;
        min_b = min_b.min(r_bpm);
        max_b = max_b.max(r_bpm);
        weighted.push((r_bpm, dur));
    }
    // Duration-weighted mode (rounded to nearest integer BPM) for "main" BPM.
    let mut buckets: std::collections::HashMap<i64, f64> = std::collections::HashMap::new();
    for (bpm, dur) in weighted {
        *buckets.entry(bpm.round() as i64).or_insert(0.0) += dur.max(1.0);
    }
    let main = buckets
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(min_b, |(k, _)| k as f64);
    BpmStats {
        min: if min_b.is_finite() { min_b } else { 0.0 },
        main,
        max: max_b,
    }
}

fn downsample(values: &[f64], max_buckets: usize) -> Vec<f64> {
    if values.is_empty() || max_buckets == 0 {
        return Vec::new();
    }
    if values.len() <= max_buckets {
        return values.to_vec();
    }
    let n = values.len();
    (0..max_buckets)
        .map(|i| {
            let start = i * n / max_buckets;
            let end = ((i + 1) * n / max_buckets).max(start + 1).min(n);
            values[start..end].iter().copied().fold(0.0f64, f64::max)
        })
        .collect()
}

fn classify_skills(r: &StdReport, times: &[f64], rate: f64) -> (String, Vec<SkillTag>, Vec<String>) {
    let total_as = (r.aim + r.speed).max(1e-9);
    let aim_ratio = r.aim / total_as;
    let speed_ratio = r.speed / total_as;
    let obj_total = r.n_objects.max(1) as f64;
    let slider_ratio = r.n_sliders as f64 / obj_total;
    let speed_note_ratio = r.speed_note_count / obj_total;

    // Estimate fraction of consecutive hitobjects spaced <= 1/4 beat at main BPM (burst/stream indicator).
    // `r.bpm.main` is already rate-adjusted, so multiplying by `rate` converts back to raw chart time (`times`).
    let mut fast_gaps = 0usize;
    let mut gap_count = 0usize;
    let stream_gap_ms = if r.bpm.main > 10.0 {
        (60_000.0 / r.bpm.main) * 0.32 * rate
    } else {
        110.0 * rate
    };
    for w in times.windows(2) {
        let dt = w[1] - w[0];
        if dt > 1.0 && dt < 2000.0 {
            gap_count += 1;
            if dt <= stream_gap_ms {
                fast_gaps += 1;
            }
        }
    }
    let fast_frac = if gap_count > 0 { fast_gaps as f64 / gap_count as f64 } else { 0.0 };

    let mut skills: Vec<SkillTag> = Vec::new();
    let push = |list: &mut Vec<SkillTag>, label: &str, score: f64| {
        let s = score.clamp(0.0, 1.0);
        if s >= 0.25 {
            list.push(SkillTag { label: label.to_string(), score: s });
        }
    };

    // Aim / Jump
    let jump_score = (aim_ratio * 1.15) * if r.slider_factor > 0.96 { 1.05 } else { 0.92 };
    push(&mut skills, "Aim / Jump", jump_score);

    // Stream vs Speed vs Burst / Finger Control
    let stream_score = (speed_ratio * 0.75 + fast_frac * 0.65)
        * if r.speed_difficult_strains > 8.0 { 1.1 } else { 0.85 };
    if fast_frac >= 0.14 && r.bpm.main >= 165.0 && speed_ratio >= 0.38 {
        push(&mut skills, "Stream", stream_score);
    }
    if r.bpm.main >= 210.0 && (speed_ratio >= 0.42 || speed_note_ratio >= 0.18) {
        push(&mut skills, "Speed", (r.bpm.main - 185.0) / 80.0 * 0.7 + speed_ratio * 0.5);
    }
    if r.speed_difficult_strains > 2.0
        && speed_ratio >= 0.38
        && fast_frac >= 0.08
        && fast_frac < 0.35
        && r.bpm.main >= 150.0
    {
        push(&mut skills, "Burst / FC", 0.38 + (1.0 - r.slider_factor) * 0.75 + speed_ratio * 0.35);
    }

    // Tech / Slider Tech — weight true slider difficulty (`slider_factor` drop) over raw slider count,
    // and avoid tagging low-star Easy/Normal maps as Tech unless sliders are unusually tricky.
    let slider_diff_drop = (1.0 - r.slider_factor).max(0.0);
    let tech_score = slider_diff_drop * 4.2 + (r.aim_difficult_sliders / 10.0).min(0.45) + slider_ratio * 0.12;
    let is_real_tech = r.slider_factor < 0.85 || (r.stars >= 3.5 && (r.slider_factor < 0.92 || (slider_diff_drop >= 0.05 && tech_score >= 0.42)));
    if is_real_tech {
        push(&mut skills, "Tech / Slider", tech_score);
    }

    // Flow Aim (high aim + high stream/speed strains)
    if aim_ratio >= 0.44 && speed_ratio >= 0.42 && (fast_frac >= 0.15 || r.speed_difficult_strains >= 6.0) {
        push(&mut skills, "Flow Aim", (aim_ratio + speed_ratio) * 0.5 + fast_frac * 0.4);
    }

    // Precision (high CS)
    if r.cs >= 5.2 {
        push(&mut skills, "Precision", ((r.cs - 4.8) / 3.0).clamp(0.0, 1.0));
    }

    // Reading / Low AR
    if r.ar <= 8.5 && r.stars >= 4.0 {
        push(&mut skills, "Reading", ((9.0 - r.ar) / 3.0).clamp(0.0, 1.0));
    }

    skills.sort_by(|a, b| b.score.total_cmp(&a.score));
    skills.truncate(6);

    let primary = skills
        .first()
        .map(|s| s.label.clone())
        .unwrap_or_else(|| "All-Round".to_string());

    let mut summary_tags: Vec<String> = Vec::new();
    if aim_ratio >= 0.58 {
        summary_tags.push("Aim Heavy".into());
    } else if speed_ratio >= 0.56 {
        summary_tags.push("Speed Heavy".into());
    } else {
        summary_tags.push("Balanced".into());
    }
    if r.slider_factor < 0.90 {
        summary_tags.push("Sliders".into());
    }
    if r.cs >= 5.5 {
        summary_tags.push(format!("CS {:.1}", r.cs));
    }
    if r.drain_secs >= 240.0 {
        summary_tags.push("Marathon".into());
    } else if r.drain_secs > 0.0 && r.drain_secs <= 75.0 {
        summary_tags.push("TV Size".into());
    }
    (primary, skills, summary_tags)
}

/// Run full osu!standard analysis on raw `.osu` bytes at `rate` with optional `mods` tag using lazer rules.
pub fn analyze_bytes(data: &[u8], rate: f64, mods: &str) -> Result<StdReport, String> {
    analyze_bytes_with_rules(data, rate, mods, true)
}

/// Run full osu!standard analysis on raw `.osu` bytes at `rate` with optional `mods` tag and explicit client ruleset.
pub fn analyze_bytes_with_rules(data: &[u8], rate: f64, mods: &str, lazer: bool) -> Result<StdReport, String> {
    if !is_osu_standard(data) {
        return Err("not an osu!standard beatmap".into());
    }
    let meta = parse_header(data);
    let map = Beatmap::from_bytes(data).map_err(|e| format!("beatmap parse error: {e}"))?;
    if map.mode != GameMode::Osu {
        return Err("not an osu!standard beatmap".into());
    }

    let (eff_rate, bits, custom_rate) = resolve_mods_and_rate(rate, mods);

    let mut diff = Difficulty::new().mods(bits).lazer(lazer);
    if custom_rate {
        diff = diff.clock_rate(eff_rate);
    }

    let attrs = match diff.clone().calculate(&map) {
        DifficultyAttributes::Osu(a) => a,
        _ => return Err("unexpected non-standard difficulty attributes".into()),
    };

    let pp_milestones: Vec<PpMilestone> = [95.0, 97.0, 98.0, 99.0, 100.0]
        .iter()
        .map(|&acc| {
            let mut perf = Performance::new(DifficultyAttributes::Osu(attrs.clone()))
                .lazer(lazer)
                .mods(bits)
                .accuracy(acc);
            if custom_rate {
                perf = perf.clock_rate(eff_rate);
            }
            match perf.calculate() {
                PerformanceAttributes::Osu(p) => PpMilestone {
                    acc,
                    total: p.pp,
                    aim: p.pp_aim,
                    speed: p.pp_speed,
                    acc_pp: p.pp_acc,
                    fl: p.pp_flashlight,
                },
                _ => PpMilestone { acc, ..PpMilestone::default() },
            }
        })
        .collect();

    let mod_ss_pp: Vec<ModPp> = [("", "NM"), ("HD", "HD"), ("HR", "HR"), ("DT", "DT")]
        .iter()
        .filter_map(|&(tag, label)| {
            let b = mods_bits(tag);
            let a = match Difficulty::new().mods(b).lazer(lazer).calculate(&map) {
                DifficultyAttributes::Osu(a) => a,
                _ => return None,
            };
            let stars = a.stars;
            let ss_pp = match Performance::new(DifficultyAttributes::Osu(a))
                .lazer(lazer)
                .mods(b)
                .accuracy(100.0)
                .calculate()
            {
                PerformanceAttributes::Osu(p) => p.pp,
                _ => return None,
            };
            Some(ModPp { mods: label.to_string(), stars, ss_pp })
        })
        .collect();

    // Compute strain timelines (aim & speed).
    let (timeline, aim_curve, speed_curve) = match diff.strains(&map) {
        Strains::Osu(s) => {
            let len = s.aim.len().max(s.speed.len());
            let combined: Vec<f64> = (0..len)
                .map(|i| s.aim.get(i).copied().unwrap_or(0.0) + s.speed.get(i).copied().unwrap_or(0.0))
                .collect();
            let tl = downsample(&combined, 120);
            let aim_ds = downsample(&s.aim, 120);
            let spd_ds = downsample(&s.speed, 120);
            let peak = tl.iter().copied().fold(0.0f64, f64::max).max(1e-9);
            let aim_c = aim_ds.into_iter().map(|v| (v / peak).clamp(0.0, 1.0) as f32).collect();
            let spd_c = spd_ds.into_iter().map(|v| (v / peak).clamp(0.0, 1.0) as f32).collect();
            (tl, aim_c, spd_c)
        }
        _ => (Vec::new(), Vec::new(), Vec::new()),
    };

    let span = meta.first_ms.map(|f| (f, meta.last_ms.max(f)));
    let drain_secs = span.map_or(0.0, |(a, b)| (b - a) / 1000.0 / eff_rate);
    let bpm = match span {
        Some((a, b)) => compute_bpm_stats(&meta.uninherited_bpms, a, b, eff_rate),
        None => BpmStats::default(),
    };
    let aim_share = if attrs.aim + attrs.speed > 1e-9 {
        attrs.aim / (attrs.aim + attrs.speed)
    } else {
        0.5
    };

    let mut report = StdReport {
        title: meta.title,
        artist: meta.artist,
        version: meta.version,
        creator: meta.creator,
        bid: meta.bid,
        rate: eff_rate,
        mods: mods.to_string(),
        span,
        drain_secs,
        ar: attrs.ar,
        cs: effective_cs(meta.cs, bits),
        od: attrs.od(),
        hp: attrs.hp,
        bpm,
        stars: attrs.stars,
        aim: attrs.aim,
        speed: attrs.speed,
        flashlight: attrs.flashlight,
        slider_factor: attrs.slider_factor,
        speed_note_count: attrs.speed_note_count,
        aim_difficult_strains: attrs.aim_difficult_strain_count,
        speed_difficult_strains: attrs.speed_difficult_strain_count,
        aim_difficult_sliders: attrs.aim_difficult_slider_count,
        max_combo: attrs.max_combo,
        n_circles: attrs.n_circles,
        n_sliders: attrs.n_sliders,
        n_spinners: attrs.n_spinners,
        n_objects: attrs.n_objects(),
        pp_milestones,
        mod_ss_pp,
        timeline,
        aim_curve,
        speed_curve,
        aim_share,
        primary_skill: String::new(),
        skills: Vec::new(),
        summary_tags: Vec::new(),
    };

    let (primary, skills, summary_tags) = classify_skills(&report, &meta.obj_times, eff_rate);
    report.primary_skill = primary;
    report.skills = skills;
    report.summary_tags = summary_tags;

    Ok(report)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PlayPp {
    pub pp: f64,
    pub pp_aim: f64,
    pub pp_speed: f64,
    pub pp_acc: f64,
    pub pp_fl: f64,
    pub fc_pp: f64, // estimated PP with 0 misses and full combo at the same judgement distribution
    pub map_max_combo: u32,
}

/// Compute official rosu-pp performance points for a completed osu!standard play using lazer rules.
pub fn compute_play_pp(
    data: &[u8],
    rate: f64,
    mods: &str,
    n300: u32,
    n100: u32,
    n50: u32,
    n_miss: u32,
    max_combo: u32,
) -> Result<PlayPp, String> {
    compute_play_pp_with_rules(data, rate, mods, true, n300, n100, n50, n_miss, max_combo)
}

/// Compute official rosu-pp performance points for a completed osu!standard play with explicit client ruleset.
pub fn compute_play_pp_with_rules(
    data: &[u8],
    rate: f64,
    mods: &str,
    lazer: bool,
    n300: u32,
    n100: u32,
    n50: u32,
    n_miss: u32,
    max_combo: u32,
) -> Result<PlayPp, String> {
    let map = Beatmap::from_bytes(data).map_err(|e| format!("beatmap parse error: {e}"))?;
    if map.mode != GameMode::Osu {
        return Err("not an osu!standard beatmap".into());
    }
    let (eff_rate, bits, custom_rate) = resolve_mods_and_rate(rate, mods);

    let mut diff = Difficulty::new().mods(bits).lazer(lazer);
    if custom_rate {
        diff = diff.clock_rate(eff_rate);
    }
    let attrs = match diff.calculate(&map) {
        DifficultyAttributes::Osu(a) => a,
        _ => return Err("unexpected non-standard difficulty attributes".into()),
    };

    let mut perf = Performance::new(DifficultyAttributes::Osu(attrs.clone()))
        .lazer(lazer)
        .mods(bits)
        .n300(n300)
        .n100(n100)
        .n50(n50)
        .misses(n_miss)
        .combo(max_combo);
    if custom_rate {
        perf = perf.clock_rate(eff_rate);
    }
    let (pp, pp_aim, pp_speed, pp_acc, pp_fl) = match perf.calculate() {
        PerformanceAttributes::Osu(p) => (p.pp, p.pp_aim, p.pp_speed, p.pp_acc, p.pp_flashlight),
        _ => return Err("unexpected non-standard performance attributes".into()),
    };

    let fc_pp = if n_miss == 0 && max_combo >= attrs.max_combo.saturating_sub(5) {
        pp
    } else {
        let mut fc_perf = Performance::new(DifficultyAttributes::Osu(attrs.clone()))
            .lazer(lazer)
            .mods(bits)
            .n300(n300.saturating_add(n_miss))
            .n100(n100)
            .n50(n50)
            .misses(0)
            .combo(attrs.max_combo);
        if custom_rate {
            fc_perf = fc_perf.clock_rate(eff_rate);
        }
        match fc_perf.calculate() {
            PerformanceAttributes::Osu(p) => p.pp,
            _ => pp,
        }
    };

    Ok(PlayPp { pp, pp_aim, pp_speed, pp_acc, pp_fl, fc_pp, map_max_combo: attrs.max_combo })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_STD: &str = "\
osu file format v14

[General]
AudioFilename: audio.mp3
Mode: 0

[Metadata]
Title:Jump Test
Artist:Test Artist
Creator:Mapper
Version:Insane
BeatmapID:123456

[Difficulty]
HPDrainRate:6
CircleSize:4.2
OverallDifficulty:8.5
ApproachRate:9.2
SliderMultiplier:1.8

[TimingPoints]
0,333.333333,4,1,0,100,1,0

[HitObjects]
64,192,1000,1,0,0:0:0:0:
448,192,1333,1,0,0:0:0:0:
64,64,1666,1,0,0:0:0:0:
448,320,2000,1,0,0:0:0:0:
128,128,2333,1,0,0:0:0:0:
384,256,2666,1,0,0:0:0:0:
64,320,3000,1,0,0:0:0:0:
448,64,3333,1,0,0:0:0:0:
";

    #[test]
    fn analyzes_standard_map_and_rates() {
        let nm = analyze_bytes(SAMPLE_STD.as_bytes(), 1.0, "").expect("nm analysis");
        assert_eq!(nm.title, "Jump Test");
        assert_eq!(nm.bid, Some(123456));
        assert!(nm.stars > 0.0);
        assert!(nm.aim > 0.0);
        assert_eq!(nm.pp_milestones.len(), 5);
        assert!(nm.pp_milestones[4].total >= nm.pp_milestones[0].total);
        assert!((nm.bpm.main - 180.0).abs() < 1.0, "got bpm {}", nm.bpm.main);

        let dt = analyze_bytes(SAMPLE_STD.as_bytes(), 1.5, "DT").expect("dt analysis");
        assert!(dt.stars > nm.stars, "DT {} should exceed NM {}", dt.stars, nm.stars);
        assert!((dt.bpm.main - 270.0).abs() < 1.0, "got dt bpm {}", dt.bpm.main);
    }

    #[test]
    fn rejects_mania_map() {
        let mania = "osu file format v14\n[General]\nMode: 3\n[HitObjects]\n64,192,1000,1,0,0:0:0:0:\n";
        assert!(!is_osu_standard(mania.as_bytes()));
        assert_eq!(parse_mode(mania.as_bytes()), 3);
        assert!(analyze_bytes(mania.as_bytes(), 1.0, "").is_err());
    }

    #[test]
    fn legacy_header_defaults_to_standard() {
        let legacy = "osu file format v9\n[General]\nAudioFilename: a.mp3\n[Metadata]\nTitle:Old\n";
        assert_eq!(parse_mode(legacy.as_bytes()), 0);
        assert!(is_osu_standard(legacy.as_bytes()));
    }

    #[test]
    fn resolves_mods_and_custom_rates_without_stacking() {
        let (r_dt, b_dt, c_dt) = resolve_mods_and_rate(1.5, "DT");
        assert!((r_dt - 1.5).abs() < 1e-6);
        assert_ne!(b_dt & (1 << 6), 0);
        assert!(!c_dt);

        let (r_nc, b_nc, c_nc) = resolve_mods_and_rate(1.5, "HD+NC");
        assert!((r_nc - 1.5).abs() < 1e-6);
        assert_ne!(b_nc & (1 << 3), 0);
        assert_ne!(b_nc & (1 << 6), 0);
        assert!(!c_nc);

        let (r_ez, b_ez, c_ez) = resolve_mods_and_rate(0.75, "EZ+HT");
        assert!((r_ez - 0.75).abs() < 1e-6);
        assert_ne!(b_ez & (1 << 1), 0);
        assert_ne!(b_ez & (1 << 8), 0);
        assert!(!c_ez);

        let (r_custom, b_custom, c_custom) = resolve_mods_and_rate(1.25, "HD+DT");
        assert!((r_custom - 1.25).abs() < 1e-6);
        assert_ne!(b_custom & (1 << 3), 0);
        assert_eq!(b_custom & (1 << 6), 0, "DT bit must be stripped for custom rate");
        assert!(c_custom);
    }

    #[test]
    fn computes_play_pp_fc_and_choke() {
        let fc = compute_play_pp(SAMPLE_STD.as_bytes(), 1.0, "", 8, 0, 0, 0, 8).expect("fc pp");
        assert_eq!(fc.map_max_combo, 8);
        assert!(fc.pp > 0.0);
        assert!((fc.fc_pp - fc.pp).abs() < 1e-6);

        let choke = compute_play_pp(SAMPLE_STD.as_bytes(), 1.0, "HD+HR", 6, 1, 0, 1, 4).expect("choke pp");
        assert_eq!(choke.map_max_combo, 8);
        assert!(choke.fc_pp >= choke.pp);
    }

    #[test]
    fn classifies_normal_slider_map_vs_true_tech_and_stream() {
        let normal_hard = StdReport {
            stars: 3.1,
            aim: 1.63,
            speed: 1.36,
            slider_factor: 0.958,
            aim_difficult_sliders: 2.0,
            n_circles: 153,
            n_sliders: 137,
            n_objects: 294,
            cs: 5.0,
            ar: 6.0,
            bpm: BpmStats { min: 119.0, main: 122.0, max: 122.0 },
            ..StdReport::default()
        };
        let (primary, _, _) = classify_skills(&normal_hard, &[], 1.0);
        assert_eq!(primary, "Aim / Jump");

        let easy = StdReport {
            stars: 2.0,
            aim: 1.11,
            speed: 0.76,
            slider_factor: 0.941,
            n_circles: 127,
            n_sliders: 79,
            n_objects: 209,
            cs: 3.0,
            ar: 3.5,
            bpm: BpmStats { min: 172.0, main: 172.0, max: 172.0 },
            ..StdReport::default()
        };
        let (primary_easy, _, _) = classify_skills(&easy, &[], 1.0);
        assert_eq!(primary_easy, "Aim / Jump");

        let tech = StdReport {
            stars: 6.4,
            aim: 3.1,
            speed: 2.7,
            slider_factor: 0.82,
            aim_difficult_sliders: 9.0,
            n_sliders: 280,
            n_objects: 500,
            cs: 4.0,
            ar: 9.3,
            bpm: BpmStats { min: 175.0, main: 175.0, max: 175.0 },
            ..StdReport::default()
        };
        let (primary_tech, _, tags_tech) = classify_skills(&tech, &[], 1.0);
        assert_eq!(primary_tech, "Tech / Slider");
        assert!(tags_tech.iter().any(|t| t == "Sliders"));

        let stream_times: Vec<f64> = (0..60).map(|i| i as f64 * 81.0).collect(); // ~185 BPM 1/4
        let stream = StdReport {
            stars: 6.8,
            aim: 2.6,
            speed: 4.2,
            slider_factor: 0.97,
            speed_difficult_strains: 18.0,
            n_circles: 600,
            n_objects: 600,
            cs: 6.5,
            ar: 9.5,
            bpm: BpmStats { min: 185.0, main: 185.0, max: 185.0 },
            ..StdReport::default()
        };
        let (primary_stream, skills_stream, _) = classify_skills(&stream, &stream_times, 1.0);
        assert_eq!(primary_stream, "Stream");
        assert!(skills_stream.iter().any(|s| s.label == "Precision"));
    }

    #[test]
    fn classifies_speed_flow_aim_reading_and_length_tags() {
        let speed_times: Vec<f64> = (0..60).map(|i| i as f64 * 62.5).collect(); // 240 BPM 1/4
        let speed = StdReport {
            stars: 8.2,
            aim: 3.4,
            speed: 5.0,
            slider_factor: 0.96,
            speed_difficult_strains: 24.0,
            speed_note_count: 250.0,
            n_circles: 500,
            n_objects: 500,
            cs: 4.0,
            ar: 10.0,
            drain_secs: 60.0,
            bpm: BpmStats { min: 240.0, main: 240.0, max: 240.0 },
            ..StdReport::default()
        };
        let (_, skills_spd, tags_spd) = classify_skills(&speed, &speed_times, 1.0);
        assert!(skills_spd.iter().any(|s| s.label == "Speed"));
        assert!(tags_spd.iter().any(|t| t == "TV Size"));
        assert!(tags_spd.iter().any(|t| t == "Speed Heavy"));

        let flow = StdReport {
            stars: 7.4,
            aim: 3.8,
            speed: 3.7,
            slider_factor: 0.95,
            speed_difficult_strains: 14.0,
            n_circles: 800,
            n_objects: 900,
            cs: 4.2,
            ar: 7.8,
            drain_secs: 300.0,
            bpm: BpmStats { min: 180.0, main: 180.0, max: 180.0 },
            ..StdReport::default()
        };
        let (_, skills_flow, tags_flow) = classify_skills(&flow, &[], 1.0);
        assert!(skills_flow.iter().any(|s| s.label == "Flow Aim"));
        assert!(skills_flow.iter().any(|s| s.label == "Reading"));
        assert!(tags_flow.iter().any(|t| t == "Marathon"));
    }
}

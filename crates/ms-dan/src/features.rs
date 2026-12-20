//! Faithful port of Dan-Overlay's structural, motion, LN, and choke feature extraction
//! (`src/07_model/feature_extractor.py` and `extract_choke_and_local_strains` from `isor_engine.py`).

use ms_calc::chart::Chart;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub t: f64,
    pub cols: Vec<usize>,
    pub mask: u8,
}

#[derive(Clone, Debug, Default)]
pub struct ChokeInfo {
    pub choke_10s_nps: f64,
    pub mean_nps: f64,
    pub burst_ratio: f64,
    pub min_col_delta_ms: f64,
    pub jack_burst_density: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Features {
    pub stream_purity: f64,
    pub jump_ratio: f64,
    pub hand_ratio: f64,
    pub quad_ratio: f64,
    pub jack_ratio: f64,
    pub jack_density: f64,
    pub vibro_density: f64,
    pub anchor_ratio: f64,
    pub minijack_ratio: f64,
    pub density_cv: f64,
    pub transition_var: f64,
    pub nps_p50: f64,
    pub nps_p90: f64,
    pub nps_p95: f64,
    pub nps_sustained_top30: f64,
    pub nps_active_ratio: f64,
    pub nps_active_cv: f64,
    pub bpm: f64,
    pub duration_s: f64,
    pub stamina_index: f64,
    pub burst_ratio: f64,
    pub pattern_irregularity: f64,
    pub timing_irregularity: f64,
    pub chord_complexity: f64,
    // LN features
    pub ln_ratio: f64,
    pub hold_occupancy: f64,
    pub ln_duration_mean_ms: f64,
    pub ln_duration_cv: f64,
    pub simultaneous_hold: f64,
    pub release_density: f64,
    pub hold_chord_ratio: f64,
    // Motion features (4K)
    pub motion_same_hand: f64,
    pub motion_minijack: f64,
    pub motion_anchor: f64,
    pub motion_one_hand_trill: f64,
    pub motion_cross_trill: f64,
    pub motion_roll4: f64,
    pub motion_rhythm_break: f64,
    pub motion_chord_swing: f64,
    pub motion_density_swing: f64,
    pub note_count: usize,
    pub ln_count: usize,
}

impl Features {
    pub fn get(&self, key: &str) -> f64 {
        match key {
            "stream_purity" => self.stream_purity,
            "jump_ratio" => self.jump_ratio,
            "hand_ratio" => self.hand_ratio,
            "quad_ratio" => self.quad_ratio,
            "jack_ratio" => self.jack_ratio,
            "jack_density" => self.jack_density,
            "vibro_density" => self.vibro_density,
            "anchor_ratio" => self.anchor_ratio,
            "minijack_ratio" => self.minijack_ratio,
            "density_cv" => self.density_cv,
            "transition_var" => self.transition_var,
            "nps_p50" => self.nps_p50,
            "nps_p90" => self.nps_p90,
            "nps_p95" => self.nps_p95,
            "nps_sustained_top30" => self.nps_sustained_top30,
            "nps_active_ratio" => self.nps_active_ratio,
            "nps_active_cv" => self.nps_active_cv,
            "bpm" => self.bpm,
            "duration_s" => self.duration_s,
            "stamina_index" => self.stamina_index,
            "burst_ratio" => self.burst_ratio,
            "pattern_irregularity" => self.pattern_irregularity,
            "timing_irregularity" => self.timing_irregularity,
            "chord_complexity" => self.chord_complexity,
            "ln_ratio" => self.ln_ratio,
            "hold_occupancy" => self.hold_occupancy,
            "ln_duration_mean_ms" => self.ln_duration_mean_ms,
            "ln_duration_cv" => self.ln_duration_cv,
            "simultaneous_hold" => self.simultaneous_hold,
            "release_density" => self.release_density,
            "hold_chord_ratio" => self.hold_chord_ratio,
            "motion_same_hand" => self.motion_same_hand,
            "motion_minijack" => self.motion_minijack,
            "motion_anchor" => self.motion_anchor,
            "motion_one_hand_trill" => self.motion_one_hand_trill,
            "motion_cross_trill" => self.motion_cross_trill,
            "motion_roll4" => self.motion_roll4,
            "motion_rhythm_break" => self.motion_rhythm_break,
            "motion_chord_swing" => self.motion_chord_swing,
            "motion_density_swing" => self.motion_density_swing,
            _ => 0.0,
        }
    }
}

fn cv(values: &[f64]) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let mu = values.iter().sum::<f64>() / values.len() as f64;
    if mu < 1e-6 {
        return 0.0;
    }
    let var = values.iter().map(|v| (v - mu) * (v - mu)).sum::<f64>() / values.len() as f64;
    var.sqrt() / mu
}

fn nps_windows(times: &[f64], window_ms: f64, stride_ms: f64) -> Vec<(f64, f64)> {
    if times.is_empty() {
        return Vec::new();
    }
    let t_min = times[0];
    let t_max = times[times.len() - 1];
    let half = window_ms * 0.5;
    let dur_s = window_ms / 1000.0;
    let mut out = Vec::new();
    let (mut l, mut r) = (0usize, 0usize);
    let n = times.len();
    let mut t = t_min;
    while t <= t_max && out.len() < 20000 {
        let lo = t - half;
        let hi = t + half;
        while l < n && times[l] < lo {
            l += 1;
        }
        while r < n && times[r] <= hi {
            r += 1;
        }
        out.push((t, (r - l) as f64 / dur_s));
        t += stride_ms;
    }
    out
}

pub fn build_rows(notes: &[(f64, usize)]) -> Vec<Row> {
    let mut by_t: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for &(t, c) in notes {
        by_t.entry(t.round() as i64).or_default().push(c);
    }
    by_t
        .into_iter()
        .map(|(t, mut cols)| {
            cols.sort_unstable();
            cols.dedup();
            let mut mask = 0u8;
            for &c in &cols {
                if c < 8 {
                    mask |= 1 << c;
                }
            }
            Row { t: t as f64, cols, mask }
        })
        .collect()
}

pub fn extract_choke(notes: &[(f64, usize)], drain_s: f64) -> ChokeInfo {
    if notes.is_empty() || drain_s <= 0.0 {
        return ChokeInfo { burst_ratio: 1.0, min_col_delta_ms: 9999.0, ..Default::default() };
    }
    let window_ms = 10_000.0;
    let stride_ms = 250.0;
    let times: Vec<f64> = notes.iter().map(|n| n.0).collect();
    let t_min = times[0];
    let t_max = times[times.len() - 1];
    let total_notes = notes.len() as f64;
    let mean_nps = total_notes / drain_s.max(1.0);
    let mut max_w = 0usize;
    let (mut l, mut r) = (0usize, 0usize);
    let mut t = t_min;
    let mut guard = 0usize;
    while t <= t_max && guard < 40000 {
        while l < times.len() && times[l] < t {
            l += 1;
        }
        while r < times.len() && times[r] <= t + window_ms {
            r += 1;
        }
        max_w = max_w.max(r - l);
        t += stride_ms;
        guard += 1;
    }
    let choke_10s_nps = max_w as f64 / 10.0;
    let burst_ratio = choke_10s_nps / mean_nps.max(1.0);

    let mut by_col: [Vec<f64>; 4] = Default::default();
    for &(nt, col) in notes {
        if col < 4 {
            by_col[col].push(nt);
        }
    }
    let mut min_col_delta = 9999.0_f64;
    let mut jack_burst = 0usize;
    for ts in &mut by_col {
        ts.sort_by(f64::total_cmp);
        for w in ts.windows(2) {
            let dt = w[1] - w[0];
            if dt < min_col_delta {
                min_col_delta = dt;
            }
            if dt <= 120.0 {
                jack_burst += 1;
            }
        }
    }
    ChokeInfo {
        choke_10s_nps: (choke_10s_nps * 100.0).round() / 100.0,
        mean_nps: (mean_nps * 100.0).round() / 100.0,
        burst_ratio: (burst_ratio * 1000.0).round() / 1000.0,
        min_col_delta_ms: (min_col_delta * 10.0).round() / 10.0,
        jack_burst_density: ((jack_burst as f64 / total_notes.max(1.0)) * 1000.0).round() / 1000.0,
    }
}

/// Estimate dominant BPM from inter-row gaps (fallback when `.osu` timing points aren't on `Chart`).
pub fn estimate_bpm(rows: &[Row]) -> f64 {
    if rows.len() < 4 {
        return 120.0;
    }
    let mut gaps: Vec<f64> = rows
        .windows(2)
        .map(|w| w[1].t - w[0].t)
        .filter(|&g| (40.0..=1000.0).contains(&g))
        .collect();
    if gaps.is_empty() {
        return 120.0;
    }
    gaps.sort_by(f64::total_cmp);
    // 25th percentile ≈ 1/4 beat gap in typical streams.
    let q25 = gaps[(gaps.len() / 4).min(gaps.len() - 1)];
    let mut bpm = 15_000.0 / q25.max(1.0);
    while bpm > 300.0 {
        bpm *= 0.5;
    }
    while bpm < 90.0 {
        bpm *= 2.0;
    }
    bpm
}

fn motion_ratio_is_musical(ratio: f64) -> bool {
    const TARGETS: [f64; 9] = [1.0, 2.0, 0.5, 1.5, 2.0 / 3.0, 3.0, 1.0 / 3.0, 4.0, 0.25];
    TARGETS.iter().any(|&t| (ratio - t).abs() <= t * 0.08)
}

fn motion_at_pace(gaps: &[f64]) -> Vec<bool> {
    let mut valid: Vec<f64> = gaps.iter().copied().filter(|&g| g > 0.0 && g <= 400.0).collect();
    if valid.is_empty() {
        return vec![false; gaps.len()];
    }
    valid.sort_by(f64::total_cmp);
    let pace = valid[((valid.len() as f64 * 0.25) as usize).min(valid.len() - 1)];
    let limit = pace * 1.6;
    let mut out = vec![false; gaps.len()];
    for i in 0..gaps.len() {
        let lo = i.saturating_sub(8);
        let hi = (i + 8).min(gaps.len() - 1);
        let mut around: Vec<f64> = gaps[lo..=hi].iter().copied().filter(|&g| g > 0.0 && g <= 400.0).collect();
        if around.is_empty() {
            continue;
        }
        around.sort_by(f64::total_cmp);
        out[i] = around[around.len() / 2] <= limit;
    }
    out
}

pub fn extract_features(chart: &Chart, rate: f64) -> (Features, Vec<(f64, usize)>, Vec<Row>) {
    let r = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
    let inv = 1.0 / r;

    let mut notes: Vec<(f64, usize)> = Vec::with_capacity(chart.t.len());
    let mut ln_spans: Vec<(f64, f64)> = Vec::new();
    let mut ln_count = 0usize;

    for i in 0..chart.t.len() {
        let t = chart.t[i] * inv;
        let col = (chart.col[i] as usize).min(chart.keys.saturating_sub(1) as usize);
        notes.push((t, col));
        let end = chart.end[i] * inv;
        if end > t + 1.0 {
            ln_spans.push((t, end));
            ln_count += 1;
        }
    }
    notes.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let rows = build_rows(&notes);
    let note_count = notes.len();
    let row_count = rows.len();

    let (first_t, last_t) = match (notes.first(), notes.last()) {
        (Some(a), Some(b)) => (a.0, b.0),
        _ => (0.0, 0.0),
    };
    let duration_s = ((last_t - first_t) / 1000.0).max(0.0);
    let bpm = estimate_bpm(&rows);

    let (stream_purity, jump_ratio, hand_ratio, quad_ratio) = if row_count > 0 {
        let mut s = 0usize;
        let mut j = 0usize;
        let mut h = 0usize;
        let mut q = 0usize;
        for row in &rows {
            match row.cols.len() {
                1 => s += 1,
                2 => j += 1,
                3 => h += 1,
                4.. => q += 1,
                _ => {}
            }
        }
        let rc = row_count as f64;
        (s as f64 / rc, j as f64 / rc, h as f64 / rc, q as f64 / rc)
    } else {
        (0.0, 0.0, 0.0, 0.0)
    };

    let mut by_col: [Vec<f64>; 4] = Default::default();
    for &(t, c) in &notes {
        if c < 4 {
            by_col[c].push(t);
        }
    }
    let mut jack_hits = 0usize;
    let mut jack_strict = 0usize;
    let mut vibro_hits = 0usize;
    let mut minijack_hits = 0usize;
    let mut total_pairs = 0usize;
    for ts in &mut by_col {
        ts.sort_by(f64::total_cmp);
        for w in ts.windows(2) {
            let gap = w[1] - w[0];
            total_pairs += 1;
            if gap <= 80.0 {
                vibro_hits += 1;
                jack_strict += 1;
                jack_hits += 1;
            } else if gap <= 120.0 {
                jack_strict += 1;
                jack_hits += 1;
            } else if gap <= 180.0 {
                jack_hits += 1;
            }
            if (100.0..=200.0).contains(&gap) {
                minijack_hits += 1;
            }
        }
    }
    let (jack_ratio, jack_density, vibro_density, minijack_ratio) = if total_pairs > 0 {
        let tp = total_pairs as f64;
        (jack_hits as f64 / tp, jack_strict as f64 / tp, vibro_hits as f64 / tp, minijack_hits as f64 / tp)
    } else {
        (0.0, 0.0, 0.0, 0.0)
    };

    let anchor_ratio = if note_count > 0 {
        let max_c = by_col.iter().map(|v| v.len()).max().unwrap_or(0) as f64;
        let expected = note_count as f64 / 4.0;
        ((max_c - expected) / note_count as f64).max(0.0)
    } else {
        0.0
    };

    let transition_var = if row_count >= 2 {
        let mut sum = 0.0;
        let mut cnt = 0usize;
        for w in rows.windows(2) {
            let inter = (w[0].mask & w[1].mask).count_ones() as f64;
            let union = (w[0].mask | w[1].mask).count_ones() as f64;
            if union > 0.0 {
                sum += 1.0 - inter / union;
                cnt += 1;
            }
        }
        if cnt > 0 { sum / cnt as f64 } else { 0.0 }
    } else {
        0.0
    };

    let times: Vec<f64> = notes.iter().map(|n| n.0).collect();
    let nps_data = nps_windows(&times, 500.0, 250.0);
    let nps_values: Vec<f64> = if nps_data.is_empty() {
        vec![0.0]
    } else {
        nps_data.iter().map(|p| p.1).collect()
    };
    let density_cv = cv(&nps_values);
    let mut nps_sorted = nps_values.clone();
    nps_sorted.sort_by(f64::total_cmp);
    let pct = |q: f64| -> f64 {
        let idx = ((q * nps_sorted.len() as f64) as usize).min(nps_sorted.len() - 1);
        nps_sorted[idx]
    };
    let nps_p50 = pct(0.50);
    let nps_p90 = pct(0.90);
    let nps_p95 = pct(0.95);
    let top30_cut = (0.70 * nps_sorted.len() as f64) as usize;
    let top30 = &nps_sorted[top30_cut.min(nps_sorted.len() - 1)..];
    let nps_sustained_top30 = top30.iter().sum::<f64>() / top30.len().max(1) as f64;
    let active: Vec<f64> = nps_values.iter().copied().filter(|&v| v > 2.0).collect();
    let nps_active_ratio = active.len() as f64 / nps_values.len().max(1) as f64;
    let nps_active_cv = if active.len() >= 2 { cv(&active) } else { 0.0 };

    let stamina_index = if duration_s > 0.0 && nps_p90 > 0.0 {
        (nps_sustained_top30 / nps_p90) * (1.0 + duration_s / 90.0).ln()
    } else {
        0.0
    };
    let burst_ratio = nps_p95 / nps_p50.max(0.01);

    // pattern_irregularity: CV of 2s column entropy
    let mut entropies = Vec::new();
    if duration_s > 0.0 && !notes.is_empty() {
        let mut t = first_t;
        let mut ni = 0usize;
        let mut guard = 0usize;
        while t <= last_t && guard < 10000 {
            while ni < notes.len() && notes[ni].0 < t {
                ni += 1;
            }
            let mut counts = [0usize; 4];
            let mut tot = 0usize;
            for &(nt, nc) in &notes[ni..] {
                if nt > t + 2000.0 {
                    break;
                }
                if nc < 4 {
                    counts[nc] += 1;
                    tot += 1;
                }
            }
            if tot >= 4 {
                let mut h = 0.0;
                for c in counts {
                    if c > 0 {
                        let p = c as f64 / tot as f64;
                        h -= p * p.log2();
                    }
                }
                entropies.push(h);
            }
            t += 1000.0;
            guard += 1;
        }
    }
    let pattern_irregularity = cv(&entropies);

    let timing_irregularity = if row_count >= 3 {
        let gaps: Vec<f64> = rows.windows(2).map(|w| w[1].t - w[0].t).collect();
        cv(&gaps)
    } else {
        0.0
    };

    let frac_3plus = hand_ratio + quad_ratio;
    let chord_complexity = if frac_3plus > 0.0 && !nps_data.is_empty() {
        let overall_mean = nps_values.iter().sum::<f64>() / nps_values.len() as f64;
        let chord_times: Vec<f64> = rows.iter().filter(|r| r.cols.len() >= 3).map(|r| r.t).collect();
        if !chord_times.is_empty() && overall_mean > 0.0 {
            let mut sum = 0.0;
            let mut cnt = 0usize;
            let mut ci = 0usize;
            for &(ct, val) in &nps_data {
                while ci < chord_times.len() && chord_times[ci] < ct - 250.0 {
                    ci += 1;
                }
                if ci < chord_times.len() && chord_times[ci] <= ct + 250.0 {
                    sum += val;
                    cnt += 1;
                }
            }
            if cnt > 0 {
                let amp = (sum / cnt as f64) / overall_mean;
                frac_3plus * (1.0 + amp)
            } else {
                frac_3plus
            }
        } else {
            0.0
        }
    } else {
        0.0
    };

    // LN features
    let ln_ratio = if note_count > 0 { ln_count as f64 / note_count as f64 } else { 0.0 };
    let (hold_occupancy, ln_duration_mean_ms, ln_duration_cv, simultaneous_hold, release_density, hold_chord_ratio) =
        if !ln_spans.is_empty() && duration_s >= 1.0 {
            let durs: Vec<f64> = ln_spans.iter().map(|&(s, e)| (e - s).max(0.0)).collect();
            let mean_d = durs.iter().sum::<f64>() / durs.len() as f64;
            let cv_d = cv(&durs);

            let mut evs: Vec<(f64, i32)> = Vec::with_capacity(ln_spans.len() * 2);
            for &(s, e) in &ln_spans {
                if e > s {
                    evs.push((s, 1));
                    evs.push((e, -1));
                }
            }
            evs.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let mut active_h = 0i32;
            let mut seg_start = 0.0;
            let mut occ_ms = 0.0;
            for (t, d) in evs {
                if active_h > 0 && t > seg_start {
                    occ_ms += t - seg_start;
                }
                active_h += d;
                seg_start = t;
            }
            let span_ms = (last_t - first_t).max(1.0);
            let occ = (occ_ms / span_ms).min(1.0);

            let mut spans_s = ln_spans.clone();
            spans_s.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut active_ends: Vec<f64> = Vec::new();
            let mut sim = 0usize;
            for &(s, e) in &spans_s {
                active_ends.retain(|&en| en > s + 1.0);
                if !active_ends.is_empty() {
                    sim += 1;
                }
                active_ends.push(e);
            }
            let sim_ratio = sim as f64 / spans_s.len() as f64;
            let rel_d = ln_count as f64 / duration_s.max(1.0);

            let mut chord_ln = 0usize;
            let mut ri = 0usize;
            for &(s, _) in &spans_s {
                while ri < rows.len() && rows[ri].t < s - 1.5 {
                    ri += 1;
                }
                if ri < rows.len() && (rows[ri].t - s).abs() <= 1.5 && rows[ri].cols.len() >= 2 {
                    chord_ln += 1;
                }
            }
            (occ, mean_d, cv_d, sim_ratio, rel_d, chord_ln as f64 / spans_s.len() as f64)
        } else {
            (0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
        };

    // Motion features (4K)
    let mut motion_same_hand = 0.0;
    let mut motion_minijack = 0.0;
    let mut motion_anchor = 0.0;
    let mut motion_one_hand_trill = 0.0;
    let mut motion_cross_trill = 0.0;
    let mut motion_roll4 = 0.0;
    let mut motion_rhythm_break = 0.0;
    let mut motion_chord_swing = 0.0;
    let mut motion_density_swing = 0.0;
    if chart.keys == 4 && row_count >= 24 {
        let gaps: Vec<f64> = rows.windows(2).map(|w| w[1].t - w[0].t).collect();
        let in_pace = motion_at_pace(&gaps);
        let weight = |g: f64| 1.0 / g.max(25.0);
        let hand = |c: usize| if c < 2 { 0 } else { 1 };

        let (mut pair_w, mut sh_w, mut mj_w, mut an_w, mut cs_w) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for i in 0..(row_count - 1) {
            let g = gaps[i];
            if g <= 0.0 || g > 400.0 || !in_pace[i] {
                continue;
            }
            let w = weight(g);
            let a = &rows[i].cols;
            let b = &rows[i + 1].cols;
            pair_w += w;
            if a.len() != b.len() {
                cs_w += w;
            }
            if a.len() == 1 && b.len() == 1 {
                if a[0] == b[0] {
                    mj_w += w;
                } else if hand(a[0]) == hand(b[0]) {
                    sh_w += w;
                }
            } else if (rows[i].mask & rows[i + 1].mask) != 0 && rows[i].mask != rows[i + 1].mask {
                an_w += w;
            }
        }
        let (mut trip_w, mut tr_w, mut ctr_w, mut rh_w, mut rb_w) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for i in 0..row_count.saturating_sub(2) {
            let (g0, g1) = (gaps[i], gaps[i + 1]);
            if g0 <= 0.0 || g1 <= 0.0 || g0 > 400.0 || g1 > 400.0 || !in_pace[i] {
                continue;
            }
            let w = weight(g0.max(g1));
            rh_w += w;
            if !motion_ratio_is_musical(g1 / g0) {
                rb_w += w;
            }
            if rows[i].cols.len() == 1 && rows[i + 1].cols.len() == 1 && rows[i + 2].cols.len() == 1 {
                trip_w += w;
                let (ca, cb, cc) = (rows[i].cols[0], rows[i + 1].cols[0], rows[i + 2].cols[0]);
                if ca == cc && ca != cb {
                    if hand(ca) == hand(cb) {
                        tr_w += w;
                    } else {
                        ctr_w += w;
                    }
                }
            }
        }
        let (mut quad_w, mut r4_w) = (0.0, 0.0);
        for i in 0..row_count.saturating_sub(3) {
            let (g0, g1, g2) = (gaps[i], gaps[i + 1], gaps[i + 2]);
            if g0 <= 0.0 || g1 <= 0.0 || g2 <= 0.0 || g0 > 400.0 || g1 > 400.0 || g2 > 400.0 || !in_pace[i] {
                continue;
            }
            if (0..4).all(|k| rows[i + k].cols.len() == 1) {
                let w = weight(g0.max(g1).max(g2));
                quad_w += w;
                let s0 = rows[i + 1].cols[0] as isize - rows[i].cols[0] as isize;
                let s1 = rows[i + 2].cols[0] as isize - rows[i + 1].cols[0] as isize;
                let s2 = rows[i + 3].cols[0] as isize - rows[i + 2].cols[0] as isize;
                if (s0 == 1 && s1 == 1 && s2 == 1) || (s0 == -1 && s1 == -1 && s2 == -1) {
                    r4_w += w;
                }
            }
        }
        let seconds = ((rows[row_count - 1].t - rows[0].t) / 1000.0).ceil().max(1.0) as usize;
        let mut per_s = vec![0.0_f64; seconds];
        for row in &rows {
            let idx = (((row.t - rows[0].t) / 1000.0) as usize).min(seconds - 1);
            per_s[idx] += row.cols.len() as f64;
        }
        let act_s: Vec<f64> = per_s.into_iter().filter(|&v| v > 0.0).collect();
        motion_density_swing = cv(&act_s);

        let share = |a: f64, b: f64| if b > 0.0 { a / b } else { 0.0 };
        motion_same_hand = share(sh_w, pair_w);
        motion_minijack = share(mj_w, pair_w);
        motion_anchor = share(an_w, pair_w);
        motion_one_hand_trill = share(tr_w, trip_w);
        motion_cross_trill = share(ctr_w, trip_w);
        motion_roll4 = share(r4_w, quad_w);
        motion_rhythm_break = share(rb_w, rh_w);
        motion_chord_swing = share(cs_w, pair_w);
    }

    let feats = Features {
        stream_purity,
        jump_ratio,
        hand_ratio,
        quad_ratio,
        jack_ratio,
        jack_density,
        vibro_density,
        anchor_ratio,
        minijack_ratio,
        density_cv,
        transition_var,
        nps_p50,
        nps_p90,
        nps_p95,
        nps_sustained_top30,
        nps_active_ratio,
        nps_active_cv,
        bpm,
        duration_s,
        stamina_index,
        burst_ratio,
        pattern_irregularity,
        timing_irregularity,
        chord_complexity,
        ln_ratio,
        hold_occupancy,
        ln_duration_mean_ms,
        ln_duration_cv,
        simultaneous_hold,
        release_density,
        hold_chord_ratio,
        motion_same_hand,
        motion_minijack,
        motion_anchor,
        motion_one_hand_trill,
        motion_cross_trill,
        motion_roll4,
        motion_rhythm_break,
        motion_chord_swing,
        motion_density_swing,
        note_count,
        ln_count,
    };
    (feats, notes, rows)
}

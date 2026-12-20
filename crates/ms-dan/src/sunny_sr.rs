//! Faithful port of Dan-Overlay's Sunny SR core (`src/03_engine_reference/sr_core/algorithm.py`).
//!
//! Preserves the exact quirk from `osu_file_parser.py` where OverallDifficulty is
//! hardcoded to `9` for 4K dan ruler parity.

use ms_calc::chart::Chart;

const BREAK_ZERO_THRESHOLD_MS: f64 = 400.0;
const GRAPH_RESAMPLE_INTERVAL_MS: f64 = 100.0;
const SMOOTH_SIGMA_MS: f64 = 800.0;

#[derive(Clone, Debug, Default)]
pub struct SunnyResult {
    pub sr: f64,
    pub pbar_max: f64,
    pub abar_mean: f64,
    pub jbar_max: f64,
    pub xbar_max: f64,
    pub jbar_share: f64,
    pub d93: f64,
    pub d83: f64,
    pub d_weighted_mean: f64,
    pub jack_ratio: f64,
    pub total_notes_eff: usize,
    pub strain_times: Vec<f64>,
    pub strain_values: Vec<f64>,
}

fn lower_bound(xs: &[f64], target: f64) -> usize {
    xs.partition_point(|&v| v < target)
}

fn upper_bound(xs: &[f64], target: f64) -> usize {
    xs.partition_point(|&v| v <= target)
}

fn interp_values(new_x: &[f64], old_x: &[f64], old_vals: &[f64]) -> Vec<f64> {
    if old_x.is_empty() || old_vals.is_empty() {
        return vec![0.0; new_x.len()];
    }
    let last = old_x.len() - 1;
    let mut out = Vec::with_capacity(new_x.len());
    let mut j = 0usize;
    for &x in new_x {
        if x <= old_x[0] {
            out.push(old_vals[0]);
            continue;
        }
        if x >= old_x[last] {
            out.push(old_vals[last]);
            continue;
        }
        while j + 1 < old_x.len() && old_x[j + 1] < x {
            j += 1;
        }
        let x0 = old_x[j];
        let x1 = old_x[j + 1];
        let t = if x1 > x0 { (x - x0) / (x1 - x0) } else { 0.0 };
        out.push(old_vals[j] + t * (old_vals[j + 1] - old_vals[j]));
    }
    out
}

fn step_interp(new_x: &[f64], old_x: &[f64], old_vals: &[f64]) -> Vec<f64> {
    if old_x.is_empty() || old_vals.is_empty() {
        return vec![0.0; new_x.len()];
    }
    let last = old_vals.len() - 1;
    new_x
        .iter()
        .map(|&x| {
            let idx = upper_bound(old_x, x).saturating_sub(1).min(last);
            old_vals[idx]
        })
        .collect()
}

fn cumulative_sum(x: &[f64], f: &[f64]) -> Vec<f64> {
    let mut cap = vec![0.0; x.len()];
    for i in 1..x.len() {
        cap[i] = cap[i - 1] + f[i - 1] * (x[i] - x[i - 1]);
    }
    cap
}

fn smooth_on_corners(x: &[f64], f: &[f64], window: f64, scale: f64, avg_mode: bool) -> Vec<f64> {
    if x.len() < 2 {
        return vec![0.0; x.len()];
    }
    let cap = cumulative_sum(x, f);
    let x0 = x[0];
    let x_end = x[x.len() - 1];
    let max_idx = x.len() - 2;
    let query = |q: f64| -> f64 {
        let idx = lower_bound(x, q).saturating_sub(1).min(max_idx);
        cap[idx] + f[idx] * (q - x[idx])
    };
    x.iter()
        .map(|&xi| {
            let a = (xi - window).clamp(x0, x_end);
            let b = (xi + window).clamp(x0, x_end);
            let val = query(b) - query(a);
            if avg_mode {
                let span = b - a;
                if span > 0.0 { val / span } else { 0.0 }
            } else {
                scale * val
            }
        })
        .collect()
}

fn rescale_high(sr: f64) -> f64 {
    if sr <= 9.0 { sr } else { 9.0 + (sr - 9.0) / 1.2 }
}

fn gaussian_filter1d(data: &[f64], sigma: f64) -> Vec<f64> {
    if data.is_empty() {
        return Vec::new();
    }
    let radius = (4.0 * sigma + 0.5) as usize;
    let klen = 2 * radius + 1;
    let mut kernel = Vec::with_capacity(klen);
    let mut sum = 0.0;
    for i in 0..klen {
        let x = i as f64 - radius as f64;
        let v = (-0.5 * (x / sigma) * (x / sigma)).exp();
        kernel.push(v);
        sum += v;
    }
    for v in &mut kernel {
        *v /= sum;
    }
    let n = data.len();
    let mut out = vec![0.0; n];
    for i in 0..n {
        let mut acc = 0.0;
        for (k, &kv) in kernel.iter().enumerate() {
            let src = i as isize + k as isize - radius as isize;
            if src >= 0 && (src as usize) < n {
                acc += data[src as usize] * kv;
            }
        }
        out[i] = acc;
    }
    out
}

/// Compute Sunny SR for a `Chart` at playback `rate` (1.0 = NM, 1.5 = DT, 0.75 = HT).
pub fn calculate(chart: &Chart, rate: f64) -> Option<SunnyResult> {
    let k_count = chart.keys as usize;
    if k_count == 0 || chart.t.len() < 2 {
        return None;
    }
    let r = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };

    // osu_file_parser.py hardcodes self.od = 9.
    let mut x = 0.3 * ((64.5 - (9.0_f64 * 3.0).ceil()) / 500.0).sqrt();
    x = x.min(0.6 * (x - 0.09) + 0.09);

    let mut note_seq: Vec<(usize, f64)> = chart
        .t
        .iter()
        .zip(chart.col.iter())
        .map(|(&t, &c)| {
            let h = (t / r).floor();
            ((c as usize).min(k_count - 1), h)
        })
        .collect();
    note_seq.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

    let t_max = note_seq.last()?.1 + 1.0;
    let mut by_col: Vec<Vec<f64>> = vec![Vec::new(); k_count];
    for &(col, h) in &note_seq {
        by_col[col].push(h);
    }

    // Corners
    let mut corners_base_i: Vec<i64> = Vec::with_capacity(note_seq.len() * 4 + 2);
    let mut corners_a_i: Vec<i64> = Vec::with_capacity(note_seq.len() * 3 + 2);
    let ti = t_max as i64;
    corners_base_i.push(0);
    corners_base_i.push(ti);
    corners_a_i.push(0);
    corners_a_i.push(ti);
    for &(_, h) in &note_seq {
        let hi = h as i64;
        for c in [hi, hi + 1, hi + 501, hi - 499] {
            if c >= 0 && c <= ti {
                corners_base_i.push(c);
            }
        }
        for c in [hi, hi + 1000, hi - 1000] {
            if c >= 0 && c <= ti {
                corners_a_i.push(c);
            }
        }
    }
    corners_base_i.sort_unstable();
    corners_base_i.dedup();
    corners_a_i.sort_unstable();
    corners_a_i.dedup();

    let mut all_corners_i = Vec::with_capacity(corners_base_i.len() + corners_a_i.len());
    all_corners_i.extend_from_slice(&corners_base_i);
    all_corners_i.extend_from_slice(&corners_a_i);
    all_corners_i.sort_unstable();
    all_corners_i.dedup();

    let base_corners: Vec<f64> = corners_base_i.into_iter().map(|v| v as f64).collect();
    let a_corners: Vec<f64> = corners_a_i.into_iter().map(|v| v as f64).collect();
    let all_corners: Vec<f64> = all_corners_i.into_iter().map(|v| v as f64).collect();
    let n_bc = base_corners.len();
    if n_bc < 2 || all_corners.len() < 2 {
        return None;
    }

    // key_usage (±150ms) and key_usage_400 (±400ms)
    let mut key_usage = vec![vec![false; n_bc]; k_count];
    let mut key_usage_400 = vec![vec![0.0_f64; n_bc]; k_count];
    let inv_400_sq = 3.75 / 160_000.0;
    for k in 0..k_count {
        for &h in &by_col[k] {
            let start = (h - 150.0).max(0.0);
            let end = (h + 150.0).min(t_max - 1.0);
            let li = lower_bound(&base_corners, start);
            let ri = lower_bound(&base_corners, end);
            for slot in &mut key_usage[k][li..ri] {
                *slot = true;
            }

            let h0 = h.max(0.0);
            let l4 = lower_bound(&base_corners, h0 - 400.0);
            let r4 = lower_bound(&base_corners, h0 + 400.0);
            let m4 = lower_bound(&base_corners, h0);
            if m4 < n_bc {
                key_usage_400[k][m4] += 3.75;
            }
            for i in l4..m4 {
                let d = base_corners[i] - h0;
                key_usage_400[k][i] += 3.75 - inv_400_sq * d * d;
            }
            if m4 + 1 < r4 {
                for i in (m4 + 1)..r4 {
                    let d = base_corners[i] - h0;
                    key_usage_400[k][i] += 3.75 - inv_400_sq * d * d;
                }
            }
        }
    }

    // active_columns
    let active_columns: Vec<Vec<usize>> = (0..n_bc)
        .map(|i| (0..k_count).filter(|&k| key_usage[k][i]).collect())
        .collect();

    // Anchor
    let mut anchor = vec![0.0_f64; n_bc];
    let mut col_buf = vec![0.0_f64; k_count];
    for i in 0..n_bc {
        let mut n_nz = 0usize;
        for k in 0..k_count {
            let v = key_usage_400[k][i];
            col_buf[k] = v;
            if v > 0.0 {
                n_nz += 1;
            }
        }
        col_buf.sort_by(|a, b| b.total_cmp(a));
        let mut walk = 0.0;
        let mut max_walk = 0.0;
        for j in 0..k_count.saturating_sub(1) {
            let c0 = col_buf[j];
            let c1 = col_buf[j + 1];
            if c0 > 0.0 && c1 > 0.0 {
                let ratio = c1 / c0;
                let w = 1.0 - 4.0 * (0.5 - ratio).powi(2);
                walk += c0 * w;
                max_walk += c0;
            }
        }
        let raw_anchor = if n_nz > 1 { walk / max_walk.max(1e-9) } else { 0.0 };
        anchor[i] = 1.0 + (raw_anchor - 0.18).min(5.0 * (raw_anchor - 0.22).powi(3));
    }

    // Jbar
    let mut j_ks = vec![vec![0.0_f64; n_bc]; k_count];
    let mut delta_ks = vec![vec![1e9_f64; n_bc]; k_count];
    let mut jack_hits = 0usize;
    let mut total_col_pairs = 0usize;
    for k in 0..k_count {
        let notes = &by_col[k];
        if notes.len() < 2 {
            continue;
        }
        for p in 0..(notes.len() - 1) {
            let s = notes[p];
            let e = notes[p + 1];
            let delta = 0.001 * (e - s);
            total_col_pairs += 1;
            if e - s <= 180.0 {
                jack_hits += 1;
            }
            if delta <= 0.0 {
                continue;
            }
            let nerfer = 1.0 - 7e-5 * (0.15 + (delta - 0.08).abs()).powi(-4);
            let val = delta.powi(-1) * (delta + 0.11 * x.powf(0.25)).powi(-1) * nerfer;
            let li = lower_bound(&base_corners, s);
            let ri = lower_bound(&base_corners, e);
            for i in li..ri {
                j_ks[k][i] = val;
                delta_ks[k][i] = delta;
            }
        }
    }
    let jbar_ks: Vec<Vec<f64>> = (0..k_count)
        .map(|k| smooth_on_corners(&base_corners, &j_ks[k], 500.0, 0.001, false))
        .collect();
    let jbar_base: Vec<f64> = (0..n_bc)
        .map(|i| {
            let mut num = 0.0;
            let mut den = 0.0;
            for k in 0..k_count {
                let w = 1.0 / delta_ks[k][i];
                num += jbar_ks[k][i].max(0.0).powi(5) * w;
                den += w;
            }
            (num / den.max(1e-9)).powf(0.2)
        })
        .collect();
    let jbar = interp_values(&all_corners, &base_corners, &jbar_base);

    // Xbar
    let cross_matrix: &[&[f64]] = &[
        &[-1.0],
        &[0.075, 0.075],
        &[0.125, 0.05, 0.125],
        &[0.125, 0.125, 0.125, 0.125],
        &[0.175, 0.25, 0.05, 0.25, 0.175],
        &[0.175, 0.25, 0.175, 0.175, 0.25, 0.175],
        &[0.225, 0.35, 0.25, 0.05, 0.25, 0.35, 0.225],
        &[0.225, 0.35, 0.25, 0.225, 0.225, 0.25, 0.35, 0.225],
        &[0.275, 0.45, 0.35, 0.25, 0.05, 0.25, 0.35, 0.45, 0.275],
        &[0.275, 0.45, 0.35, 0.25, 0.275, 0.275, 0.25, 0.35, 0.45, 0.275],
        &[0.325, 0.55, 0.45, 0.35, 0.25, 0.05, 0.25, 0.35, 0.45, 0.55, 0.325],
    ];
    let cross_coeff = cross_matrix[k_count.min(10)];
    let mut x_ks = vec![vec![0.0_f64; n_bc]; k_count + 1];
    let mut fast_cross = vec![vec![0.0_f64; n_bc]; k_count + 1];
    for k in 0..=k_count {
        let mut pair: Vec<f64> = if k == 0 {
            by_col[0].clone()
        } else if k == k_count {
            by_col[k_count - 1].clone()
        } else {
            let mut v = Vec::with_capacity(by_col[k - 1].len() + by_col[k].len());
            v.extend_from_slice(&by_col[k - 1]);
            v.extend_from_slice(&by_col[k]);
            v.sort_by(f64::total_cmp);
            v
        };
        if pair.len() < 2 {
            continue;
        }
        let _ = &mut pair;
        for p in 0..(pair.len() - 1) {
            let s = pair[p];
            let e = pair[p + 1];
            let delta = 0.001 * (e - s);
            let mut val = 0.16 * x.max(delta).powi(-2);
            let fc = (0.4 * delta.max(0.06_f64.max(0.75 * x)).powi(-2) - 80.0).max(0.0);
            let li = lower_bound(&base_corners, s);
            let ri = lower_bound(&base_corners, e);
            if ri <= li {
                continue;
            }
            let left_inact = k == 0
                || (!active_columns[li].contains(&(k - 1)) && !active_columns[ri].contains(&(k - 1)));
            let right_inact = k == k_count
                || (!active_columns[li].contains(&k) && !active_columns[ri].contains(&k));
            if left_inact || right_inact {
                val *= 1.0 - cross_coeff[k];
            }
            for i in li..ri {
                x_ks[k][i] = val;
                fast_cross[k][i] = fc;
            }
        }
    }
    let mut x_base = vec![0.0_f64; n_bc];
    for i in 0..n_bc {
        let mut s = 0.0;
        for k in 0..=k_count {
            s += x_ks[k][i] * cross_coeff[k];
        }
        for k in 0..k_count {
            s += (fast_cross[k][i] * cross_coeff[k] * fast_cross[k + 1][i] * cross_coeff[k + 1]).sqrt();
        }
        x_base[i] = s;
    }
    let xbar_base = smooth_on_corners(&base_corners, &x_base, 500.0, 0.001, false);
    let xbar = interp_values(&all_corners, &base_corners, &xbar_base);

    // Pbar
    let mut p_step = vec![0.0_f64; n_bc];
    let base_inc = (0.08 * x.powi(-1) * (1.0 - 24.0 * x.powi(-1) * (x / 6.0).powi(2))).powf(0.25);
    let spike_val = 1000.0 * (0.02 * (4.0 / x - 24.0)).powf(0.25);
    for p in 0..(note_seq.len() - 1) {
        let hl = note_seq[p].1;
        let hr = note_seq[p + 1].1;
        let dt = hr - hl;
        let li = lower_bound(&base_corners, hl);
        if dt < 1e-9 {
            let ri = upper_bound(&base_corners, hl);
            for slot in &mut p_step[li..ri] {
                *slot += spike_val;
            }
            continue;
        }
        let ri = lower_bound(&base_corners, hr);
        if ri <= li {
            continue;
        }
        let delta = 0.001 * dt;
        let bpm = (7.5 / delta).clamp(0.0, 420.0);
        let primary = 0.10 / (1.0 + (-0.06 * (bpm - 175.0)).exp());
        let secondary = if (200.0..=350.0).contains(&bpm) {
            0.30 * (1.0 - (-0.02 * (bpm - 200.0)).exp())
        } else {
            0.0
        };
        let b_val = (1.0 + primary + secondary).max(1.0);
        let inc = if delta < 2.0 * x / 3.0 {
            delta.powi(-1)
                * (0.08 * x.powi(-1) * (1.0 - 24.0 * x.powi(-1) * (delta - x / 2.0).powi(2)))
                    .max(0.0)
                    .powf(0.25)
                * b_val
        } else {
            delta.powi(-1) * base_inc * b_val
        };
        let cap = inc.max(inc * 2.0 - 10.0);
        for i in li..ri {
            p_step[i] += (inc * anchor[i]).min(cap);
        }
    }
    let pbar_base = smooth_on_corners(&base_corners, &p_step, 500.0, 0.001, false);
    let pbar = interp_values(&all_corners, &base_corners, &pbar_base);

    // Abar
    let mut dks = vec![vec![0.0_f64; n_bc]; k_count.saturating_sub(1)];
    for i in 0..n_bc {
        let cols = &active_columns[i];
        if cols.len() >= 2 {
            for j in 0..(cols.len() - 1) {
                let k0 = cols[j];
                let k1 = cols[j + 1];
                if k0 < dks.len() {
                    dks[k0][i] = (delta_ks[k0][i] - delta_ks[k1][i]).abs()
                        + 0.4 * (delta_ks[k0][i].max(delta_ks[k1][i]) - 0.11).max(0.0);
                }
            }
        }
    }
    let mut a_step = vec![1.0_f64; a_corners.len()];
    for (i, &ac) in a_corners.iter().enumerate() {
        let idx = lower_bound(&base_corners, ac).min(n_bc - 1);
        let cols = &active_columns[idx];
        if cols.len() >= 2 {
            for j in 0..(cols.len() - 1) {
                let k0 = cols[j];
                let k1 = cols[j + 1];
                let d_val = dks[k0][idx];
                let m = delta_ks[k0][idx].max(delta_ks[k1][idx]);
                if d_val < 0.02 {
                    a_step[i] *= (0.75 + 0.5 * m).min(1.0);
                } else if d_val < 0.07 {
                    a_step[i] *= (0.65 + 5.0 * d_val + 0.5 * m).min(1.0);
                }
            }
        }
    }
    let abar_raw = smooth_on_corners(&a_corners, &a_step, 250.0, 1.0, true);
    let abar = interp_values(&all_corners, &a_corners, &abar_raw);

    // C and Ks
    let note_times: Vec<f64> = note_seq.iter().map(|n| n.1).collect();
    let c_step: Vec<f64> = base_corners
        .iter()
        .map(|&bc| {
            let lo = lower_bound(&note_times, bc - 500.0);
            let hi = lower_bound(&note_times, bc + 500.0);
            (hi.saturating_sub(lo)) as f64
        })
        .collect();
    let ks_step: Vec<f64> = active_columns.iter().map(|c| c.len().max(1) as f64).collect();
    let c_arr = step_interp(&all_corners, &base_corners, &c_step);
    let ks_arr = step_interp(&all_corners, &base_corners, &ks_step);

    // Combine into S, T, D
    let n_all = all_corners.len();
    let mut d_all = Vec::with_capacity(n_all);
    for i in 0..n_all {
        let ab = abar[i].max(0.0);
        let ks = ks_arr[i].max(1.0);
        let jb = jbar[i].max(0.0);
        let pb = pbar[i].max(0.0);
        let xb = xbar[i].max(0.0);
        let s = (0.4 * (ab.powf(3.0 / ks) * jb.min(8.0 + 0.85 * jb)).powf(1.5)
            + 0.6 * (ab.powf(2.0 / 3.0) * (0.8 * pb)).powf(1.5))
        .powf(2.0 / 3.0);
        let t = (ab.powf(3.0 / ks) * xb) / (xb + s + 1.0);
        d_all.push(2.7 * s.sqrt() * t.powf(1.5) + s * 0.27);
    }

    // Gaps & effective weights
    let mut gaps = vec![0.0_f64; n_all];
    gaps[0] = (all_corners[1] - all_corners[0]) / 2.0;
    gaps[n_all - 1] = (all_corners[n_all - 1] - all_corners[n_all - 2]) / 2.0;
    for i in 1..(n_all - 1) {
        gaps[i] = (all_corners[i + 1] - all_corners[i - 1]) / 2.0;
    }

    let mut pairs: Vec<(f64, f64)> = d_all
        .iter()
        .zip(c_arr.iter().zip(gaps.iter()))
        .map(|(&d, (&c, &g))| (d, (c * g).max(0.0)))
        .collect();
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));

    let total_w: f64 = pairs.iter().map(|p| p.1).sum();
    if total_w <= 1e-12 {
        return None;
    }
    let mut cum_w = Vec::with_capacity(n_all);
    let mut acc = 0.0;
    for &(_, w) in &pairs {
        acc += w;
        cum_w.push(acc / total_w);
    }

    let p_at = |q: f64| -> f64 {
        let idx = lower_bound(&cum_w, q).min(n_all - 1);
        pairs[idx].0
    };
    let d93 = (p_at(0.945) + p_at(0.935) + p_at(0.925) + p_at(0.915)) * 0.25;
    let d83 = (p_at(0.845) + p_at(0.835) + p_at(0.825) + p_at(0.815)) * 0.25;
    let w_sum5: f64 = pairs.iter().map(|&(d, w)| d.max(0.0).powi(5) * w).sum();
    let d_weighted_mean = (w_sum5 / total_w).powf(0.2);

    let total_notes = note_seq.len() as f64;
    let mut sr = 0.88 * d93 * 0.25 + 0.94 * d83 * 0.2 + d_weighted_mean * 0.55;
    sr *= total_notes / (total_notes + 60.0);
    sr = rescale_high(sr) * 0.975;

    // Smoothed strain graph (downsampled to ≤300 pts)
    let t_start = all_corners[0];
    let t_end = all_corners[n_all - 1];
    let mut uniform_t = Vec::new();
    let mut ut = t_start;
    while ut <= t_end + GRAPH_RESAMPLE_INTERVAL_MS && uniform_t.len() < 12000 {
        uniform_t.push(ut);
        ut += GRAPH_RESAMPLE_INTERVAL_MS;
    }
    let prox: Vec<f64> = all_corners
        .iter()
        .zip(d_all.iter())
        .map(|(&tc, &dv)| {
            let idx = lower_bound(&note_times, tc);
            let after = (note_times[idx.min(note_times.len() - 1)] - tc).abs();
            let before = (note_times[idx.saturating_sub(1)] - tc).abs();
            let d = after.min(before);
            let env = 0.5 * (1.0 + (std::f64::consts::PI * (d / 500.0).clamp(0.0, 1.0)).cos());
            dv * env
        })
        .collect();
    let mut uniform_d = interp_values(&uniform_t, &all_corners, &prox);
    let mut break_mask = vec![false; uniform_t.len()];
    for (i, &utv) in uniform_t.iter().enumerate() {
        let idx = lower_bound(&note_times, utv);
        let after = (note_times[idx.min(note_times.len() - 1)] - utv).abs();
        let before = (note_times[idx.saturating_sub(1)] - utv).abs();
        if after.min(before) > BREAK_ZERO_THRESHOLD_MS {
            break_mask[i] = true;
            uniform_d[i] = 0.0;
        }
    }
    let mut smoothed = gaussian_filter1d(&uniform_d, SMOOTH_SIGMA_MS / GRAPH_RESAMPLE_INTERVAL_MS);
    for (i, &b) in break_mask.iter().enumerate() {
        if b {
            smoothed[i] = 0.0;
        }
    }
    let stride = (uniform_t.len() / 300).max(1);
    let strain_times: Vec<f64> = uniform_t.iter().step_by(stride).copied().collect();
    let strain_values: Vec<f64> = smoothed.iter().step_by(stride).copied().collect();

    // Summary stats
    let jbar_max = jbar.iter().copied().fold(0.0_f64, f64::max);
    let pbar_max = pbar.iter().copied().fold(0.0_f64, f64::max);
    let xbar_max = xbar.iter().copied().fold(0.0_f64, f64::max);
    let abar_mean = {
        let mut area = 0.0;
        for i in 1..n_all {
            area += 0.5 * (abar[i] + abar[i - 1]) * (all_corners[i] - all_corners[i - 1]);
        }
        let dur = (all_corners[n_all - 1] - all_corners[0]).max(1e-9);
        area / dur
    };
    let bar_sum = jbar_max + pbar_max + xbar_max;
    let jbar_share = if bar_sum > 1e-9 { jbar_max / bar_sum } else { 0.0 };
    let jack_ratio = if total_col_pairs > 0 { jack_hits as f64 / total_col_pairs as f64 } else { 0.0 };

    Some(SunnyResult {
        sr,
        pbar_max,
        abar_mean,
        jbar_max,
        xbar_max,
        jbar_share,
        d93,
        d83,
        d_weighted_mean,
        jack_ratio,
        total_notes_eff: uniform_t.len(),
        strain_times,
        strain_values,
    })
}

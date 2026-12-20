//! Faithful port of Dan-Overlay's biomechanical strain layer (`src/08_isor_engine/strain.py`).

use crate::features::Row;
use std::collections::HashMap;

pub const STREAM_NAMES: [&str; 7] = [
    "speed",
    "hand",
    "jack",
    "chordjack",
    "tech",
    "stamina",
    "course",
];

#[derive(Clone, Debug, Default)]
pub struct StreamSummary {
    pub q50: f64,
    pub q75: f64,
    pub q90: f64,
    pub q97: f64,
    pub tail_mean: f64,
    pub power_mean: f64,
    pub aggregate: f64,
}

#[derive(Clone, Debug, Default)]
pub struct BioStats {
    pub active_duration_s: f64,
    pub break_density: f64,
    pub avg_nps: f64,
    pub chord_rate: f64,
    pub three_rate: f64,
    pub overlap_rate: f64,
    pub rotation_rate: f64,
    pub same_hand_q10: f64,
    pub fast_jack_rate: f64,
    pub anchor_rate: f64,
    pub anchor_imbalance: f64,
    pub hand_bias: f64,
    pub peak_to_sustain_gap: f64,
    // sustain_v1 keys
    pub nps1k_q50: f64,
    pub nps1k_q75: f64,
    pub nps1k_q90: f64,
    pub nps4k_q50: f64,
    pub nps4k_q75: f64,
    pub nps4k_q90: f64,
    pub nps1k_flatness: f64,
    pub log_nps1k_mean: f64,
    pub dt_row_q25: f64,
    pub dt_row_q50: f64,
    pub dt_row_q75: f64,
    pub dt_hand_q25: f64,
    pub dt_hand_median: f64,
    pub dt_same_q25: f64,
    pub dt_same_median: f64,
}

#[derive(Clone, Debug, Default)]
pub struct BioResult {
    pub bio_numeric: f64,
    pub raw_agg: f64,
    pub summaries: [StreamSummary; 7],
    pub stats: BioStats,
}

struct BioRow {
    t: f64,
    mask: u8,
    row_size: usize,
    left_count: usize,
    right_count: usize,
    hand_mask: [u8; 2],
}

fn gate(x: f64, a: f64, b: f64) -> f64 {
    if b <= a {
        if x >= b { 1.0 } else { 0.0 }
    } else {
        ((x - a) / (b - a)).clamp(0.0, 1.0)
    }
}

fn inv_gate(x: f64, a: f64, b: f64) -> f64 {
    1.0 - gate(x, a, b)
}

fn strain_rate(dt: f64, base: f64, offset: f64, power: f64, cap: f64) -> f64 {
    let eff = (dt + offset).max(16.0);
    let v = (base / eff).powf(power);
    if v.is_finite() { v.min(cap) } else { 0.0 }
}

fn decay(state: f64, input: f64, dt: f64, tau: f64) -> f64 {
    state * (-dt.max(0.0) / tau).exp() + input
}

fn quantile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let t = q * (sorted.len() - 1) as f64;
    let lo = t as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    let w = t - lo as f64;
    sorted[lo] * (1.0 - w) + sorted[hi] * w
}

fn summarize(values: &[f64]) -> StreamSummary {
    if values.is_empty() {
        return StreamSummary::default();
    }
    let mut s = values.to_vec();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    let q50 = quantile(&s, 0.50);
    let q75 = quantile(&s, 0.75);
    let q90 = quantile(&s, 0.90);
    let q97 = quantile(&s, 0.97);
    let tail_count = ((n as f64 * 0.04).ceil() as usize).max(1).min(n);
    let tail_mean = s[n - tail_count..].iter().sum::<f64>() / tail_count as f64;
    let p = 2.4;
    let power_mean = (s.iter().map(|v| v.max(0.0).powf(p)).sum::<f64>() / n as f64).powf(1.0 / p);
    let aggregate = 0.30 * q97 + 0.22 * q90 + 0.18 * tail_mean + 0.15 * q75 + 0.10 * power_mean + 0.05 * q50;
    StreamSummary { q50, q75, q90, q97, tail_mean, power_mean, aggregate }
}

/// Normalized Shannon entropy of consecutive row-mask bigrams (reading axis).
pub fn mask_transition_entropy(rows: &[Row]) -> f64 {
    if rows.len() < 10 {
        return 0.0;
    }
    let mut counts: HashMap<u16, usize> = HashMap::new();
    let tot = rows.len() - 1;
    for w in rows.windows(2) {
        let key = ((w[0].mask as u16) << 8) | (w[1].mask as u16);
        *counts.entry(key).or_insert(0) += 1;
    }
    let mut h = 0.0;
    for &c in counts.values() {
        let p = c as f64 / tot as f64;
        h -= p * p.log2();
    }
    let denom = (tot.min(225) as f64).log2();
    if denom > 0.0 { h / denom } else { 0.0 }
}

pub fn biomech_numeric(parsed_rows: &[Row]) -> BioResult {
    // Merge rows within tolerance 2.0ms
    let mut merged: Vec<(f64, u8)> = Vec::with_capacity(parsed_rows.len());
    for r in parsed_rows {
        let m = r.mask & 0x0F;
        if m == 0 {
            continue;
        }
        if let Some(last) = merged.last_mut() {
            if (r.t - last.0).abs() <= 2.0 {
                last.1 |= m;
                continue;
            }
        }
        merged.push((r.t, m));
    }
    let rows: Vec<BioRow> = merged
        .into_iter()
        .map(|(t, mask)| {
            let left = mask & 0b0011;
            let right = mask & 0b1100;
            BioRow {
                t,
                mask,
                row_size: mask.count_ones() as usize,
                left_count: left.count_ones() as usize,
                right_count: right.count_ones() as usize,
                hand_mask: [left, right],
            }
        })
        .collect();
    if rows.is_empty() {
        return BioResult { bio_numeric: 1.0, ..Default::default() };
    }

    // Activity stats
    let (active_duration_s, break_density, avg_nps) = if rows.len() < 2 {
        (1.0, 0.0, rows.len() as f64)
    } else {
        let mut inactive_ms = 0.0;
        let mut break_count = 0usize;
        for w in rows.windows(2) {
            let gap = w[1].t - w[0].t;
            if gap > 1000.0 {
                inactive_ms += gap - 1000.0;
                break_count += 1;
            }
        }
        let dur_ms = (rows[rows.len() - 1].t - rows[0].t - inactive_ms).max(1.0);
        let active_s = dur_ms / 1000.0;
        (active_s, break_count as f64 / (active_s / 60.0).max(1.0), rows.len() as f64 / active_s.max(1.0))
    };

    // Rolling NPS (1000ms and 4000ms)
    let n = rows.len();
    let mut nps1k = vec![0.0_f64; n];
    let mut nps4k = vec![0.0_f64; n];
    let (mut s1, mut s4, mut e) = (0usize, 0usize, 0usize);
    for i in 0..n {
        let t = rows[i].t;
        while e < n && rows[e].t <= t + 1e-9 {
            e += 1;
        }
        while s1 < n && rows[s1].t <= t - 1000.0 {
            s1 += 1;
        }
        while s4 < n && rows[s4].t <= t - 4000.0 {
            s4 += 1;
        }
        nps1k[i] = (e - s1) as f64;
        nps4k[i] = (e - s4) as f64 / 4.0;
    }

    // Stream parameters: (burst_tau, sustain_tau, burst_mix, weight)
    let stream_cfg: [(f64, f64, f64, f64); 7] = [
        (200.0, 2500.0, 0.75, 0.22),    // speed
        (240.0, 3000.0, 0.78, 0.18),    // hand
        (280.0, 2500.0, 0.85, 0.16),    // jack
        (260.0, 3000.0, 0.80, 0.16),    // chordjack
        (450.0, 3500.0, 0.70, 0.12),    // tech
        (1200.0, 10000.0, 0.58, 0.11),  // stamina
        (30000.0, 120000.0, 0.35, 0.05),// course
    ];

    let mut burst_st = [0.0_f64; 7];
    let mut sustain_st = [0.0_f64; 7];
    let mut series: [Vec<f64>; 7] = std::array::from_fn(|_| Vec::with_capacity(n));
    let mut local_raw = Vec::with_capacity(n);

    let mut last_col_t = [f64::NAN; 4];
    let mut last_hand_t = [f64::NAN; 2];
    let mut prev_hand_mask = [0u8; 2];
    let mut hand_stamina = [0.0_f64; 2];
    let mut col_counts = [0usize; 4];
    let mut dt_same_vals = Vec::new();
    let mut dt_hand_vals = Vec::new();
    let mut dt_row_vals = Vec::with_capacity(n);

    let mut mask_counts = [0usize; 16];
    let mut trans_counts = vec![0usize; 256];
    let mut active_trans: Vec<usize> = Vec::new();
    let mut queue: Vec<(f64, u8, i32)> = Vec::with_capacity(n);
    let mut q_head = 0usize;
    let mut mask_total = 0usize;
    let mut trans_total = 0usize;

    let mut prev_row_t = rows[0].t - 1000.0;
    let mut prev_dt_row = 1000.0;
    let mut prev_mask = 0u8;

    let (mut left_load, mut right_load) = (0.0_f64, 0.0_f64);
    let (mut chord_rows, mut three_rows) = (0usize, 0usize);
    let mut overlap_total = 0.0_f64;
    let (mut rot_total, mut eligible_hand) = (0usize, 0usize);
    let mut anchor_total = 0.0_f64;
    let mut fast_jack_total = 0.0_f64;
    let log_base = 24.0_f64.ln();

    for (i, row) in rows.iter().enumerate() {
        let t = row.t;
        let dt_row = (t - prev_row_t).max(1.0);
        dt_row_vals.push(dt_row);
        let mask = row.mask;

        let mut dt_hand = [f64::NAN; 2];
        let mut rotation = [0.0_f64; 2];
        let mut overlap_row = 0.0_f64;
        for h in 0..2 {
            if row.hand_mask[h] == 0 {
                continue;
            }
            if last_hand_t[h].is_finite() {
                let dth = (t - last_hand_t[h]).max(1.0);
                dt_hand[h] = dth;
                dt_hand_vals.push(dth);
                eligible_hand += 1;
                if prev_hand_mask[h] != 0 && (row.hand_mask[h] & prev_hand_mask[h]) == 0 {
                    rotation[h] = 1.0;
                    rot_total += 1;
                }
                if (row.hand_mask[h] & prev_hand_mask[h]) != 0 {
                    overlap_row += 1.0;
                }
            }
        }
        let same_hand_overlap = overlap_row * 0.5;
        overlap_total += same_hand_overlap;

        let mut jack_max = 0.0_f64;
        let mut anchor_row = 0.0_f64;
        for c in 0..4 {
            if (mask & (1 << c)) == 0 {
                continue;
            }
            col_counts[c] += 1;
            if last_col_t[c].is_finite() {
                let dts = (t - last_col_t[c]).max(1.0);
                dt_same_vals.push(dts);
                anchor_row = anchor_row.max(inv_gate(dts, 220.0, 260.0));
                fast_jack_total += inv_gate(dts, 120.0, 150.0);
                jack_max = jack_max.max(strain_rate(dts, 185.0, 35.0, 1.18, 8.0));
            }
        }
        anchor_total += anchor_row;

        left_load += row.left_count as f64;
        right_load += row.right_count as f64;
        if row.row_size >= 2 {
            chord_rows += 1;
        }
        if row.row_size >= 3 {
            three_rows += 1;
        }

        mask_counts[mask as usize] += 1;
        mask_total += 1;
        let tc: i32 = if prev_mask != 0 {
            let code = ((prev_mask as usize) << 4) | (mask as usize);
            if trans_counts[code] == 0 {
                active_trans.push(code);
            }
            trans_counts[code] += 1;
            trans_total += 1;
            code as i32
        } else {
            -1
        };
        queue.push((t, mask, tc));
        while q_head < queue.len() && queue[q_head].0 < t - 750.0 {
            let (_, om, ocode) = queue[q_head];
            mask_counts[om as usize] -= 1;
            mask_total -= 1;
            if ocode >= 0 {
                let oc = ocode as usize;
                trans_counts[oc] -= 1;
                trans_total -= 1;
            }
            q_head += 1;
        }

        let entropy_mask = if mask_total > 0 {
            let mut ent = 0.0;
            for &c in &mask_counts {
                if c > 0 {
                    let p = c as f64 / mask_total as f64;
                    ent -= p * p.log2();
                }
            }
            (ent / 4.0).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let entropy_trans = if trans_total > 0 {
            let mut ent = 0.0;
            active_trans.retain(|&code| trans_counts[code] > 0);
            for &code in &active_trans {
                let p = trans_counts[code] as f64 / trans_total as f64;
                ent -= p * p.log2();
            }
            (ent / 8.0).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let row_chord = (row.row_size.saturating_sub(1)) as f64 / 3.0;
        let mut hand_rates = [0.0_f64; 2];
        let mut hr_count = 0usize;
        for h in 0..2 {
            if row.hand_mask[h] == 0 {
                hand_stamina[h] = decay(hand_stamina[h], 0.0, dt_row, 8000.0);
                continue;
            }
            let hdt = if dt_hand[h].is_finite() { dt_hand[h] } else { 1000.0 };
            let rate = strain_rate(hdt, 180.0, 38.0, 1.10, 8.0);
            hand_rates[hr_count] = rate;
            hr_count += 1;
            hand_stamina[h] = decay(hand_stamina[h], rate, hdt, 8000.0);
        }
        let (hand_max, hand_mean) = if hr_count == 2 {
            (hand_rates[0].max(hand_rates[1]), 0.5 * (hand_rates[0] + hand_rates[1]))
        } else if hr_count == 1 {
            (hand_rates[0], hand_rates[0])
        } else {
            (0.0, 0.0)
        };

        let speed_in = 0.55 * strain_rate(dt_row, 180.0, 40.0, 1.08, 8.0) + 0.30 * hand_max + 0.15 * hand_mean;
        let jack_in = jack_max * (1.0 + 0.20 * row_chord + 0.15 * anchor_row);
        let mut hand_in = 0.0_f64;
        for h in 0..2 {
            if row.hand_mask[h] == 0 {
                continue;
            }
            let hdt = if dt_hand[h].is_finite() { dt_hand[h] } else { 1000.0 };
            let base_r = strain_rate(hdt, 180.0, 38.0, 1.10, 8.0);
            let fast_r = strain_rate(hdt, 205.0, 45.0, 1.05, 8.0);
            hand_in = hand_in.max(0.70 * base_r + 0.30 * rotation[h] * fast_r);
        }
        let chordjack_in = row_chord * (0.55 * jack_in + 0.30 * same_hand_overlap + 0.15 * hand_in);
        let rhythm_chaos = if prev_mask != 0 {
            (((dt_row + 24.0) / (prev_dt_row + 24.0)).log2().abs().min(2.0)) * 0.5
        } else {
            0.0
        };
        let tech_in = 0.32 * rhythm_chaos
            + 0.24 * entropy_mask
            + 0.24 * entropy_trans
            + 0.20 * if mask != prev_mask { 1.0 } else { 0.0 };
        let stamina_in = 0.40 * (1.0 + nps1k[i]).ln() / log_base
            + 0.35 * (1.0 + nps4k[i]).ln() / log_base
            + 0.25 * hand_stamina[0].max(hand_stamina[1]);
        let course_in = stamina_in * gate(active_duration_s, 90.0, 300.0) * (1.0 - 0.25 * gate(break_density, 0.006, 0.018));

        let inputs = [speed_in, hand_in, jack_in, chordjack_in, tech_in, stamina_in, course_in];
        let mut raw = 0.0;
        for s in 0..7 {
            let (bt, st, bm, w) = stream_cfg[s];
            burst_st[s] = decay(burst_st[s], inputs[s], dt_row, bt);
            sustain_st[s] = decay(sustain_st[s], inputs[s], dt_row, st);
            let v = bm * burst_st[s] + (1.0 - bm) * sustain_st[s];
            series[s].push(v);
            raw += w * v;
        }
        local_raw.push(raw);

        for c in 0..4 {
            if (mask & (1 << c)) != 0 {
                last_col_t[c] = t;
            }
        }
        for h in 0..2 {
            if row.hand_mask[h] != 0 {
                last_hand_t[h] = t;
                prev_hand_mask[h] = row.hand_mask[h];
            }
        }
        prev_row_t = t;
        prev_dt_row = dt_row;
        prev_mask = mask;
    }

    let summaries: [StreamSummary; 7] = std::array::from_fn(|s| summarize(&series[s]));
    let weighted_agg: f64 = (0..7).map(|s| stream_cfg[s].3 * summaries[s].aggregate).sum();

    // Section aggregate (400ms, EMA 0.15, decay 0.9)
    let section_agg = {
        let first_t = rows[0].t;
        let mut sec_max: Vec<f64> = Vec::new();
        let mut smoothed = local_raw[0];
        for (i, row) in rows.iter().enumerate() {
            let sec = (((row.t - first_t) / 400.0).max(0.0)) as usize;
            smoothed += 0.15 * (local_raw[i] - smoothed);
            if sec >= sec_max.len() {
                sec_max.resize(sec + 1, 0.0);
            }
            if smoothed > sec_max[sec] {
                sec_max[sec] = smoothed;
            }
        }
        let mut vals: Vec<f64> = sec_max.into_iter().filter(|&v| v > 0.0).collect();
        vals.sort_by(|a, b| b.total_cmp(a));
        if vals.is_empty() {
            0.0
        } else {
            let mut w = 1.0;
            let mut num = 0.0;
            let mut den = 0.0;
            for v in vals {
                num += v * w;
                den += w;
                w *= 0.9;
            }
            num / den
        }
    };

    let raw_agg = 0.80 * weighted_agg + 0.20 * section_agg;
    let log_raw = (1.0 + raw_agg.max(0.0)).ln();
    let bio_numeric = (-2.0 + (log_raw - 4.0) / (7.5 - 4.0) * 22.0).clamp(-2.0, 20.0);

    let mut raw_sorted = local_raw;
    raw_sorted.sort_by(f64::total_cmp);
    let q97_raw = quantile(&raw_sorted, 0.97);
    let q75_raw = quantile(&raw_sorted, 0.75);
    let peak_to_sustain_gap = ((q97_raw - q75_raw) / q97_raw.max(1e-6)).clamp(0.0, 1.0);

    nps1k.sort_by(f64::total_cmp);
    nps4k.sort_by(f64::total_cmp);
    dt_row_vals.sort_by(f64::total_cmp);
    dt_hand_vals.sort_by(f64::total_cmp);
    dt_same_vals.sort_by(f64::total_cmp);

    let q50_1k = quantile(&nps1k, 0.50);
    let q97_1k = quantile(&nps1k, 0.97);
    let log_nps1k_mean = nps1k.iter().map(|v| (1.0 + v.max(0.0)).ln() / log_base).sum::<f64>() / nps1k.len().max(1) as f64;
    let max_c = *col_counts.iter().max().unwrap_or(&0) as f64;
    let min_c = *col_counts.iter().min().unwrap_or(&0) as f64;

    BioResult {
        bio_numeric: (bio_numeric * 10000.0).round() / 10000.0,
        raw_agg: (raw_agg * 10000.0).round() / 10000.0,
        summaries,
        stats: BioStats {
            active_duration_s,
            break_density,
            avg_nps,
            chord_rate: chord_rows as f64 / n.max(1) as f64,
            three_rate: three_rows as f64 / n.max(1) as f64,
            overlap_rate: overlap_total / n.max(1) as f64,
            rotation_rate: rot_total as f64 / eligible_hand.max(1) as f64,
            same_hand_q10: quantile(&dt_hand_vals, 0.10),
            fast_jack_rate: fast_jack_total / dt_same_vals.len().max(1) as f64,
            anchor_rate: anchor_total / n.max(1) as f64,
            anchor_imbalance: (max_c - min_c) / n.max(1) as f64,
            hand_bias: (left_load - right_load).abs() / left_load.max(right_load).max(1e-6),
            peak_to_sustain_gap,
            nps1k_q50: q50_1k,
            nps1k_q75: quantile(&nps1k, 0.75),
            nps1k_q90: quantile(&nps1k, 0.90),
            nps4k_q50: quantile(&nps4k, 0.50),
            nps4k_q75: quantile(&nps4k, 0.75),
            nps4k_q90: quantile(&nps4k, 0.90),
            nps1k_flatness: (q50_1k / q97_1k.max(1e-6)).clamp(0.0, 1.0),
            log_nps1k_mean,
            dt_row_q25: quantile(&dt_row_vals, 0.25),
            dt_row_q50: quantile(&dt_row_vals, 0.50),
            dt_row_q75: quantile(&dt_row_vals, 0.75),
            dt_hand_q25: quantile(&dt_hand_vals, 0.25),
            dt_hand_median: quantile(&dt_hand_vals, 0.50),
            dt_same_q25: quantile(&dt_same_vals, 0.25),
            dt_same_median: quantile(&dt_same_vals, 0.50),
        },
    }
}

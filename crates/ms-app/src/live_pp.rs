//! Live PP calculator powered by `rosu-pp` v4.
//!
//! Computes full-map PP milestones (SS / 98% / 95%) in song select and real-time gradual PP +
//! projected/If-FC PP during live gameplay (and on the results screen) for both osu!mania and
//! osu!standard across osu!lazer and osu!stable.
use crate::watcher::LivePlay;
use rosu_pp::any::{DifficultyAttributes, PerformanceAttributes, ScoreState};
use rosu_pp::model::mode::GameMode;
use rosu_pp::{Beatmap, Difficulty, GradualPerformance, Performance};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};

/// Snapshot of map & live gameplay PP rendered by the Mini HUD window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LivePpSnapshot {
    pub path: PathBuf,
    pub rate: f64,
    pub mods_bits: u32,
    pub lazer: bool,
    pub is_mania: bool,
    pub stars: f64,
    pub ss_pp: f64,
    pub pp_98: f64,
    pub pp_95: f64,
    pub live_pp: Option<f64>,
    pub if_fc_pp: Option<f64>,
    pub live_acc: Option<f64>,
    pub in_play: bool,
    pub hits: Option<LivePlay>,
}

/// Request sent to the background `LivePpWorker` (latest request replaces any queued one).
#[derive(Clone, Debug, PartialEq)]
pub struct LivePpRequest {
    pub path: PathBuf,
    pub rate: f64,
    pub mods_bits: u32,
    pub custom_rate: bool,
    pub lazer: bool,
    pub live: Option<LivePlay>,
}

/// Resolve osu! mod list and effective playback rate into `(mods_bits, eff_rate, custom_rate)`
/// without double-stacking DT/HT with an explicit `clock_rate`.
pub fn resolve_mods_and_rate(mods: Option<&[Value]>, rate: f64) -> (u32, f64, bool) {
    const BITS: [(&str, u32); 13] = [
        ("NF", 1),
        ("EZ", 2),
        ("HD", 8),
        ("HR", 16),
        ("SD", 32),
        ("DT", 64),
        ("HT", 256),
        ("NC", 576),
        ("FL", 1024),
        ("SO", 4096),
        ("PF", 16416),
        ("FI", 1_048_576),
        ("MR", 1_073_741_824),
    ];
    let eff_rate = if rate.is_finite() && rate > 0.05 { rate } else { 1.0 };
    let mut bits = mods.map_or(0u32, |list| {
        list.iter()
            .filter_map(|m| m.get("acronym").or(Some(m)).and_then(Value::as_str))
            .filter_map(|a| BITS.iter().find(|b| b.0.eq_ignore_ascii_case(a)).map(|b| b.1))
            .fold(0u32, |acc, b| acc | b)
    });
    let speed_mask = 64 | 256 | 512;
    let keep_dt = (eff_rate - 1.5).abs() < 1e-3 && (bits & 64 != 0);
    let keep_ht = (eff_rate - 0.75).abs() < 1e-3 && (bits & 256 != 0);
    if !keep_dt && !keep_ht {
        bits &= !speed_mask;
    }
    let custom_rate = !keep_dt && !keep_ht && (eff_rate - 1.0).abs() >= 1e-4;
    (bits, eff_rate, custom_rate)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MapKey {
    path: PathBuf,
    rate_q: i64,
    mods_bits: u32,
    custom_rate: bool,
    lazer: bool,
}

impl MapKey {
    fn from_req(r: &LivePpRequest) -> Self {
        Self {
            path: r.path.clone(),
            rate_q: (r.rate * 10_000.0).round() as i64,
            mods_bits: r.mods_bits,
            custom_rate: r.custom_rate,
            lazer: r.lazer,
        }
    }
}

struct CachedMap {
    key: MapKey,
    map: Beatmap,
    diff: Difficulty,
    is_mania: bool,
    hit_times: Vec<f64>,
    full_attrs: DifficultyAttributes,
    stars: f64,
    ss_pp: f64,
    pp_98: f64,
    pp_95: f64,
    gradual: Option<GradualPerformance>,
    gradual_idx: usize,
    last_diff: Option<DifficultyAttributes>,
}

fn build_diff(bits: u32, rate: f64, custom_rate: bool, lazer: bool) -> Difficulty {
    let mut d = Difficulty::new().mods(bits).lazer(lazer);
    if custom_rate {
        d = d.clock_rate(rate);
    }
    d
}

fn milestone_pp(attrs: &DifficultyAttributes, bits: u32, rate: f64, custom_rate: bool, lazer: bool, acc: f64) -> f64 {
    let mut perf = Performance::new(attrs.clone()).mods(bits).lazer(lazer).accuracy(acc);
    if custom_rate {
        perf = perf.clock_rate(rate);
    }
    let pp = perf.calculate().pp();
    if pp.is_finite() && pp >= 0.0 { pp } else { 0.0 }
}

fn mania_acc_pct(lp: &LivePlay, lazer: bool) -> f64 {
    let total = lp.total_hits();
    if total == 0 {
        return 100.0;
    }
    let perf_w = if lazer { 61.0 } else { 60.0 };
    let num = perf_w * lp.geki as f64
        + 60.0 * lp.n300 as f64
        + 40.0 * lp.katu as f64
        + 20.0 * lp.n100 as f64
        + 10.0 * lp.n50 as f64;
    (100.0 * num / (perf_w * total as f64)).clamp(0.0, 100.0)
}

fn std_acc_pct(lp: &LivePlay) -> f64 {
    let total = lp.n300 + lp.n100 + lp.n50 + lp.misses;
    if total == 0 {
        return 100.0;
    }
    let num = 300.0 * lp.n300 as f64 + 100.0 * lp.n100 as f64 + 50.0 * lp.n50 as f64;
    (100.0 * num / (300.0 * total as f64)).clamp(0.0, 100.0)
}

fn mania_custom_acc(lp: &LivePlay) -> f64 {
    let total = lp.total_hits();
    if total == 0 {
        return 1.0;
    }
    let num = 32.0 * lp.geki as f64
        + 30.0 * lp.n300 as f64
        + 20.0 * lp.katu as f64
        + 10.0 * lp.n100 as f64
        + 5.0 * lp.n50 as f64;
    (num / (32.0 * total as f64)).clamp(0.0, 1.0)
}

fn mania_projected_pp(attrs: &DifficultyAttributes, bits: u32, lazer: bool, lp: &LivePlay) -> Option<f64> {
    let DifficultyAttributes::Mania(m) = attrs else { return None };
    let mut mult = 1.0;
    if bits & 1 != 0 {
        mult *= 0.75; // NF
    }
    if bits & 2 != 0 {
        mult *= 0.5; // EZ
    }
    let full_hits = if lazer {
        (m.n_objects + m.n_hold_notes) as f64
    } else {
        m.n_objects as f64
    };
    let custom_acc = mania_custom_acc(lp);
    let pp = 8.0
        * (m.stars - 0.15).max(0.05).powf(2.2)
        * (5.0 * custom_acc - 4.0).max(0.0)
        * (1.0 + 0.1 * (full_hits / 1500.0).min(1.0))
        * mult;
    pp.is_finite().then_some(pp.max(0.0))
}

fn std_if_fc_pp(attrs: &DifficultyAttributes, bits: u32, rate: f64, custom_rate: bool, lazer: bool, lp: &LivePlay) -> Option<f64> {
    let DifficultyAttributes::Osu(o) = attrs else { return None };
    let total_obj = o.n_objects();
    let passed = lp.n300 + lp.n100 + lp.n50 + lp.misses;
    let remaining = total_obj.saturating_sub(passed);
    let mut perf = Performance::new(attrs.clone())
        .mods(bits)
        .lazer(lazer)
        .combo(o.max_combo)
        .n300(lp.n300 + lp.misses + remaining)
        .n100(lp.n100)
        .n50(lp.n50)
        .misses(0);
    if custom_rate {
        perf = perf.clock_rate(rate);
    }
    let pp = perf.calculate().pp();
    pp.is_finite().then_some(pp.max(0.0))
}

fn extract_diff(attrs: &PerformanceAttributes) -> DifficultyAttributes {
    match attrs {
        PerformanceAttributes::Osu(p) => DifficultyAttributes::Osu(p.difficulty.clone()),
        PerformanceAttributes::Taiko(p) => DifficultyAttributes::Taiko(p.difficulty.clone()),
        PerformanceAttributes::Catch(p) => DifficultyAttributes::Catch(p.difficulty.clone()),
        PerformanceAttributes::Mania(p) => DifficultyAttributes::Mania(p.difficulty.clone()),
    }
}

/// Stateful live PP calculator keeping the parsed beatmap & gradual iterator between polls.
#[derive(Default)]
pub struct LivePpEngine {
    cached: Option<CachedMap>,
}

impl LivePpEngine {
    pub fn compute(&mut self, req: &LivePpRequest) -> Option<LivePpSnapshot> {
        let key = MapKey::from_req(req);
        if self.cached.as_ref().is_none_or(|c| c.key != key) {
            self.cached = Self::load_map(&req.path, req, key);
        }
        let c = self.cached.as_mut()?;
        let mut snap = LivePpSnapshot {
            path: req.path.clone(),
            rate: req.rate,
            mods_bits: req.mods_bits,
            lazer: req.lazer,
            is_mania: c.is_mania,
            stars: c.stars,
            ss_pp: c.ss_pp,
            pp_98: c.pp_98,
            pp_95: c.pp_95,
            live_pp: None,
            if_fc_pp: None,
            live_acc: None,
            in_play: false,
            hits: req.live.clone(),
        };

        let Some(lp) = &req.live else {
            // Returning to song select resets the gradual iterator so the next play starts clean.
            c.gradual = None;
            c.gradual_idx = 0;
            c.last_diff = None;
            return Some(snap);
        };

        snap.in_play = lp.in_play;
        let total_hits = if c.is_mania {
            lp.total_hits()
        } else {
            lp.n300 + lp.n100 + lp.n50 + lp.misses
        };

        if total_hits == 0 {
            snap.live_pp = Some(0.0);
            snap.if_fc_pp = Some(c.ss_pp);
            snap.live_acc = Some(100.0);
            c.gradual = None;
            c.gradual_idx = 0;
            c.last_diff = None;
            return Some(snap);
        }

        let live_acc = if c.is_mania {
            mania_acc_pct(lp, req.lazer)
        } else {
            std_acc_pct(lp)
        };
        snap.live_acc = Some(live_acc);

        let n_objects = c.hit_times.len();
        if n_objects == 0 {
            return Some(snap);
        }

        let target_passed = if !lp.in_play {
            n_objects
        } else if c.is_mania && req.lazer && lp.time_ms.is_finite() && lp.time_ms > 0.0 {
            let by_time = c.hit_times.partition_point(|&t| t <= lp.time_ms);
            by_time.clamp(1, n_objects)
        } else {
            (total_hits as usize).clamp(1, n_objects)
        };

        let mut score_state = ScoreState::new();
        score_state.max_combo = lp.max_combo;
        score_state.n_geki = lp.geki;
        score_state.n300 = lp.n300;
        score_state.n_katu = lp.katu;
        score_state.n100 = lp.n100;
        score_state.n50 = lp.n50;
        score_state.misses = lp.misses;

        let live_pp = if !lp.in_play || target_passed >= n_objects {
            let mut perf = Performance::new(c.full_attrs.clone())
                .mods(req.mods_bits)
                .lazer(req.lazer)
                .state(score_state);
            if req.custom_rate {
                perf = perf.clock_rate(req.rate);
            }
            let pp = perf.calculate().pp();
            pp.is_finite().then_some(pp.max(0.0))
        } else {
            if c.gradual.is_none() || target_passed < c.gradual_idx {
                c.gradual = Some(GradualPerformance::new(c.diff.clone(), &c.map));
                c.gradual_idx = 0;
                c.last_diff = None;
            }
            if target_passed > c.gradual_idx {
                let delta = target_passed - c.gradual_idx;
                if let Some(grad) = c.gradual.as_mut() {
                    if let Some(attrs) = grad.nth(score_state.clone(), delta - 1) {
                        c.gradual_idx = target_passed;
                        c.last_diff = Some(extract_diff(&attrs));
                        let pp = attrs.pp();
                        pp.is_finite().then_some(pp.max(0.0))
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else if let Some(ref last_d) = c.last_diff {
                let mut perf = Performance::new(last_d.clone())
                    .mods(req.mods_bits)
                    .lazer(req.lazer)
                    .passed_objects(c.gradual_idx as u32)
                    .state(score_state);
                if req.custom_rate {
                    perf = perf.clock_rate(req.rate);
                }
                let pp = perf.calculate().pp();
                pp.is_finite().then_some(pp.max(0.0))
            } else {
                None
            }
        };

        snap.live_pp = live_pp;
        snap.if_fc_pp = if c.is_mania {
            mania_projected_pp(&c.full_attrs, req.mods_bits, req.lazer, lp)
        } else {
            std_if_fc_pp(&c.full_attrs, req.mods_bits, req.rate, req.custom_rate, req.lazer, lp)
        };

        Some(snap)
    }

    fn load_map(path: &Path, req: &LivePpRequest, key: MapKey) -> Option<CachedMap> {
        let bytes = std::fs::read(path).ok()?;
        let (bits, rate, custom_rate, lazer) = (req.mods_bits, req.rate, req.custom_rate, req.lazer);
        std::panic::catch_unwind(move || {
            let map = Beatmap::from_bytes(&bytes).ok()?;
            if !matches!(map.mode, GameMode::Osu | GameMode::Mania) {
                return None;
            }
            let is_mania = map.mode == GameMode::Mania;
            let mut hit_times: Vec<f64> = map.hit_objects.iter().map(|h| h.start_time).collect();
            hit_times.sort_by(f64::total_cmp);
            let diff = build_diff(bits, rate, custom_rate, lazer);
            let full_attrs = diff.clone().calculate(&map);
            let stars = full_attrs.stars();
            let ss_pp = milestone_pp(&full_attrs, bits, rate, custom_rate, lazer, 100.0);
            let pp_98 = milestone_pp(&full_attrs, bits, rate, custom_rate, lazer, 98.0);
            let pp_95 = milestone_pp(&full_attrs, bits, rate, custom_rate, lazer, 95.0);
            Some(CachedMap {
                key,
                map,
                diff,
                is_mania,
                hit_times,
                full_attrs,
                stars,
                ss_pp,
                pp_98,
                pp_95,
                gradual: None,
                gradual_idx: 0,
                last_diff: None,
            })
        })
        .ok()
        .flatten()
    }
}

#[derive(Default)]
struct WorkerSlot {
    pending: Option<LivePpRequest>,
    stopped: bool,
}

/// Single-slot latest-wins background worker for `LivePpEngine`.
#[derive(Default)]
pub struct LivePpWorker {
    slot: Mutex<WorkerSlot>,
    wake: Condvar,
}

impl LivePpWorker {
    pub fn request(&self, req: Option<LivePpRequest>) {
        self.slot.lock().unwrap().pending = req;
        self.wake.notify_one();
    }

    pub fn stop(&self) {
        self.slot.lock().unwrap().stopped = true;
        self.wake.notify_one();
    }

    pub fn run(&self, emit: impl Fn(LivePpSnapshot)) {
        let mut engine = LivePpEngine::default();
        loop {
            let req = {
                let mut slot = self.slot.lock().unwrap();
                while slot.pending.is_none() && !slot.stopped {
                    slot = self.wake.wait(slot).unwrap();
                }
                if slot.stopped {
                    return;
                }
                slot.pending.take().unwrap()
            };
            if let Some(snap) = engine.compute(&req) {
                emit(snap);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write_mania_chart(name: &str, with_lns: bool) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ms-livepp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let mut s = String::from(
            "osu file format v14\n\n[General]\nMode: 3\n\n[Metadata]\nTitle:Test\nArtist:Art\nCreator:Map\nVersion:4K\n\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\n\n[TimingPoints]\n0,333.333,4,1,0,100,1,0\n\n[HitObjects]\n",
        );
        for i in 0..400 {
            let x = [64, 192, 320, 448][i % 4];
            let t = 1000 + i * 80;
            if with_lns && i % 2 == 0 {
                s.push_str(&format!("{x},192,{t},128,0,{}:0:0:0:0:\n", t + 140));
            } else {
                s.push_str(&format!("{x},192,{t},1,0,0:0:0:0:\n"));
            }
        }
        std::fs::write(&path, s).unwrap();
        path
    }

    #[test]
    fn resolves_mods_and_custom_rates_without_double_stacking() {
        let dt = vec![json!({"acronym": "DT", "settings": {"speed_change": 1.2}})];
        let (bits, rate, custom) = resolve_mods_and_rate(Some(&dt), 1.2);
        assert_eq!(bits, 0, "custom DT rate strips legacy 1.5x DT bit");
        assert!((rate - 1.2).abs() < 1e-9 && custom);

        let dt_std = vec![json!({"acronym": "DT"})];
        let (bits, rate, custom) = resolve_mods_and_rate(Some(&dt_std), 1.5);
        assert_eq!(bits, 64);
        assert!((rate - 1.5).abs() < 1e-9 && !custom);

        let nf_ez = vec![json!({"acronym": "NF"}), json!({"acronym": "EZ"})];
        let (bits, _, _) = resolve_mods_and_rate(Some(&nf_ez), 1.0);
        assert_eq!(bits, 3);
    }

    #[test]
    fn mania_live_pp_rises_during_play_and_resets_on_restart() {
        let path = write_mania_chart("gradual.osu", false);
        let mut engine = LivePpEngine::default();
        let base = LivePpRequest { path: path.clone(), rate: 1.0, mods_bits: 0, custom_rate: false, lazer: true, live: None };
        let idle = engine.compute(&base).expect("idle pp");
        assert!(idle.ss_pp > idle.pp_98 && idle.pp_98 > idle.pp_95 && idle.pp_95 > 0.0);
        assert!(idle.live_pp.is_none());

        // Mid-play at 100 objects (100% acc)
        let mid = engine.compute(&LivePpRequest {
            live: Some(LivePlay { in_play: true, geki: 95, n300: 5, time_ms: 9000.0, ..LivePlay::default() }),
            ..base.clone()
        }).expect("mid pp");
        let mid_pp = mid.live_pp.expect("live pp");
        assert!(mid_pp > 0.0 && mid_pp <= idle.ss_pp + 1.0, "mid={mid_pp} ss={}", idle.ss_pp);

        // Near end at 350 objects: higher PP than at 100 objects
        let late = engine.compute(&LivePpRequest {
            live: Some(LivePlay { in_play: true, geki: 335, n300: 15, time_ms: 29000.0, ..LivePlay::default() }),
            ..base.clone()
        }).expect("late pp");
        let late_pp = late.live_pp.expect("late live pp");
        assert!(late_pp > mid_pp, "late={late_pp} > mid={mid_pp}");

        // Restart back to 50 objects: gradual iterator resets cleanly
        let restart = engine.compute(&LivePpRequest {
            live: Some(LivePlay { in_play: true, geki: 48, n300: 2, time_ms: 5000.0, ..LivePlay::default() }),
            ..base.clone()
        }).expect("restart pp");
        assert!(restart.live_pp.unwrap() < late_pp);

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn mania_lazer_ln_hits_exceeding_object_count_never_panic() {
        let path = write_mania_chart("ln_lazer.osu", true);
        let mut engine = LivePpEngine::default();
        // 400 objects with 200 LNs -> up to 600 judgements on osu!lazer
        let snap = engine.compute(&LivePpRequest {
            path: path.clone(),
            rate: 1.0,
            mods_bits: 0,
            custom_rate: false,
            lazer: true,
            live: Some(LivePlay { in_play: true, geki: 520, n300: 40, katu: 10, misses: 5, time_ms: 33000.0, ..LivePlay::default() }),
        }).expect("ln live pp");
        assert!(snap.live_pp.is_some_and(|p| p > 0.0 && p.is_finite()));
        assert!(snap.if_fc_pp.is_some_and(|p| p > 0.0 && p.is_finite()));
        let _ = std::fs::remove_file(path);
    }
}

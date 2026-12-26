//! Lightweight persistent disk cache for `ms_dan::DanReport` results.
//! Avoids re-running `ms-dan` (and spawning `msd.exe`) when revisiting charts or previewing rates.

use ms_dan::{
    CelestialEstimate, DanReport, LnCourseEstimate, MinaCalcRoleEstimate, MsdScores,
    ReformEstimate, RoleDan, ShoegazerEstimate, SignicialEstimate,
};
use ms_data::paths::cache;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

static SCANNING: AtomicBool = AtomicBool::new(false);
static CANCEL_SCAN: AtomicBool = AtomicBool::new(false);

pub fn is_scanning() -> bool {
    SCANNING.load(Ordering::Relaxed)
}

pub fn cancel_scan() {
    CANCEL_SCAN.store(true, Ordering::SeqCst);
}

struct ScanGuard(eframe::egui::Context);

impl Drop for ScanGuard {
    fn drop(&mut self) {
        flush();
        SCANNING.store(false, Ordering::SeqCst);
        self.0.request_repaint();
    }
}

/// Pre-cache 4K dan reports on a background thread for `(sha256, rate)` pairs not yet in `dan4k_cache.json`.
/// Returns `true` if a new scan thread was started.
pub fn scan_missing(jobs: Vec<(String, f64)>, ctx: eframe::egui::Context) -> bool {
    if jobs.is_empty() || SCANNING.swap(true, Ordering::SeqCst) {
        return false;
    }
    CANCEL_SCAN.store(false, Ordering::SeqCst);
    let lazer = ms_data::paths::lazer_data();
    let stable = ms_data::paths::stable_store();
    std::thread::spawn(move || {
        let _guard = ScanGuard(ctx.clone());
        for (sha, rate) in jobs {
            if CANCEL_SCAN.load(Ordering::Relaxed) {
                break;
            }
            let key = make_key(&sha, rate, "");
            if contains(&key) {
                continue;
            }
            let path = ms_data::paths::local_file(&sha, &lazer)
                .filter(|p| p.is_file())
                .or_else(|| ms_data::paths::local_file(&sha, &stable).filter(|p| p.is_file()));
            let Some(path) = path else { continue };
            let Ok(bytes) = std::fs::read(&path) else { continue };
            let Ok(chart) = ms_calc::chart::parse(&bytes) else { continue };
            if chart.keys != 4 {
                continue;
            }
            if let Some(rep) = ms_dan::analyze(&chart, rate) {
                put_batched(key, &rep);
                ctx.request_repaint();
            }
        }
    });
    true
}

const CACHE_VERSION: u32 = 1;
const MAX_ENTRIES: usize = 1500;
const FLUSH_BATCH: usize = 25;

struct Store {
    entries: BTreeMap<String, Value>,
    summaries: HashMap<String, Option<(f64, String)>>,
    last_used: HashMap<String, u64>,
    clock: u64,
    unsaved: usize,
}

fn summary_from_value(v: &Value) -> Option<(f64, String)> {
    let pick = if v["reform_isor"].is_object() {
        &v["reform_isor"]
    } else if v["reform_legacy"].is_object() {
        &v["reform_legacy"]
    } else {
        return None;
    };
    Some((pick["dp"].as_f64()?, pick["label"].as_str()?.to_string()))
}

fn summary_from_report(r: &DanReport) -> Option<(f64, String)> {
    r.reform_isor
        .as_ref()
        .or(r.reform_legacy.as_ref())
        .map(|e| (e.dp, e.label.clone()))
}

fn cache_file() -> PathBuf {
    cache().join("dan4k_cache.json")
}

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(|| {
        let mut entries = BTreeMap::new();
        let mut summaries = HashMap::new();
        let mut last_used = HashMap::new();
        let mut clock = 0u64;
        if let Ok(raw) = std::fs::read_to_string(cache_file()) {
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                if v["version"].as_u64() == Some(CACHE_VERSION as u64) {
                    if let Some(obj) = v["entries"].as_object() {
                        for (k, val) in obj {
                            clock += 1;
                            summaries.insert(k.clone(), summary_from_value(val));
                            last_used.insert(k.clone(), clock);
                            entries.insert(k.clone(), val.clone());
                        }
                    }
                }
            }
        }
        Mutex::new(Store { entries, summaries, last_used, clock, unsaved: 0 })
    })
}

pub fn make_key(sha256: &str, rate: f64, mods: &str) -> String {
    let rate_bp = (rate * 10000.0).round() as i64;
    format!("{sha256}|{rate_bp}|{mods}")
}

pub fn contains(key: &str) -> bool {
    store().lock().is_ok_and(|g| g.entries.contains_key(key))
}

pub fn reform_summary(key: &str) -> Option<(f64, String)> {
    let mut guard = store().lock().ok()?;
    let res = guard.summaries.get(key)?.clone();
    guard.clock = guard.clock.wrapping_add(1);
    let tick = guard.clock;
    if let Some(slot) = guard.last_used.get_mut(key) {
        *slot = tick;
    }
    res
}

pub fn get(key: &str) -> Option<DanReport> {
    let mut guard = store().lock().ok()?;
    let report = from_json(guard.entries.get(key)?);
    if report.is_some() {
        guard.clock = guard.clock.wrapping_add(1);
        let tick = guard.clock;
        if let Some(slot) = guard.last_used.get_mut(key) {
            *slot = tick;
        }
    }
    report
}

fn insert_locked(guard: &mut Store, key: String, report: &DanReport) {
    if guard.entries.len() >= MAX_ENTRIES && !guard.entries.contains_key(&key) {
        let victim = guard
            .last_used
            .iter()
            .min_by_key(|(_, &t)| t)
            .map(|(k, _)| k.clone())
            .or_else(|| guard.entries.keys().next().cloned());
        if let Some(old_key) = victim {
            guard.entries.remove(&old_key);
            guard.summaries.remove(&old_key);
            guard.last_used.remove(&old_key);
        }
    }
    guard.clock = guard.clock.wrapping_add(1);
    let tick = guard.clock;
    guard.last_used.insert(key.clone(), tick);
    guard.summaries.insert(key.clone(), summary_from_report(report));
    guard.entries.insert(key, to_json(report));
    guard.unsaved += 1;
}

fn flush_locked(guard: &mut Store) {
    if guard.unsaved == 0 {
        return;
    }
    let path = cache_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let payload = json!({
        "version": CACHE_VERSION,
        "entries": guard.entries,
    });
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, payload.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
        guard.unsaved = 0;
    }
}

pub fn flush() {
    if let Ok(mut guard) = store().lock() {
        flush_locked(&mut guard);
    }
}

pub fn put(key: String, report: &DanReport) {
    let Ok(mut guard) = store().lock() else { return };
    insert_locked(&mut guard, key, report);
    flush_locked(&mut guard);
}

fn put_batched(key: String, report: &DanReport) {
    let Ok(mut guard) = store().lock() else { return };
    insert_locked(&mut guard, key, report);
    if guard.unsaved >= FLUSH_BATCH {
        flush_locked(&mut guard);
    }
}

fn s_engine(s: &str) -> &'static str {
    match s {
        "isor" => "isor",
        "sr_ruler_v3" => "sr_ruler_v3",
        _ => "isor",
    }
}

fn s_source(s: &str) -> &'static str {
    match s {
        "isor_ruler" => "isor_ruler",
        "legacy_sr" => "legacy_sr",
        "legacy_msd" => "legacy_msd",
        _ => "legacy_sr",
    }
}

fn s_route(s: &str) -> &'static str {
    match s {
        "ln" => "ln",
        "hybrid" => "hybrid",
        _ => "rice",
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn reform_to_json(e: &ReformEstimate) -> Value {
    json!({
        "engine": e.engine, "dp": e.dp, "label": e.label, "short": e.short,
        "sublevel": e.sublevel, "confidence": e.confidence, "ruler_used": e.ruler_used,
        "beyond": e.beyond, "corrections": e.corrections, "detail": e.detail,
    })
}

fn reform_from_json(v: &Value) -> Option<ReformEstimate> {
    if v.is_null() { return None; }
    Some(ReformEstimate {
        engine: s_engine(v["engine"].as_str()?),
        dp: v["dp"].as_f64()?,
        label: v["label"].as_str()?.to_string(),
        short: v["short"].as_str()?.to_string(),
        sublevel: v["sublevel"].as_str()?.to_string(),
        confidence: v["confidence"].as_f64().unwrap_or(0.0),
        ruler_used: v["ruler_used"].as_str().unwrap_or("").to_string(),
        beyond: v["beyond"].as_bool().unwrap_or(false),
        corrections: strings(&v["corrections"]),
        detail: v["detail"].as_str().unwrap_or("").to_string(),
    })
}

fn celestial_to_json(e: &CelestialEstimate) -> Value {
    json!({
        "source": e.source, "tier": e.tier, "category": e.category, "short": e.short,
        "label": e.label, "dp": e.dp, "confidence": e.confidence, "beyond": e.beyond,
    })
}

fn celestial_from_json(v: &Value) -> Option<CelestialEstimate> {
    if v.is_null() { return None; }
    Some(CelestialEstimate {
        source: s_source(v["source"].as_str()?),
        tier: v["tier"].as_str()?.to_string(),
        category: v["category"].as_str().unwrap_or("").to_string(),
        short: v["short"].as_str()?.to_string(),
        label: v["label"].as_str()?.to_string(),
        dp: v["dp"].as_f64()?,
        confidence: v["confidence"].as_f64().unwrap_or(0.0),
        beyond: v["beyond"].as_bool().unwrap_or(false),
    })
}

fn to_json(r: &DanReport) -> Value {
    json!({
        "sunny_sr": r.sunny_sr,
        "pbar_max": r.pbar_max,
        "jbar_max": r.jbar_max,
        "xbar_max": r.xbar_max,
        "abar_mean": r.abar_mean,
        "choke_10s_nps": r.choke_10s_nps,
        "bpm": r.bpm,
        "drain_s": r.drain_s,
        "notes": r.notes,
        "ln_ratio": r.ln_ratio,
        "ln_route": r.ln_route,
        "family": r.family,
        "family_confidence": r.family_confidence,
        "family_scores": r.family_scores.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
        "tech_subtype": r.tech_subtype,
        "msd": r.msd.as_ref().map(|m| json!({
            "overall": m.overall, "stream": m.stream, "jumpstream": m.jumpstream,
            "handstream": m.handstream, "stamina": m.stamina, "jackspeed": m.jackspeed,
            "chordjack": m.chordjack, "technical": m.technical,
        })),
        "reform_isor": r.reform_isor.as_ref().map(reform_to_json),
        "reform_legacy": r.reform_legacy.as_ref().map(reform_to_json),
        "reform_minacalc": r.reform_minacalc.as_ref().map(|m| json!({
            "dp": m.dp, "label": m.label, "short": m.short, "sublevel": m.sublevel,
            "confidence": m.confidence, "primary_role": m.primary_role,
            "composite_dan": m.composite_dan, "bottleneck_role": m.bottleneck_role,
            "is_generalist": m.is_generalist, "breakdown_text": m.breakdown_text,
            "explanation": m.explanation,
            "roles": m.roles.iter().map(|rd| json!({
                "role": rd.role, "dan": rd.dan, "label": rd.label, "sublevel": rd.sublevel,
                "position": rd.position, "confidence": rd.confidence, "msd": rd.msd,
            })).collect::<Vec<_>>(),
        })),
        "celestial_isor": r.celestial_isor.as_ref().map(celestial_to_json),
        "celestial_legacy": r.celestial_legacy.as_ref().map(celestial_to_json),
        "signicial": r.signicial.as_ref().map(|s| json!({
            "stage_key": s.stage_key, "label": s.label, "short": s.short,
            "subtitle": s.subtitle, "dp": s.dp, "confidence": s.confidence, "beyond": s.beyond,
        })),
        "shoegazer": r.shoegazer.as_ref().map(|s| json!({
            "stage_key": s.stage_key, "label": s.label, "short": s.short,
            "dp": s.dp, "confidence": s.confidence, "beyond": s.beyond,
        })),
        "ln_course": r.ln_course.as_ref().map(|l| json!({
            "stage_key": l.stage_key, "label": l.label, "short": l.short,
            "dp": l.dp, "confidence": l.confidence, "ln_family": l.ln_family,
            "ln_family_label": l.ln_family_label, "beyond": l.beyond,
        })),
        "recognized_skillsets": r.recognized_skillsets,
        "engine_notes": r.engine_notes,
    })
}

fn from_json(v: &Value) -> Option<DanReport> {
    let msd = if v["msd"].is_object() {
        let m = &v["msd"];
        Some(MsdScores {
            overall: m["overall"].as_f64()?,
            stream: m["stream"].as_f64()?,
            jumpstream: m["jumpstream"].as_f64()?,
            handstream: m["handstream"].as_f64()?,
            stamina: m["stamina"].as_f64()?,
            jackspeed: m["jackspeed"].as_f64()?,
            chordjack: m["chordjack"].as_f64()?,
            technical: m["technical"].as_f64()?,
        })
    } else {
        None
    };

    let reform_minacalc = if v["reform_minacalc"].is_object() {
        let m = &v["reform_minacalc"];
        let roles = m["roles"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|rd| {
                        Some(RoleDan {
                            role: rd["role"].as_str()?.to_string(),
                            dan: rd["dan"].as_str()?.to_string(),
                            label: rd["label"].as_str()?.to_string(),
                            sublevel: rd["sublevel"].as_str()?.to_string(),
                            position: rd["position"].as_f64().unwrap_or(0.0),
                            confidence: rd["confidence"].as_f64().unwrap_or(0.0),
                            msd: rd["msd"].as_f64().unwrap_or(0.0),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(MinaCalcRoleEstimate {
            dp: m["dp"].as_f64()?,
            label: m["label"].as_str()?.to_string(),
            short: m["short"].as_str()?.to_string(),
            sublevel: m["sublevel"].as_str()?.to_string(),
            confidence: m["confidence"].as_f64().unwrap_or(0.0),
            primary_role: m["primary_role"].as_str().unwrap_or("").to_string(),
            composite_dan: m["composite_dan"].as_str().unwrap_or("").to_string(),
            bottleneck_role: m["bottleneck_role"].as_str().unwrap_or("").to_string(),
            is_generalist: m["is_generalist"].as_bool().unwrap_or(false),
            breakdown_text: m["breakdown_text"].as_str().unwrap_or("").to_string(),
            roles,
            explanation: m["explanation"].as_str().unwrap_or("").to_string(),
        })
    } else {
        None
    };

    let signicial = if v["signicial"].is_object() {
        let s = &v["signicial"];
        Some(SignicialEstimate {
            stage_key: s["stage_key"].as_str()?.to_string(),
            label: s["label"].as_str()?.to_string(),
            short: s["short"].as_str()?.to_string(),
            subtitle: s["subtitle"].as_str().unwrap_or("").to_string(),
            dp: s["dp"].as_f64()?,
            confidence: s["confidence"].as_f64().unwrap_or(0.0),
            beyond: s["beyond"].as_bool().unwrap_or(false),
        })
    } else {
        None
    };

    let shoegazer = if v["shoegazer"].is_object() {
        let s = &v["shoegazer"];
        Some(ShoegazerEstimate {
            stage_key: s["stage_key"].as_str()?.to_string(),
            label: s["label"].as_str()?.to_string(),
            short: s["short"].as_str()?.to_string(),
            dp: s["dp"].as_f64()?,
            confidence: s["confidence"].as_f64().unwrap_or(0.0),
            beyond: s["beyond"].as_bool().unwrap_or(false),
        })
    } else {
        None
    };

    let ln_course = if v["ln_course"].is_object() {
        let l = &v["ln_course"];
        Some(LnCourseEstimate {
            stage_key: l["stage_key"].as_str()?.to_string(),
            label: l["label"].as_str()?.to_string(),
            short: l["short"].as_str()?.to_string(),
            dp: l["dp"].as_f64()?,
            confidence: l["confidence"].as_f64().unwrap_or(0.0),
            ln_family: l["ln_family"].as_str().unwrap_or("").to_string(),
            ln_family_label: l["ln_family_label"].as_str().unwrap_or("").to_string(),
            beyond: l["beyond"].as_bool().unwrap_or(false),
        })
    } else {
        None
    };

    let family_scores = v["family_scores"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_f64()?)))
                .collect()
        })
        .unwrap_or_default();

    let recognized_skillsets = v["recognized_skillsets"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .filter_map(|id| ms_dan::find_preset(id).map(|p| p.id))
                .collect()
        })
        .unwrap_or_default();

    Some(DanReport {
        sunny_sr: v["sunny_sr"].as_f64()?,
        pbar_max: v["pbar_max"].as_f64().unwrap_or(0.0),
        jbar_max: v["jbar_max"].as_f64().unwrap_or(0.0),
        xbar_max: v["xbar_max"].as_f64().unwrap_or(0.0),
        abar_mean: v["abar_mean"].as_f64().unwrap_or(0.0),
        choke_10s_nps: v["choke_10s_nps"].as_f64().unwrap_or(0.0),
        bpm: v["bpm"].as_f64().unwrap_or(0.0),
        drain_s: v["drain_s"].as_f64().unwrap_or(0.0),
        notes: v["notes"].as_u64().unwrap_or(0) as usize,
        ln_ratio: v["ln_ratio"].as_f64().unwrap_or(0.0),
        ln_route: s_route(v["ln_route"].as_str().unwrap_or("rice")),
        family: v["family"].as_str().unwrap_or("").to_string(),
        family_confidence: v["family_confidence"].as_f64().unwrap_or(0.0),
        family_scores,
        tech_subtype: v["tech_subtype"].as_str().unwrap_or("generic").to_string(),
        msd,
        reform_isor: reform_from_json(&v["reform_isor"]),
        reform_legacy: reform_from_json(&v["reform_legacy"]),
        reform_minacalc,
        celestial_isor: celestial_from_json(&v["celestial_isor"]),
        celestial_legacy: celestial_from_json(&v["celestial_legacy"]),
        signicial,
        shoegazer,
        ln_course,
        recognized_skillsets,
        engine_notes: strings(&v["engine_notes"]),
    })
}

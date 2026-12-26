//! Bridge to `msd.exe` (MinaCalc MSD) with native-rate interpolation (0.75 / 1.0 / 1.5).
//!
//! Gracefully returns `None` when `msd.exe` is not installed/accessible so all SR-based
//! dan estimators still run cleanly.

use ms_calc::chart::Chart;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

#[derive(Clone, Debug, Default)]
pub struct MsdScores {
    pub overall: f64,
    pub stream: f64,
    pub jumpstream: f64,
    pub handstream: f64,
    pub stamina: f64,
    pub jackspeed: f64,
    pub chordjack: f64,
    pub technical: f64,
}

impl MsdScores {
    pub fn get(&self, key: &str) -> f64 {
        match key {
            "overall" => self.overall,
            "stream" => self.stream,
            "jumpstream" => self.jumpstream,
            "handstream" => self.handstream,
            "stamina" => self.stamina,
            "jackspeed" => self.jackspeed,
            "chordjack" => self.chordjack,
            "technical" => self.technical,
            _ => 0.0,
        }
    }

    pub fn max_skill(&self) -> f64 {
        [
            self.stream,
            self.jumpstream,
            self.handstream,
            self.stamina,
            self.jackspeed,
            self.chordjack,
            self.technical,
        ]
        .into_iter()
        .fold(0.0_f64, f64::max)
    }

    pub fn dominant_skill(&self) -> &'static str {
        let items = [
            ("stream", self.stream),
            ("jumpstream", self.jumpstream),
            ("handstream", self.handstream),
            ("stamina", self.stamina),
            ("jackspeed", self.jackspeed),
            ("chordjack", self.chordjack),
            ("technical", self.technical),
        ];
        items
            .into_iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|p| p.0)
            .unwrap_or("stream")
    }
}

fn find_msd_exe() -> Option<&'static PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| {
        if let Ok(explicit) = std::env::var("OSULENS_MSD") {
            let p = PathBuf::from(explicit);
            if p.is_file() {
                return Some(p);
            }
        }
        let names: &[&str] = if cfg!(windows) {
            &["msd.exe"]
        } else {
            &["msd", "msd-linux-x86_64", "msd.exe"]
        };
        let mut cands = Vec::new();
        for name in names {
            if let Ok(exe) = std::env::current_exe() {
                if let Some(dir) = exe.parent() {
                    cands.push(dir.join(name));
                    cands.push(dir.join("tools").join("bin").join(name));
                    if let Some(up1) = dir.parent() {
                        cands.push(up1.join("tools").join("bin").join(name));
                        if let Some(up2) = up1.parent() {
                            cands.push(up2.join("tools").join("bin").join(name));
                        }
                    }
                }
            }
            if let Ok(cwd) = std::env::current_dir() {
                cands.push(cwd.join("tools").join("bin").join(name));
                cands.push(cwd.join("OsuLens").join("tools").join("bin").join(name));
                cands.push(cwd.join("Dan-Overlay").join("tools").join("bin").join(name));
            }
            // Compile-time workspace root fallback for dev/tests
            cands.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("tools").join("bin").join(name));
        }
        cands.into_iter().find(|p| p.is_file())
    })
    .as_ref()
}

pub fn is_available() -> bool {
    find_msd_exe().is_some()
}

fn calc_native(chart: &Chart, rate: f64) -> Option<MsdScores> {
    let exe = find_msd_exe()?;
    if chart.keys != 4 || chart.t.is_empty() {
        return None;
    }
    let mut rows: BTreeMap<i64, u32> = BTreeMap::new();
    for (&t, &c) in chart.t.iter().zip(chart.col.iter()) {
        // Round to 0.1ms (4 decimal places in seconds) matching minacalc_bridge.py.
        let key = ((t / rate) * 10.0).round() as i64;
        let col = (c as u32).min(3);
        *rows.entry(key).or_insert(0) |= 1 << col;
    }
    let payload: Vec<Value> = rows
        .into_iter()
        .map(|(k, mask)| {
            serde_json::json!({
                "notes": mask,
                "time": k as f64 / 10_000.0,
            })
        })
        .collect();
    let json = serde_json::to_vec(&payload).ok()?;

    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new(exe);
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        if exe.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
            let mut c = Command::new("wine");
            c.arg(exe);
            c
        } else {
            Command::new(exe)
        }
    };
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stdout, &mut buf);
        buf
    });
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&json);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(_) => break None,
        }
    };
    let stdout_bytes = reader.join().ok()?;
    if !status.is_some_and(|s| s.success()) || stdout_bytes.is_empty() {
        return None;
    }
    let v: Value = serde_json::from_slice(&stdout_bytes).ok()?;
    if v.get("error").is_some() {
        return None;
    }
    let get = |k: &str| v.get(k).or_else(|| v.get(k.to_ascii_uppercase().as_str())).and_then(Value::as_f64).unwrap_or(0.0);
    Some(MsdScores {
        overall: get("overall"),
        stream: get("stream"),
        jumpstream: get("jumpstream"),
        handstream: get("handstream"),
        stamina: get("stamina"),
        jackspeed: get("jackspeed"),
        chordjack: get("chordjack"),
        technical: get("technical"),
    })
}

/// Run MinaCalc MSD at `rate`, interpolating custom rates between 0.75 / 1.0 / 1.5.
pub fn calc(chart: &Chart, rate: f64) -> Option<MsdScores> {
    if find_msd_exe().is_none() || chart.keys != 4 || chart.t.is_empty() {
        return None;
    }
    let r = (rate * 10000.0).round() / 10000.0;
    const NATIVE: [f64; 3] = [0.75, 1.0, 1.5];
    if NATIVE.iter().any(|&n| (r - n).abs() < 1e-6) {
        return calc_native(chart, r);
    }
    let (lo, hi, t) = if r < NATIVE[0] {
        (NATIVE[0], NATIVE[1], (r - NATIVE[0]) / (NATIVE[1] - NATIVE[0]))
    } else if r > NATIVE[2] {
        (NATIVE[1], NATIVE[2], 1.0 + (r - NATIVE[2]) / (NATIVE[2] - NATIVE[1]))
    } else if r <= NATIVE[1] {
        (NATIVE[0], NATIVE[1], (r - NATIVE[0]) / (NATIVE[1] - NATIVE[0]))
    } else {
        (NATIVE[1], NATIVE[2], (r - NATIVE[1]) / (NATIVE[2] - NATIVE[1]))
    };
    let (a, b) = std::thread::scope(|s| {
        let hi_job = s.spawn(|| calc_native(chart, hi));
        let lo_res = calc_native(chart, lo);
        let hi_res = hi_job.join().ok().flatten();
        (lo_res, hi_res)
    });
    let (a, b) = (a?, b?);
    let lerp = |x: f64, y: f64| ((x + t * (y - x)).max(0.0) * 10000.0).round() / 10000.0;
    Some(MsdScores {
        overall: lerp(a.overall, b.overall),
        stream: lerp(a.stream, b.stream),
        jumpstream: lerp(a.jumpstream, b.jumpstream),
        handstream: lerp(a.handstream, b.handstream),
        stamina: lerp(a.stamina, b.stamina),
        jackspeed: lerp(a.jackspeed, b.jackspeed),
        chordjack: lerp(a.chordjack, b.chordjack),
        technical: lerp(a.technical, b.technical),
    })
}

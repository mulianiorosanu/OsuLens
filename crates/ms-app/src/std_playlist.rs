//! Isolated osu!standard playlist & score history backed by SQLite (`<cache>/std.db`).
//! Kept in its own database so standard maps/scores never pollute mania's recommender DB.
use crate::app::App;
use crate::fmt;
use crate::theme::{self, px, ACCENT, DIM, TEXT};
use eframe::egui::{self, Align, Color32, Layout, RichText, ScrollArea, Sense, Stroke};
use ms_std::StdReport;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const DB_NAME: &str = "std.db";
const LEGACY_PLAYLIST_JSON: &str = "std_playlist.json";
const LEGACY_HISTORY_JSON: &str = "std_history.json";
const HISTORY_LIMIT: usize = 500;
const MAX_SHOWN: usize = 25;

static FTS5_AVAILABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn fts5_query(q: &str) -> Option<String> {
    if !FTS5_AVAILABLE.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    let tokens: Vec<&str> = q.split_whitespace().collect();
    if tokens.is_empty() || tokens.iter().any(|t| t.chars().count() < 3) {
        return None;
    }
    let expr = tokens
        .into_iter()
        .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ");
    Some(expr)
}

fn db_path() -> PathBuf {
    ms_data::paths::cache().join(DB_NAME)
}

fn with_std_db<T>(f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Option<T> {
    static STD_DB: std::sync::Mutex<Option<Connection>> = std::sync::Mutex::new(None);
    let mut guard = STD_DB.lock().ok()?;
    if guard.is_none() {
        *guard = open_std_db().ok();
    }
    let conn = guard.as_ref()?;
    f(conn).ok()
}

fn open_std_db() -> rusqlite::Result<Connection> {
    let p = db_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let conn = Connection::open(p)?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(2000));
    let _ = conn.execute_batch("PRAGMA journal_mode = WAL;");
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS std_maps (
            path TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            artist TEXT NOT NULL,
            version TEXT NOT NULL,
            creator TEXT NOT NULL,
            bid INTEGER,
            rate REAL NOT NULL,
            mods TEXT NOT NULL,
            stars REAL NOT NULL,
            ar REAL NOT NULL,
            cs REAL NOT NULL,
            od REAL NOT NULL,
            bpm_main REAL NOT NULL,
            drain_secs REAL NOT NULL,
            aim_share REAL NOT NULL,
            ss_pp REAL NOT NULL,
            primary_skill TEXT NOT NULL,
            skills_json TEXT NOT NULL,
            mod_ss_pp_json TEXT NOT NULL,
            added_at INTEGER NOT NULL,
            snoozed_until INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_std_maps_stars ON std_maps(stars);
        CREATE INDEX IF NOT EXISTS idx_std_maps_skill ON std_maps(primary_skill);
        CREATE INDEX IF NOT EXISTS idx_std_maps_ss_pp ON std_maps(ss_pp);
        CREATE INDEX IF NOT EXISTS idx_std_maps_bid ON std_maps(bid);
        CREATE INDEX IF NOT EXISTS idx_std_maps_added ON std_maps(added_at DESC);
        CREATE INDEX IF NOT EXISTS idx_std_maps_bpm ON std_maps(bpm_main DESC);
        CREATE INDEX IF NOT EXISTS idx_std_maps_snooze ON std_maps(snoozed_until);
        CREATE TABLE IF NOT EXISTS std_map_skills (
            path TEXT NOT NULL,
            skill TEXT NOT NULL,
            PRIMARY KEY (skill, path)
        );
        CREATE INDEX IF NOT EXISTS idx_std_map_skills_path ON std_map_skills(path);
        CREATE TABLE IF NOT EXISTS std_scores (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            path TEXT NOT NULL,
            rank TEXT NOT NULL,
            mods TEXT NOT NULL,
            accuracy REAL NOT NULL,
            combo INTEGER NOT NULL,
            max_combo INTEGER NOT NULL,
            n_miss INTEGER NOT NULL,
            pp REAL,
            fc_pp REAL,
            ur REAL,
            played_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_std_scores_path ON std_scores(path);
        CREATE INDEX IF NOT EXISTS idx_std_scores_played ON std_scores(played_at);
        CREATE TABLE IF NOT EXISTS std_top_plays (
            bid INTEGER PRIMARY KEY,
            pp REAL NOT NULL,
            stars REAL NOT NULL,
            acc REAL NOT NULL,
            rank TEXT NOT NULL,
            mods TEXT NOT NULL,
            title TEXT NOT NULL,
            played_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_std_top_pp ON std_top_plays(pp);",
    )?;
    // One-time streaming backfill of normalized `std_map_skills` for existing databases.
    let maps_n: i64 = conn.query_row("SELECT COUNT(*) FROM std_maps", [], |r| r.get(0)).unwrap_or(0);
    let skills_n: i64 = conn.query_row("SELECT COUNT(*) FROM std_map_skills", [], |r| r.get(0)).unwrap_or(0);
    if maps_n > 0 && skills_n == 0 {
        if let Ok(tx) = conn.unchecked_transaction() {
            if let (Ok(mut sel), Ok(mut ins)) = (
                tx.prepare("SELECT path, primary_skill, skills_json FROM std_maps"),
                tx.prepare("INSERT OR IGNORE INTO std_map_skills (path, skill) VALUES (?1, ?2)"),
            ) {
                if let Ok(mut rows) = sel.query([]) {
                    while let Ok(Some(r)) = rows.next() {
                        let Ok(path_s) = r.get::<_, String>(0) else { continue };
                        let primary: String = r.get(1).unwrap_or_default();
                        let skills_s: String = r.get(2).unwrap_or_default();
                        if !primary.is_empty() {
                            let _ = ins.execute(params![&path_s, &primary]);
                        }
                        if let Ok(skills) = serde_json::from_str::<Vec<String>>(&skills_s) {
                            for sk in skills {
                                if !sk.is_empty() {
                                    let _ = ins.execute(params![&path_s, &sk]);
                                }
                            }
                        }
                    }
                }
            }
            let _ = tx.commit();
        }
    }
    // Create and one-time backfill trigram FTS5 index for fast substring search on large libraries.
    if conn
        .execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS std_maps_fts USING fts5(
                path UNINDEXED,
                title,
                artist,
                version,
                creator,
                primary_skill,
                tokenize='trigram'
            );",
        )
        .is_ok()
    {
        let fts_n: i64 = conn
            .query_row("SELECT COUNT(*) FROM std_maps_fts", [], |r| r.get(0))
            .unwrap_or(0);
        if maps_n > 0 && fts_n == 0 {
            let _ = conn.execute(
                "INSERT INTO std_maps_fts (path, title, artist, version, creator, primary_skill)
                 SELECT path, title, artist, version, creator, primary_skill FROM std_maps",
                [],
            );
        }
        FTS5_AVAILABLE.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(conn)
}

const SELECT_STD_MAP_COLS: &str = "SELECT path, title, artist, version, creator, bid, rate, mods, stars,
                        ar, cs, od, bpm_main, drain_secs, aim_share, ss_pp,
                        primary_skill, skills_json, mod_ss_pp_json, added_at, snoozed_until
                 FROM std_maps";

fn row_to_entry(r: &rusqlite::Row<'_>) -> rusqlite::Result<StdPlaylistEntry> {
    let skills_s: String = r.get(17)?;
    let mod_pp_s: String = r.get(18)?;
    Ok(StdPlaylistEntry {
        path: PathBuf::from(r.get::<_, String>(0)?),
        title: r.get(1)?,
        artist: r.get(2)?,
        version: r.get(3)?,
        creator: r.get(4)?,
        bid: r.get(5)?,
        rate: r.get(6)?,
        mods: r.get(7)?,
        stars: r.get(8)?,
        ar: r.get(9)?,
        cs: r.get(10)?,
        od: r.get(11)?,
        bpm_main: r.get(12)?,
        drain_secs: r.get(13)?,
        aim_share: r.get(14)?,
        ss_pp: r.get(15)?,
        primary_skill: r.get(16)?,
        skills: serde_json::from_str(&skills_s).unwrap_or_default(),
        mod_ss_pp: serde_json::from_str(&mod_pp_s).unwrap_or_default(),
        added_at: r.get(19)?,
        snoozed_until: r.get(20)?,
    })
}

fn upsert_map(conn: &Connection, e: &StdPlaylistEntry) -> rusqlite::Result<()> {
    let path_s = e.path.to_string_lossy();
    let skills_json = serde_json::to_string(&e.skills).unwrap_or_else(|_| "[]".to_string());
    let mod_pp_json = serde_json::to_string(&e.mod_ss_pp).unwrap_or_else(|_| "[]".to_string());
    conn.execute(
        "INSERT OR REPLACE INTO std_maps (
            path, title, artist, version, creator, bid, rate, mods, stars,
            ar, cs, od, bpm_main, drain_secs, aim_share, ss_pp,
            primary_skill, skills_json, mod_ss_pp_json, added_at, snoozed_until
        ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)",
        params![
            path_s.as_ref(),
            e.title,
            e.artist,
            e.version,
            e.creator,
            e.bid,
            e.rate,
            e.mods,
            e.stars,
            e.ar,
            e.cs,
            e.od,
            e.bpm_main,
            e.drain_secs,
            e.aim_share,
            e.ss_pp,
            e.primary_skill,
            skills_json,
            mod_pp_json,
            e.added_at,
            e.snoozed_until,
        ],
    )?;
    conn.execute("DELETE FROM std_map_skills WHERE path = ?1", params![path_s.as_ref()])?;
    if !e.primary_skill.is_empty() {
        conn.execute(
            "INSERT OR IGNORE INTO std_map_skills (path, skill) VALUES (?1, ?2)",
            params![path_s.as_ref(), e.primary_skill],
        )?;
    }
    for sk in &e.skills {
        if !sk.is_empty() {
            conn.execute(
                "INSERT OR IGNORE INTO std_map_skills (path, skill) VALUES (?1, ?2)",
                params![path_s.as_ref(), sk],
            )?;
        }
    }
    if FTS5_AVAILABLE.load(std::sync::atomic::Ordering::Relaxed) {
        let _ = conn.execute("DELETE FROM std_maps_fts WHERE path = ?1", params![path_s.as_ref()]);
        let _ = conn.execute(
            "INSERT INTO std_maps_fts (path, title, artist, version, creator, primary_skill)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![path_s.as_ref(), e.title, e.artist, e.version, e.creator, e.primary_skill],
        );
    }
    Ok(())
}

fn insert_score(conn: &Connection, r: &StdScoreRecord) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO std_scores (
            path, rank, mods, accuracy, combo, max_combo, n_miss, pp, fc_pp, ur, played_at
        ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
        params![
            r.path.to_string_lossy().as_ref(),
            r.rank,
            r.mods,
            r.accuracy,
            r.combo,
            r.max_combo,
            r.n_miss,
            r.pp,
            r.fc_pp,
            r.ur,
            r.played_at,
        ],
    )?;
    Ok(())
}
const SKILL_FILTERS: &[&str] = &[
    "All",
    "Aim / Jump",
    "Stream",
    "Speed",
    "Burst / FC",
    "Tech / Slider",
    "Flow Aim",
    "Precision",
    "Reading",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StdTab {
    #[default]
    Pp,
    Library,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StdSort {
    #[default]
    Recommended,
    Recent,
    Stars,
    Bpm,
    Pp,
    Title,
}

impl StdSort {
    pub fn label(self) -> &'static str {
        match self {
            StdSort::Recommended => "PP Fit",
            StdSort::Recent => "Recent",
            StdSort::Stars => "Stars",
            StdSort::Bpm => "BPM",
            StdSort::Pp => "SS PP",
            StdSort::Title => "Title",
        }
    }

    pub fn next(self) -> Self {
        match self {
            StdSort::Recommended => StdSort::Stars,
            StdSort::Stars => StdSort::Bpm,
            StdSort::Bpm => StdSort::Pp,
            StdSort::Pp => StdSort::Recent,
            StdSort::Recent => StdSort::Title,
            StdSort::Title => StdSort::Recommended,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StdPlaylistEntry {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub creator: String,
    pub bid: Option<i64>,
    pub rate: f64,
    pub mods: String,
    pub stars: f64,
    pub ar: f64,
    pub cs: f64,
    pub od: f64,
    pub bpm_main: f64,
    pub drain_secs: f64,
    pub aim_share: f64,
    pub ss_pp: f64,
    pub primary_skill: String,
    pub skills: Vec<String>,
    pub added_at: i64,
    #[serde(default)]
    pub snoozed_until: i64,
    #[serde(default)]
    pub mod_ss_pp: Vec<ms_std::ModPp>,
}

impl StdPlaylistEntry {
    pub fn from_report(path: PathBuf, rep: &StdReport) -> Self {
        let ss_pp = rep.pp_milestones.last().map_or(0.0, |m| m.total);
        Self {
            path,
            title: rep.title.clone(),
            artist: rep.artist.clone(),
            version: rep.version.clone(),
            creator: rep.creator.clone(),
            bid: rep.bid,
            rate: rep.rate,
            mods: rep.mods.clone(),
            stars: rep.stars,
            ar: rep.ar,
            cs: rep.cs,
            od: rep.od,
            bpm_main: rep.bpm.main,
            drain_secs: rep.drain_secs,
            aim_share: rep.aim_share,
            ss_pp,
            primary_skill: rep.primary_skill.clone(),
            skills: rep.skills.iter().map(|s| s.label.clone()).collect(),
            added_at: ms_data::store::now() as i64,
            snoozed_until: 0,
            mod_ss_pp: rep.mod_ss_pp.clone(),
        }
    }

    /// Return `(stars, ss_pp)` for the selected scout mod (`"NM"`, `"HD"`, `"HR"`, `"DT"`).
    pub fn for_mod(&self, scout_mod: &str) -> (f64, f64) {
        if let Some(m) = self.mod_ss_pp.iter().find(|m| m.mods.eq_ignore_ascii_case(scout_mod)) {
            (m.stars, m.ss_pp)
        } else {
            (self.stars, self.ss_pp)
        }
    }

    pub fn search_text(&self) -> String {
        format!("{} - {} [{}]", self.artist, self.title, self.version)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StdScoreRecord {
    pub path: PathBuf,
    pub rank: String,
    pub mods: String,
    pub accuracy: f64,
    pub combo: u32,
    pub max_combo: u32,
    pub n_miss: u32,
    pub pp: Option<f64>,
    pub fc_pp: Option<f64>,
    pub ur: Option<f64>,
    pub played_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StdTopPlay {
    pub bid: i64,
    pub pp: f64,
    pub stars: f64,
    pub acc: f64,
    pub rank: String,
    pub mods: String,
    pub title: String,
    pub played_at: String,
}

#[derive(Default)]
pub struct StdHistory {
    pub records: Vec<StdScoreRecord>,
    pub top_plays: Vec<StdTopPlay>,
    pub session_plays: u32,
    pub session_best_pp: Option<f64>,
}

impl StdHistory {
    pub fn load() -> Self {
        let mut records = Vec::new();
        let mut top_plays = Vec::new();
        with_std_db(|conn| {
            let existing: i64 = conn
                .query_row("SELECT COUNT(*) FROM std_scores", [], |r| r.get(0))
                .unwrap_or(0);
            if existing == 0 {
                let legacy = ms_data::paths::cache().join(LEGACY_HISTORY_JSON);
                if let Ok(raw) = std::fs::read_to_string(&legacy) {
                    if let Ok(old) = serde_json::from_str::<Vec<StdScoreRecord>>(&raw) {
                        for r in &old {
                            let _ = insert_score(conn, r);
                        }
                    }
                }
            }
            if let Ok(mut stmt) = conn.prepare(
                "SELECT path, rank, mods, accuracy, combo, max_combo, n_miss, pp, fc_pp, ur, played_at
                 FROM (SELECT * FROM std_scores ORDER BY id DESC LIMIT ?1) ORDER BY id ASC",
            ) {
                if let Ok(rows) = stmt.query_map(params![HISTORY_LIMIT as i64], |r| {
                    Ok(StdScoreRecord {
                        path: PathBuf::from(r.get::<_, String>(0)?),
                        rank: r.get(1)?,
                        mods: r.get(2)?,
                        accuracy: r.get(3)?,
                        combo: r.get(4)?,
                        max_combo: r.get(5)?,
                        n_miss: r.get(6)?,
                        pp: r.get(7)?,
                        fc_pp: r.get(8)?,
                        ur: r.get(9)?,
                        played_at: r.get(10)?,
                    })
                }) {
                    records = rows.flatten().collect();
                }
            }
            if let Ok(mut stmt) = conn.prepare(
                "SELECT bid, pp, stars, acc, rank, mods, title, played_at
                 FROM std_top_plays ORDER BY pp DESC",
            ) {
                if let Ok(rows) = stmt.query_map([], |r| {
                    Ok(StdTopPlay {
                        bid: r.get(0)?,
                        pp: r.get(1)?,
                        stars: r.get(2)?,
                        acc: r.get(3)?,
                        rank: r.get(4)?,
                        mods: r.get(5)?,
                        title: r.get(6)?,
                        played_at: r.get(7)?,
                    })
                }) {
                    top_plays = rows.flatten().collect();
                }
            }
            Ok(())
        });
        Self { records, top_plays, session_plays: 0, session_best_pp: None }
    }

    pub fn replace_top_plays(&mut self, mut plays: Vec<StdTopPlay>) {
        plays.sort_by(|a, b| b.pp.total_cmp(&a.pp));
        with_std_db(|conn| {
            if let Ok(tx) = conn.unchecked_transaction() {
                let _ = tx.execute("DELETE FROM std_top_plays", []);
                for p in &plays {
                    let _ = tx.execute(
                        "INSERT OR REPLACE INTO std_top_plays (bid, pp, stars, acc, rank, mods, title, played_at)
                         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                        params![p.bid, p.pp, p.stars, p.acc, p.rank, p.mods, p.title, p.played_at],
                    );
                }
                let _ = tx.commit();
            }
            Ok(())
        });
        self.top_plays = plays;
    }

    /// Return `(top1_pp, sweet_spot_pp, floor_pp, avg_top_stars)` from synced online top plays.
    pub fn top_stats(&self) -> Option<(f64, f64, f64, f64)> {
        if self.top_plays.is_empty() {
            return None;
        }
        let n = self.top_plays.len();
        let top1 = self.top_plays[0].pp;
        let sweet = self.top_plays[n.min(20) - 1].pp;
        let floor = self.top_plays[n - 1].pp;
        let avg_sr_n = n.min(25);
        let avg_sr = self.top_plays.iter().take(avg_sr_n).map(|p| p.stars).sum::<f64>() / avg_sr_n as f64;
        Some((top1, sweet, floor, avg_sr))
    }

    pub fn record(&mut self, res: &crate::app::StdResult) {
        let pp = res.play_pp.as_ref().map(|p| p.pp);
        let fc_pp = res.play_pp.as_ref().map(|p| p.fc_pp);
        self.session_plays = self.session_plays.saturating_add(1);
        if let Some(v) = pp {
            self.session_best_pp = Some(self.session_best_pp.map_or(v, |cur| cur.max(v)));
        }
        let rec = StdScoreRecord {
            path: res.path.clone(),
            rank: res.rank.clone(),
            mods: res.mods.clone(),
            accuracy: res.accuracy,
            combo: res.combo,
            max_combo: res.max_combo,
            n_miss: res.n_miss,
            pp,
            fc_pp,
            ur: res.ur,
            played_at: ms_data::store::now() as i64,
        };
        with_std_db(|conn| insert_score(conn, &rec));
        self.records.push(rec);
        if self.records.len() > HISTORY_LIMIT {
            let excess = self.records.len() - HISTORY_LIMIT;
            self.records.drain(0..excess);
        }
    }

    pub fn summary(&self) -> (usize, Option<f64>, Option<f64>, Option<f64>) {
        let n = self.records.len();
        if n == 0 {
            return (0, None, None, None);
        }
        let best_pp = self.records.iter().filter_map(|r| r.pp).reduce(f64::max);
        let avg_acc = Some(self.records.iter().map(|r| r.accuracy).sum::<f64>() / n as f64);
        let ur_vals: Vec<f64> = self.records.iter().filter_map(|r| r.ur).collect();
        let avg_ur = (!ur_vals.is_empty()).then(|| ur_vals.iter().sum::<f64>() / ur_vals.len() as f64);
        (n, best_pp, avg_acc, avg_ur)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PlayedFilter {
    #[default]
    All,
    Unplayed,
    Played,
}

impl PlayedFilter {
    pub fn label(self) -> &'static str {
        match self {
            PlayedFilter::All => "All",
            PlayedFilter::Unplayed => "Unplayed",
            PlayedFilter::Played => "Played",
        }
    }

    pub fn next(self) -> Self {
        match self {
            PlayedFilter::All => PlayedFilter::Unplayed,
            PlayedFilter::Unplayed => PlayedFilter::Played,
            PlayedFilter::Played => PlayedFilter::All,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StdViewKey {
    db_rev: u64,
    history_len: usize,
    top_len: usize,
    tab: StdTab,
    pp_mod: String,
    query: String,
    skills: Vec<String>,
    min_sr_bp: i64,
    max_sr_bp: i64,
    sort: StdSort,
    played_filter: PlayedFilter,
    random_mode: bool,
    random_seed: u64,
    show_snoozed: bool,
    snooze_bucket: i64,
}

fn path_hash(path: &std::path::Path, seed: u64) -> u64 {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x517C_C1B7_2722_0A95;
    for &b in path.to_string_lossy().as_bytes() {
        x = (x ^ u64::from(b)).wrapping_mul(0x1000_0000_01B3);
    }
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn recommended_score(
    e: &StdPlaylistEntry,
    active_mod: &str,
    ref_pp: Option<f64>,
    top_stats: Option<(f64, f64, f64, f64)>,
    ref_sr: Option<f64>,
) -> f64 {
    let target_pp = ref_pp.unwrap_or(0.0);
    let top1_pp = top_stats.map(|(t1, _, _, _)| t1).unwrap_or(target_pp * 1.25);
    let (eff_sr, eff_ss) = e.for_mod(active_mod);
    let est_98 = eff_ss * 0.85;
    if target_pp > 10.0 {
        let gain = est_98 - target_pp;
        let mut s = -gain.abs();
        if gain > 0.0 && est_98 <= top1_pp * 1.25 {
            s += 25.0;
        }
        if let Some(sr) = ref_sr {
            s -= (eff_sr - sr).abs() * 12.0;
        }
        s
    } else if let Some(sr) = ref_sr {
        -(eff_sr - sr).abs()
    } else {
        eff_ss
    }
}

struct StdQueryFilter {
    where_sql: String,
    args: Vec<rusqlite::types::Value>,
    order_sql: &'static str,
    tab: StdTab,
    sort: StdSort,
    played_filter: PlayedFilter,
    random_mode: bool,
    random_seed: u64,
    active_mod: String,
    top_stats: Option<(f64, f64, f64, f64)>,
    top_by_bid: std::collections::HashMap<i64, f64>,
    pb_by_path: std::collections::HashMap<PathBuf, Option<f64>>,
    pb_by_bid: std::collections::HashMap<i64, Option<f64>>,
    ref_pp: Option<f64>,
    floor_pp: Option<f64>,
    ref_sr: Option<f64>,
}

impl StdQueryFilter {
    fn fast_sql(&self) -> bool {
        self.tab == StdTab::Library
            && !self.random_mode
            && self.sort != StdSort::Recommended
            && self.played_filter == PlayedFilter::All
    }

    fn matches_runtime(&self, e: &StdPlaylistEntry) -> bool {
        let pb = self
            .pb_by_path
            .get(&e.path)
            .copied()
            .or_else(|| e.bid.filter(|&b| b > 0).and_then(|b| self.pb_by_bid.get(&b).copied()));
        let played = pb.is_some();
        match self.played_filter {
            PlayedFilter::All => {}
            PlayedFilter::Played if !played => return false,
            PlayedFilter::Unplayed if played => return false,
            _ => {}
        }
        if self.tab == StdTab::Pp {
            let (_, eff_ss) = e.for_mod(&self.active_mod);
            if let Some(Some(pb_pp)) = pb {
                if eff_ss > 0.0 && pb_pp >= eff_ss * 0.99 {
                    return false;
                }
            }
            if let Some(bid) = e.bid {
                if let Some(&top_pp) = self.top_by_bid.get(&bid) {
                    if eff_ss > 0.0 && top_pp >= eff_ss * 0.97 {
                        return false;
                    }
                }
            }
            if let Some(floor) = self.floor_pp {
                if eff_ss * 0.95 < floor {
                    return false;
                }
            }
            if self.random_mode {
                if let Some((top1, _, _, _)) = self.top_stats {
                    if eff_ss * 0.85 > top1 * 1.35 {
                        return false;
                    }
                }
            }
        }
        true
    }
}

enum StdQueryReq {
    RefreshView {
        seq: u64,
        key: StdViewKey,
        filter: StdQueryFilter,
    },
    PickNext {
        seq: u64,
        view_key: StdViewKey,
        target_offset: usize,
        rec_cursor: Option<(f64, String)>,
        rand_cursor: Option<(u64, String)>,
        visible_paths: Vec<PathBuf>,
        filter: StdQueryFilter,
    },
}

pub struct StdViewResult {
    seq: u64,
    key: StdViewKey,
    visible: Vec<StdPlaylistEntry>,
    visible_total: usize,
}

pub struct StdPickResult {
    seq: u64,
    view_key: StdViewKey,
    entry: Option<StdPlaylistEntry>,
    rec_cursor: Option<(f64, String)>,
    rand_cursor: Option<(u64, String)>,
}

fn run_view_query(conn: Option<&Connection>, filter: &StdQueryFilter) -> (Vec<StdPlaylistEntry>, usize) {
    let Some(conn) = conn else { return (Vec::new(), 0) };
    let mut visible = Vec::new();
    let mut visible_total = 0usize;

    if filter.fast_sql() {
        let count_sql = format!("SELECT COUNT(*) FROM std_maps {}", filter.where_sql);
        visible_total = conn
            .query_row(&count_sql, rusqlite::params_from_iter(filter.args.iter()), |r| r.get::<_, i64>(0))
            .unwrap_or(0)
            .max(0) as usize;
        let page_sql = format!("{SELECT_STD_MAP_COLS} {} {} LIMIT {MAX_SHOWN}", filter.where_sql, filter.order_sql);
        if let Ok(mut stmt) = conn.prepare(&page_sql) {
            if let Ok(rows) = stmt.query_map(rusqlite::params_from_iter(filter.args.iter()), row_to_entry) {
                visible = rows.flatten().collect();
            }
        }
        return (visible, visible_total);
    }

    let stream_sql = format!("{SELECT_STD_MAP_COLS} {} {}", filter.where_sql, filter.order_sql);
    let Ok(mut stmt) = conn.prepare(&stream_sql) else { return (visible, visible_total) };
    let Ok(mut rows) = stmt.query(rusqlite::params_from_iter(filter.args.iter())) else { return (visible, visible_total) };

    // Bounded accumulators: never hold the entire library in RAM.
    let mut by_skill: std::collections::BTreeMap<String, Vec<(u64, StdPlaylistEntry)>> =
        std::collections::BTreeMap::new();
    let mut top_scored: Vec<(f64, StdPlaylistEntry)> = Vec::with_capacity(MAX_SHOWN + 1);

    while let Ok(Some(r)) = rows.next() {
        let Ok(e) = row_to_entry(r) else { continue };
        if !filter.matches_runtime(&e) {
            continue;
        }
        visible_total += 1;

        if filter.random_mode {
            let h = path_hash(&e.path, filter.random_seed);
            let bucket = by_skill.entry(e.primary_skill.clone()).or_default();
            if bucket.len() < MAX_SHOWN {
                bucket.push((h, e));
                if bucket.len() == MAX_SHOWN {
                    bucket.sort_by_key(|(k, _)| *k);
                }
            } else if let Some(last) = bucket.last() {
                if h < last.0 {
                    let pos = bucket.partition_point(|(k, _)| *k <= h);
                    bucket.insert(pos, (h, e));
                    bucket.truncate(MAX_SHOWN);
                }
            }
        } else if filter.sort == StdSort::Recommended {
            let score = recommended_score(&e, &filter.active_mod, filter.ref_pp, filter.top_stats, filter.ref_sr);
            if top_scored.len() < MAX_SHOWN {
                top_scored.push((score, e));
                if top_scored.len() == MAX_SHOWN {
                    top_scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.path.cmp(&b.1.path)));
                }
            } else if let Some(last) = top_scored.last() {
                if score.total_cmp(&last.0).then_with(|| last.1.path.cmp(&e.path)).is_gt() {
                    let pos = top_scored.partition_point(|(s, existing)| {
                        s.total_cmp(&score).then_with(|| e.path.cmp(&existing.path)).is_gt()
                    });
                    top_scored.insert(pos, (score, e));
                    top_scored.truncate(MAX_SHOWN);
                }
            }
        } else if visible.len() < MAX_SHOWN {
            visible.push(e);
        }
    }

    if filter.random_mode {
        let mut buckets: Vec<Vec<(u64, StdPlaylistEntry)>> = by_skill
            .into_values()
            .map(|mut b| {
                b.sort_by_key(|(k, _)| *k);
                b
            })
            .collect();
        buckets.sort_by_key(|b| {
            b.first()
                .map_or(0, |(_, e)| path_hash(&e.path, filter.random_seed ^ 0xA5A5_A5A5))
        });
        let mut round = 0usize;
        while visible.len() < MAX_SHOWN {
            let mut added_any = false;
            for b in &mut buckets {
                if visible.len() >= MAX_SHOWN {
                    break;
                }
                if round < b.len() {
                    visible.push(b[round].1.clone());
                    added_any = true;
                }
            }
            if !added_any {
                break;
            }
            round += 1;
        }
    } else if filter.sort == StdSort::Recommended {
        top_scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.path.cmp(&b.1.path)));
        visible = top_scored.into_iter().map(|(_, e)| e).collect();
    }

    (visible, visible_total)
}

fn run_pick_query(
    conn: Option<&Connection>,
    filter: &StdQueryFilter,
    target_offset: usize,
    rec_cursor: Option<(f64, String)>,
    rand_cursor: Option<(u64, String)>,
    visible_paths: &[PathBuf],
) -> (Option<StdPlaylistEntry>, Option<(f64, String)>, Option<(u64, String)>) {
    let Some(conn) = conn else { return (None, None, None) };

    if filter.fast_sql() {
        let sql = format!(
            "{SELECT_STD_MAP_COLS} {} {} LIMIT 1 OFFSET {target_offset}",
            filter.where_sql, filter.order_sql
        );
        if let Ok(mut stmt) = conn.prepare(&sql) {
            if let Ok(mut rows) = stmt.query(rusqlite::params_from_iter(filter.args.iter())) {
                if let Ok(Some(r)) = rows.next() {
                    return (row_to_entry(r).ok(), None, None);
                }
            }
        }
        return (None, None, None);
    }

    let stream_sql = format!("{SELECT_STD_MAP_COLS} {} {}", filter.where_sql, filter.order_sql);
    let Ok(mut stmt) = conn.prepare(&stream_sql) else { return (None, None, None) };
    let Ok(mut rows) = stmt.query(rusqlite::params_from_iter(filter.args.iter())) else { return (None, None, None) };

    if !filter.random_mode && filter.sort != StdSort::Recommended {
        let mut matched = 0usize;
        while let Ok(Some(r)) = rows.next() {
            let Ok(e) = row_to_entry(r) else { continue };
            if !filter.matches_runtime(&e) {
                continue;
            }
            if matched == target_offset {
                return (Some(e), None, None);
            }
            matched += 1;
        }
        return (None, None, None);
    }

    if !filter.random_mode && filter.sort == StdSort::Recommended {
        let mut best: Option<(f64, String, StdPlaylistEntry)> = None;
        while let Ok(Some(r)) = rows.next() {
            let Ok(e) = row_to_entry(r) else { continue };
            if !filter.matches_runtime(&e) {
                continue;
            }
            let s = recommended_score(&e, &filter.active_mod, filter.ref_pp, filter.top_stats, filter.ref_sr);
            let ps = e.path.to_string_lossy().into_owned();
            if let Some((prev_s, ref prev_p)) = rec_cursor {
                let after = s.total_cmp(&prev_s).then_with(|| prev_p.cmp(&ps)).is_lt();
                if !after {
                    continue;
                }
            }
            let better = match &best {
                None => true,
                Some((bs, bp, _)) => s.total_cmp(bs).then_with(|| bp.cmp(&ps)).is_gt(),
            };
            if better {
                best = Some((s, ps, e));
            }
        }
        return match best {
            Some((s, ps, e)) => (Some(e), Some((s, ps)), None),
            None => (None, None, None),
        };
    }

    let vis: std::collections::HashSet<&std::path::Path> = visible_paths.iter().map(PathBuf::as_path).collect();
    let mut best: Option<(u64, String, StdPlaylistEntry)> = None;
    while let Ok(Some(r)) = rows.next() {
        let Ok(e) = row_to_entry(r) else { continue };
        if vis.contains(e.path.as_path()) {
            continue;
        }
        if !filter.matches_runtime(&e) {
            continue;
        }
        let h = path_hash(&e.path, filter.random_seed);
        let ps = e.path.to_string_lossy().into_owned();
        if let Some((prev_h, ref prev_p)) = rand_cursor {
            if (h, ps.as_str()) <= (prev_h, prev_p.as_str()) {
                continue;
            }
        }
        let better = match &best {
            None => true,
            Some((bh, bp, _)) => (h, ps.as_str()) < (*bh, bp.as_str()),
        };
        if better {
            best = Some((h, ps, e));
        }
    }
    match best {
        Some((h, ps, e)) => (Some(e), None, Some((h, ps))),
        None => (None, None, None),
    }
}

pub struct StdPlaylist {
    pub tab: StdTab,
    pub pp_mod: String,
    pub query: String,
    pub skills: std::collections::BTreeSet<String>,
    pub min_sr: f64,
    pub max_sr: f64,
    pub sort: StdSort,
    pub played_filter: PlayedFilter,
    pub random_mode: bool,
    pub random_seed: u64,
    pub last_picked: Option<PathBuf>,
    pub show_snoozed: bool,
    pub scanning: bool,
    pub syncing_top: bool,
    pub auto_synced_top: bool,
    pub pending_next_key: bool,
    pub pending_skip_key: bool,
    pub scan_status: String,
    pub scan_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub scan_added: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    // SQLite-backed O(page size) cached view & summary (never loads the full library into RAM).
    db_rev: u64,
    summary_rev: Option<(u64, i64)>,
    total_count: usize,
    snoozed_count: usize,
    max_stars: f64,
    skill_counts: Vec<(String, usize)>,
    view_key: Option<StdViewKey>,
    requested_view_key: Option<StdViewKey>,
    query_tx: Option<std::sync::mpsc::Sender<StdQueryReq>>,
    query_seq: u64,
    pending_view_seq: u64,
    pending_pick_seq: Option<u64>,
    querying: bool,
    visible: Vec<StdPlaylistEntry>,
    visible_total: usize,
    pick_offset: usize,
    pick_rec_cursor: Option<(f64, String)>,
    pick_rand_cursor: Option<(u64, String)>,
    picked_entry: Option<StdPlaylistEntry>,
    picked_cache_key: Option<(u64, PathBuf)>,
    recent_cache_key: Option<(u64, usize)>,
    recent_labels: std::collections::HashMap<PathBuf, String>,
    hist_bid_cache_key: Option<(u64, usize)>,
    hist_path_to_bid: std::collections::HashMap<PathBuf, i64>,
}

impl Default for StdPlaylist {
    fn default() -> Self {
        Self::load()
    }
}

impl StdPlaylist {
    pub fn load() -> Self {
        with_std_db(|conn| {
            let existing: i64 = conn
                .query_row("SELECT COUNT(*) FROM std_maps", [], |r| r.get(0))
                .unwrap_or(0);
            if existing == 0 {
                let legacy = ms_data::paths::cache().join(LEGACY_PLAYLIST_JSON);
                if let Ok(raw) = std::fs::read_to_string(&legacy) {
                    if let Ok(old) = serde_json::from_str::<Vec<StdPlaylistEntry>>(&raw) {
                        if let Ok(tx) = conn.unchecked_transaction() {
                            for e in &old {
                                let _ = upsert_map(&tx, e);
                            }
                            let _ = tx.commit();
                        }
                    }
                }
            }
            Ok(())
        });
        let mut pl = Self {
            tab: StdTab::Pp,
            pp_mod: "NM".to_string(),
            query: String::new(),
            skills: std::collections::BTreeSet::new(),
            min_sr: 0.0,
            max_sr: 12.0,
            sort: StdSort::Recent,
            played_filter: PlayedFilter::All,
            random_mode: false,
            random_seed: 1,
            last_picked: None,
            show_snoozed: false,
            scanning: false,
            syncing_top: false,
            auto_synced_top: false,
            pending_next_key: false,
            pending_skip_key: false,
            scan_status: String::new(),
            scan_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            scan_added: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            db_rev: 1,
            summary_rev: None,
            total_count: 0,
            snoozed_count: 0,
            max_stars: 0.0,
            skill_counts: Vec::new(),
            view_key: None,
            requested_view_key: None,
            query_tx: None,
            query_seq: 0,
            pending_view_seq: 0,
            pending_pick_seq: None,
            querying: false,
            visible: Vec::new(),
            visible_total: 0,
            pick_offset: 0,
            pick_rec_cursor: None,
            pick_rand_cursor: None,
            picked_entry: None,
            picked_cache_key: None,
            recent_cache_key: None,
            recent_labels: std::collections::HashMap::new(),
            hist_bid_cache_key: None,
            hist_path_to_bid: std::collections::HashMap::new(),
        };
        pl.refresh_summary();
        pl
    }

    fn refresh_summary(&mut self) {
        let now_s = ms_data::store::now() as i64;
        let bucket = now_s / 60;
        if self.summary_rev == Some((self.db_rev, bucket)) {
            return;
        }
        with_std_db(|conn| {
            let (total, snoozed, max_sr): (i64, i64, f64) = conn
                .query_row(
                    "SELECT COUNT(*), COALESCE(SUM(CASE WHEN snoozed_until > ?1 THEN 1 ELSE 0 END), 0), COALESCE(MAX(stars), 0.0) FROM std_maps",
                    params![now_s],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap_or((0, 0, 0.0));
            let mut skill_counts = Vec::new();
            if let Ok(mut stmt) = conn.prepare(
                "SELECT primary_skill, COUNT(*) FROM std_maps GROUP BY primary_skill ORDER BY COUNT(*) DESC, primary_skill ASC",
            ) {
                if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize))) {
                    skill_counts = rows.flatten().collect();
                }
            }
            self.total_count = total.max(0) as usize;
            self.snoozed_count = snoozed.max(0) as usize;
            self.max_stars = max_sr;
            self.skill_counts = skill_counts;
            Ok(())
        });
        self.summary_rev = Some((self.db_rev, bucket));
    }

    fn refresh_picked(&mut self) {
        let Some(path) = self.last_picked.clone() else {
            self.picked_entry = None;
            self.picked_cache_key = None;
            return;
        };
        let key = (self.db_rev, path.clone());
        if self.picked_cache_key.as_ref() == Some(&key) {
            return;
        }
        let sql = format!("{SELECT_STD_MAP_COLS} WHERE path = ?1 LIMIT 1");
        self.picked_entry = with_std_db(|conn| {
            conn.query_row(&sql, params![path.to_string_lossy().as_ref()], row_to_entry)
        });
        self.picked_cache_key = Some(key);
    }

    fn refresh_history_caches(&mut self, records: &[StdScoreRecord]) {
        let key = (self.db_rev, records.len());
        if self.hist_bid_cache_key == Some(key) && self.recent_cache_key == Some(key) {
            return;
        }
        let mut path_to_bid = std::collections::HashMap::new();
        let mut recent_labels = std::collections::HashMap::new();
        let unique_paths: std::collections::HashSet<&std::path::Path> =
            records.iter().map(|r| r.path.as_path()).collect();
        let recent_paths: std::collections::HashSet<&std::path::Path> =
            records.iter().rev().take(12).map(|r| r.path.as_path()).collect();
        with_std_db(|conn| {
            if let Ok(mut stmt) = conn.prepare("SELECT bid, title, version FROM std_maps WHERE path = ?1 LIMIT 1") {
                for p in unique_paths {
                    let ps = p.to_string_lossy();
                    if let Ok((bid, title, version)) = stmt.query_row(params![ps.as_ref()], |r| {
                        Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
                    }) {
                        if let Some(b) = bid.filter(|&b| b > 0) {
                            path_to_bid.insert(p.to_path_buf(), b);
                        }
                        if recent_paths.contains(p) {
                            recent_labels.insert(p.to_path_buf(), format!("{title} [{version}]"));
                        }
                    }
                }
            }
            Ok(())
        });
        self.hist_path_to_bid = path_to_bid;
        self.recent_labels = recent_labels;
        self.hist_bid_cache_key = Some(key);
        self.recent_cache_key = Some(key);
    }

    fn build_where(&self, now_s: i64) -> (String, Vec<rusqlite::types::Value>) {
        let mut clauses = Vec::new();
        let mut args: Vec<rusqlite::types::Value> = Vec::new();
        clauses.push("stars >= ? AND stars <= ?".to_string());
        args.push(rusqlite::types::Value::Real(self.min_sr));
        args.push(rusqlite::types::Value::Real(self.max_sr));
        if !self.show_snoozed {
            clauses.push("snoozed_until <= ?".to_string());
            args.push(rusqlite::types::Value::Integer(now_s));
        }
        for sk in &self.skills {
            clauses.push("EXISTS (SELECT 1 FROM std_map_skills s WHERE s.path = std_maps.path AND s.skill = ?)".to_string());
            args.push(rusqlite::types::Value::Text(sk.clone()));
        }
        let q = self.query.trim();
        if !q.is_empty() {
            if let Some(fts) = fts5_query(q) {
                clauses.push("std_maps.path IN (SELECT path FROM std_maps_fts WHERE std_maps_fts MATCH ?)".to_string());
                args.push(rusqlite::types::Value::Text(fts));
            } else {
                let pat = format!("%{}%", q.to_ascii_lowercase());
                clauses.push("(LOWER(title) LIKE ? OR LOWER(artist) LIKE ? OR LOWER(version) LIKE ? OR LOWER(creator) LIKE ? OR LOWER(primary_skill) LIKE ?)".to_string());
                for _ in 0..5 {
                    args.push(rusqlite::types::Value::Text(pat.clone()));
                }
            }
        }
        (format!("WHERE {}", clauses.join(" AND ")), args)
    }

    fn order_sql(&self) -> &'static str {
        match self.sort {
            StdSort::Recommended | StdSort::Recent => "ORDER BY added_at DESC, path ASC",
            StdSort::Stars => "ORDER BY stars DESC, path ASC",
            StdSort::Bpm => "ORDER BY bpm_main DESC, path ASC",
            StdSort::Pp => "ORDER BY ss_pp DESC, path ASC",
            StdSort::Title => "ORDER BY LOWER(title) ASC, path ASC",
        }
    }

    fn ensure_worker(&mut self, mail: &crate::app::Mail) -> Option<&std::sync::mpsc::Sender<StdQueryReq>> {
        if self.query_tx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel::<StdQueryReq>();
            let mail = mail.clone();
            if std::thread::Builder::new()
                .name("std-query".into())
                .spawn(move || {
                    let conn = open_std_db().ok();
                    let mut pending: Option<StdQueryReq> = None;
                    loop {
                        let mut req = match pending.take() {
                            Some(r) => r,
                            None => match rx.recv() {
                                Ok(r) => r,
                                Err(_) => break,
                            },
                        };
                        // Coalesce consecutive RefreshView requests so rapid typing / slider drags skip stale work.
                        if matches!(req, StdQueryReq::RefreshView { .. }) {
                            while let Ok(newer) = rx.try_recv() {
                                match newer {
                                    StdQueryReq::RefreshView { .. } => req = newer,
                                    other => {
                                        pending = Some(other);
                                        break;
                                    }
                                }
                            }
                        }
                        match req {
                            StdQueryReq::RefreshView { seq, key, filter } => {
                                let (visible, visible_total) = run_view_query(conn.as_ref(), &filter);
                                mail.send(crate::app::Msg::StdView(Box::new(StdViewResult {
                                    seq,
                                    key,
                                    visible,
                                    visible_total,
                                })));
                            }
                            StdQueryReq::PickNext {
                                seq,
                                view_key,
                                target_offset,
                                rec_cursor,
                                rand_cursor,
                                visible_paths,
                                filter,
                            } => {
                                let (entry, rec_cursor, rand_cursor) = run_pick_query(
                                    conn.as_ref(),
                                    &filter,
                                    target_offset,
                                    rec_cursor,
                                    rand_cursor,
                                    &visible_paths,
                                );
                                mail.send(crate::app::Msg::StdPicked(Box::new(StdPickResult {
                                    seq,
                                    view_key,
                                    entry,
                                    rec_cursor,
                                    rand_cursor,
                                })));
                            }
                        }
                    }
                })
                .is_ok()
            {
                self.query_tx = Some(tx);
            }
        }
        self.query_tx.as_ref()
    }

    #[allow(clippy::too_many_arguments)]
    fn build_filter(
        &self,
        now_s: i64,
        top_stats: Option<(f64, f64, f64, f64)>,
        top_by_bid: &std::collections::HashMap<i64, f64>,
        pb_map: &std::collections::HashMap<&std::path::Path, &StdScoreRecord>,
        pb_by_bid: &std::collections::HashMap<i64, &StdScoreRecord>,
        ref_pp: Option<f64>,
        floor_pp: Option<f64>,
        ref_sr: Option<f64>,
        active_mod: &str,
    ) -> StdQueryFilter {
        let (where_sql, args) = self.build_where(now_s);
        StdQueryFilter {
            where_sql,
            args,
            order_sql: self.order_sql(),
            tab: self.tab,
            sort: self.sort,
            played_filter: self.played_filter,
            random_mode: self.random_mode,
            random_seed: self.random_seed,
            active_mod: active_mod.to_string(),
            top_stats,
            top_by_bid: top_by_bid.clone(),
            pb_by_path: pb_map.iter().map(|(p, r)| (p.to_path_buf(), r.pp)).collect(),
            pb_by_bid: pb_by_bid.iter().map(|(&b, r)| (b, r.pp)).collect(),
            ref_pp,
            floor_pp,
            ref_sr,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn refresh_view(
        &mut self,
        mail: &crate::app::Mail,
        history: &StdHistory,
        top_stats: Option<(f64, f64, f64, f64)>,
        top_by_bid: &std::collections::HashMap<i64, f64>,
        pb_map: &std::collections::HashMap<&std::path::Path, &StdScoreRecord>,
        pb_by_bid: &std::collections::HashMap<i64, &StdScoreRecord>,
        ref_pp: Option<f64>,
        floor_pp: Option<f64>,
        ref_sr: Option<f64>,
        active_mod: &str,
    ) {
        let now_s = ms_data::store::now() as i64;
        let key = StdViewKey {
            db_rev: self.db_rev,
            history_len: history.records.len(),
            top_len: history.top_plays.len(),
            tab: self.tab,
            pp_mod: self.pp_mod.clone(),
            query: self.query.trim().to_string(),
            skills: self.skills.iter().cloned().collect(),
            min_sr_bp: (self.min_sr * 100.0).round() as i64,
            max_sr_bp: (self.max_sr * 100.0).round() as i64,
            sort: self.sort,
            played_filter: self.played_filter,
            random_mode: self.random_mode,
            random_seed: self.random_seed,
            show_snoozed: self.show_snoozed,
            snooze_bucket: now_s / 60,
        };
        if self.view_key.as_ref() == Some(&key) || self.requested_view_key.as_ref() == Some(&key) {
            return;
        }
        let filter = self.build_filter(now_s, top_stats, top_by_bid, pb_map, pb_by_bid, ref_pp, floor_pp, ref_sr, active_mod);
        self.query_seq = self.query_seq.wrapping_add(1);
        let seq = self.query_seq;
        self.pending_view_seq = seq;
        self.requested_view_key = Some(key.clone());
        self.pending_pick_seq = None;
        self.querying = true;
        if let Some(tx) = self.ensure_worker(mail) {
            let _ = tx.send(StdQueryReq::RefreshView { seq, key, filter });
        }
    }

    pub fn apply_view_result(&mut self, res: StdViewResult) {
        if res.seq != self.pending_view_seq || self.requested_view_key.as_ref() != Some(&res.key) {
            return;
        }
        self.visible = res.visible;
        self.visible_total = res.visible_total;
        self.pick_offset = 0;
        self.pick_rec_cursor = None;
        self.pick_rand_cursor = None;
        self.view_key = Some(res.key);
        self.requested_view_key = None;
        self.querying = false;
    }

    pub fn apply_prefs(&mut self, p: &crate::settings::StdDisplay) {
        self.tab = if p.pl_tab == "library" { StdTab::Library } else { StdTab::Pp };
        self.pp_mod = p.pl_pp_mod.clone();
        self.sort = match p.pl_sort.as_str() {
            "recent" => StdSort::Recent,
            "stars" => StdSort::Stars,
            "bpm" => StdSort::Bpm,
            "pp" => StdSort::Pp,
            "title" => StdSort::Title,
            _ => StdSort::Recommended,
        };
        self.skills = if p.pl_skill.is_empty() || p.pl_skill == "All" {
            std::collections::BTreeSet::new()
        } else {
            p.pl_skill
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "All")
                .map(str::to_string)
                .collect()
        };
        self.min_sr = p.pl_min_sr;
        self.max_sr = p.pl_max_sr;
        self.played_filter = match p.pl_played.as_str() {
            "played" => PlayedFilter::Played,
            "unplayed" => PlayedFilter::Unplayed,
            _ => PlayedFilter::All,
        };
        self.random_mode = p.pl_random;
        if self.random_mode {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |d| d.as_nanos() as u64);
            self.random_seed = nanos.wrapping_add(1);
        }
    }

    pub fn write_prefs(&self, p: &mut crate::settings::StdDisplay) -> bool {
        let tab = if self.tab == StdTab::Library { "library" } else { "pp" }.to_string();
        let sort = match self.sort {
            StdSort::Recommended => "recommended",
            StdSort::Recent => "recent",
            StdSort::Stars => "stars",
            StdSort::Bpm => "bpm",
            StdSort::Pp => "pp",
            StdSort::Title => "title",
        }
        .to_string();
        let played = match self.played_filter {
            PlayedFilter::All => "all",
            PlayedFilter::Played => "played",
            PlayedFilter::Unplayed => "unplayed",
        }
        .to_string();
        let skill_str = if self.skills.is_empty() {
            "All".to_string()
        } else {
            self.skills.iter().cloned().collect::<Vec<_>>().join(",")
        };
        let changed = p.pl_tab != tab
            || p.pl_pp_mod != self.pp_mod
            || p.pl_sort != sort
            || p.pl_skill != skill_str
            || (p.pl_min_sr - self.min_sr).abs() > 1e-3
            || (p.pl_max_sr - self.max_sr).abs() > 1e-3
            || p.pl_played != played
            || p.pl_random != self.random_mode;
        if changed {
            p.pl_tab = tab;
            p.pl_pp_mod = self.pp_mod.clone();
            p.pl_sort = sort;
            p.pl_skill = skill_str;
            p.pl_min_sr = self.min_sr;
            p.pl_max_sr = self.max_sr;
            p.pl_played = played;
            p.pl_random = self.random_mode;
        }
        changed
    }

    pub fn save_if_dirty(&mut self) {
        self.refresh_summary();
    }

    /// Insert or update an entry for `(path, mods, rate)`, deduplicating across stable/lazer by `bid` when present.
    pub fn record(&mut self, path: PathBuf, rep: &StdReport) -> bool {
        let mut next = StdPlaylistEntry::from_report(path.clone(), rep);
        let path_s = path.to_string_lossy().into_owned();
        let bid_pos = next.bid.filter(|&b| b > 0);
        let existing: Option<(String, f64, String, f64, i64)> = with_std_db(|conn| {
            let mut stmt = conn.prepare(
                "SELECT path, rate, mods, stars, snoozed_until FROM std_maps
                 WHERE path = ?1 OR (?2 IS NOT NULL AND bid = ?2)
                 ORDER BY CASE WHEN path = ?1 THEN 0 ELSE 1 END
                 LIMIT 1",
            )?;
            let mut rows = stmt.query(params![&path_s, bid_pos])?;
            if let Some(r) = rows.next()? {
                Ok(Some((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            } else {
                Ok(None)
            }
        })
        .flatten();

        if let Some((keep_path, old_rate, old_mods, old_stars, keep_snooze)) = existing {
            if keep_path == path_s
                && (old_rate - next.rate).abs() < 1e-3
                && old_mods == next.mods
                && (old_stars - next.stars).abs() < 1e-3
            {
                with_std_db(|conn| {
                    conn.execute(
                        "UPDATE std_maps SET added_at=?1 WHERE path=?2",
                        params![next.added_at, &keep_path],
                    )
                });
                self.db_rev = self.db_rev.wrapping_add(1);
                return false;
            }
            next.path = PathBuf::from(keep_path);
            next.snoozed_until = keep_snooze;
        }
        with_std_db(|conn| upsert_map(conn, &next));
        self.db_rev = self.db_rev.wrapping_add(1);
        true
    }

    pub fn remove(&mut self, path: &PathBuf) {
        let ps = path.to_string_lossy();
        let removed = with_std_db(|conn| {
            let n = conn.execute("DELETE FROM std_maps WHERE path=?1", params![ps.as_ref()])?;
            let _ = conn.execute("DELETE FROM std_map_skills WHERE path=?1", params![ps.as_ref()]);
            if FTS5_AVAILABLE.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = conn.execute("DELETE FROM std_maps_fts WHERE path=?1", params![ps.as_ref()]);
            }
            Ok(n)
        })
        .unwrap_or(0);
        if removed > 0 {
            if self.last_picked.as_ref() == Some(path) {
                self.last_picked = None;
                self.picked_entry = None;
                self.picked_cache_key = None;
            }
            self.db_rev = self.db_rev.wrapping_add(1);
        }
    }

    fn set_picked(&mut self, picked: StdPlaylistEntry, next_offset: usize, active_mod: &str, ref_pp: Option<f64>, top_stats: Option<(f64, f64, f64, f64)>, ref_sr: Option<f64>) {
        self.pick_offset = next_offset;
        if self.sort == StdSort::Recommended && !self.random_mode {
            let s = recommended_score(&picked, active_mod, ref_pp, top_stats, ref_sr);
            self.pick_rec_cursor = Some((s, picked.path.to_string_lossy().into_owned()));
        }
        self.last_picked = Some(picked.path.clone());
        self.picked_cache_key = Some((self.db_rev, picked.path.clone()));
        self.picked_entry = Some(picked);
    }

    /// Cycle through ALL matching maps (even past `MAX_SHOWN`) without blocking the UI thread:
    /// serves the first `MAX_SHOWN` immediately from `self.visible`, and dispatches offset/cursor
    /// lookups beyond #25 to the background `"std-query"` thread.
    #[allow(clippy::too_many_arguments)]
    fn pick_next(
        &mut self,
        mail: &crate::app::Mail,
        top_stats: Option<(f64, f64, f64, f64)>,
        top_by_bid: &std::collections::HashMap<i64, f64>,
        pb_map: &std::collections::HashMap<&std::path::Path, &StdScoreRecord>,
        pb_by_bid: &std::collections::HashMap<i64, &StdScoreRecord>,
        ref_pp: Option<f64>,
        floor_pp: Option<f64>,
        ref_sr: Option<f64>,
        active_mod: &str,
    ) -> Option<StdPlaylistEntry> {
        if self.visible.is_empty() {
            return None;
        }
        if self.pick_offset >= self.visible_total.max(self.visible.len()) {
            self.pick_offset = 0;
            self.pick_rec_cursor = None;
            self.pick_rand_cursor = None;
        }
        if self.pick_offset < self.visible.len() {
            let picked = self.visible[self.pick_offset].clone();
            let next_offset = self.pick_offset + 1;
            self.set_picked(picked.clone(), next_offset, active_mod, ref_pp, top_stats, ref_sr);
            return Some(picked);
        }

        // Beyond the cached top-25 page: dispatch to the background worker thread so the UI never hitches.
        if self.pending_pick_seq.is_some() {
            return None;
        }
        let Some(view_key) = self.view_key.clone() else { return None };
        let now_s = ms_data::store::now() as i64;
        let filter = self.build_filter(now_s, top_stats, top_by_bid, pb_map, pb_by_bid, ref_pp, floor_pp, ref_sr, active_mod);
        let rec_cursor = if !self.random_mode && self.sort == StdSort::Recommended {
            self.pick_rec_cursor.clone().or_else(|| {
                self.visible.last().map(|e| {
                    (
                        recommended_score(e, active_mod, ref_pp, top_stats, ref_sr),
                        e.path.to_string_lossy().into_owned(),
                    )
                })
            })
        } else {
            None
        };
        let rand_cursor = self.pick_rand_cursor.clone();
        let visible_paths: Vec<PathBuf> = self.visible.iter().map(|e| e.path.clone()).collect();
        let target_offset = self.pick_offset;
        self.query_seq = self.query_seq.wrapping_add(1);
        let seq = self.query_seq;
        self.pending_pick_seq = Some(seq);
        if let Some(tx) = self.ensure_worker(mail) {
            let _ = tx.send(StdQueryReq::PickNext {
                seq,
                view_key,
                target_offset,
                rec_cursor,
                rand_cursor,
                visible_paths,
                filter,
            });
        }
        None
    }

    pub fn apply_pick_result(&mut self, res: StdPickResult) -> Option<String> {
        if self.pending_pick_seq != Some(res.seq) {
            return None;
        }
        self.pending_pick_seq = None;
        if self.view_key.as_ref() != Some(&res.view_key) {
            return None;
        }
        if let Some(picked) = res.entry {
            self.pick_offset += 1;
            if let Some(c) = res.rec_cursor {
                self.pick_rec_cursor = Some(c);
            }
            if let Some(c) = res.rand_cursor {
                self.pick_rand_cursor = Some(c);
            }
            let txt = picked.search_text();
            self.last_picked = Some(picked.path.clone());
            self.picked_cache_key = Some((self.db_rev, picked.path.clone()));
            self.picked_entry = Some(picked);
            self.scan_status = format!("Copied: {txt}");
            return Some(txt);
        }
        // Wrapped past the end of all matches: restart at the top of `self.visible`.
        self.pick_rec_cursor = None;
        self.pick_rand_cursor = None;
        let picked = self.visible.first()?.clone();
        let txt = picked.search_text();
        self.pick_offset = 1;
        self.last_picked = Some(picked.path.clone());
        self.picked_cache_key = Some((self.db_rev, picked.path.clone()));
        self.picked_entry = Some(picked);
        self.scan_status = format!("Copied: {txt}");
        Some(txt)
    }

    /// Hide a map from picks for 12 hours.
    pub fn snooze_12h(&mut self, path: &PathBuf) {
        let until = ms_data::store::now() as i64 + 12 * 3600;
        let updated = with_std_db(|conn| {
            conn.execute(
                "UPDATE std_maps SET snoozed_until=?1 WHERE path=?2",
                params![until, path.to_string_lossy().as_ref()],
            )
        })
        .unwrap_or(0);
        if updated > 0 {
            self.db_rev = self.db_rev.wrapping_add(1);
        }
    }

    /// Insert an entry from a background library scan without overwriting an existing entry (deduping by path or `bid`).
    pub fn insert_scanned(&mut self, entry: StdPlaylistEntry) {
        let ps = entry.path.to_string_lossy();
        let bid_pos = entry.bid.filter(|&b| b > 0);
        let exists = with_std_db(|conn| {
            let n: i64 = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM std_maps WHERE path = ?1 OR (?2 IS NOT NULL AND bid = ?2))",
                params![ps.as_ref(), bid_pos],
                |r| r.get(0),
            )?;
            Ok(n != 0)
        })
        .unwrap_or(false);
        if !exists {
            with_std_db(|conn| upsert_map(conn, &entry));
            self.db_rev = self.db_rev.wrapping_add(1);
        }
    }
}

fn std_star_color(stars: f64) -> Color32 {
    if stars < 2.5 {
        Color32::from_rgb(0x4f, 0xc3, 0xf7)
    } else if stars < 4.0 {
        Color32::from_rgb(0x66, 0xbb, 0x6a)
    } else if stars < 5.3 {
        Color32::from_rgb(0xf6, 0xc4, 0x53)
    } else if stars < 6.5 {
        Color32::from_rgb(0xf4, 0x72, 0xb6)
    } else if stars < 8.0 {
        Color32::from_rgb(0xc0, 0x84, 0xfc)
    } else {
        Color32::from_rgb(0x93, 0xc5, 0xfd)
    }
}

impl App {
    /// Render the isolated osu!standard playlist view inside the Playlist window.
    pub fn std_playlist_ui(&mut self, ui: &mut egui::Ui) {
        let mut to_copy: Option<String> = None;
        let mut to_remove: Option<PathBuf> = None;
        let mut to_snooze: Option<PathBuf> = None;
        let mut start_scan = false;
        let mut sync_top = false;
        let current_std = self
            .analysis()
            .and_then(|a| a.std_report.as_ref().map(|r| (a.path.clone(), r.clone())));

        // Mode-appropriate tab strip mirroring mania's PP / Skills / Dan Filter / Dan Skillsets strip.
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = px(4.);
            if ui
                .add(theme::Btn::new("PP").selected(self.std_playlist.tab == StdTab::Pp))
                .on_hover_text("Suggest osu!standard maps you can gain PP from (ranked by achievable PP relative to your best / current map)")
                .clicked()
            {
                self.std_playlist.tab = StdTab::Pp;
            }
            if ui
                .add(theme::Btn::new("Library").selected(self.std_playlist.tab == StdTab::Library))
                .on_hover_text("Browse and filter your indexed osu!standard maps")
                .clicked()
            {
                self.std_playlist.tab = StdTab::Library;
            }
            if self.std_playlist.tab == StdTab::Pp {
                ui.separator();
                for &m in &["NM", "HD", "HR", "DT"] {
                    let active = self.std_playlist.pp_mod == m;
                    if ui
                        .add(theme::Btn::new(m).selected(active))
                        .on_hover_text(format!("Scout PP tab recommendations using {m} SS PP"))
                        .clicked()
                    {
                        self.std_playlist.pp_mod = m.to_string();
                    }
                }
            }
        });
        ui.add_space(px(4.));

        self.std_playlist.refresh_summary();
        self.std_playlist.refresh_history_caches(&self.std_history.records);
        let (_, hist_best_pp, _, _) = self.std_history.summary();
        let top_stats = self.std_history.top_stats();
        let top_by_bid: std::collections::HashMap<i64, f64> = self
            .std_history
            .top_plays
            .iter()
            .map(|p| (p.bid, p.pp))
            .collect();
        // Build O(1) PB lookup maps keyed by path AND by bid (so stable/lazer PBs match across different paths).
        let better_pb = |r: &StdScoreRecord, cur: &StdScoreRecord| {
            r.pp.unwrap_or(-1.0)
                .total_cmp(&cur.pp.unwrap_or(-1.0))
                .then_with(|| r.accuracy.total_cmp(&cur.accuracy))
                .is_gt()
        };
        let mut pb_map: std::collections::HashMap<&std::path::Path, &StdScoreRecord> =
            std::collections::HashMap::with_capacity(self.std_history.records.len().min(512));
        let mut pb_by_bid: std::collections::HashMap<i64, &StdScoreRecord> =
            std::collections::HashMap::with_capacity(self.std_history.records.len().min(512));
        for r in &self.std_history.records {
            pb_map
                .entry(r.path.as_path())
                .and_modify(|cur| {
                    if better_pb(r, cur) {
                        *cur = r;
                    }
                })
                .or_insert(r);
            if let Some(&bid) = self.std_playlist.hist_path_to_bid.get(r.path.as_path()) {
                pb_by_bid
                    .entry(bid)
                    .and_modify(|cur| {
                        if better_pb(r, cur) {
                            *cur = r;
                        }
                    })
                    .or_insert(r);
            }
        }
        let lookup_pb = |e: &StdPlaylistEntry| -> Option<&StdScoreRecord> {
            pb_map
                .get(e.path.as_path())
                .copied()
                .or_else(|| e.bid.filter(|&b| b > 0).and_then(|b| pb_by_bid.get(&b).copied()))
        };
        // Auto-sync online osu!standard top 100 plays once when opening the playlist if none are cached yet.
        if self.std_history.top_plays.is_empty()
            && !self.std_playlist.syncing_top
            && !self.std_playlist.auto_synced_top
        {
            self.std_playlist.auto_synced_top = true;
            sync_top = true;
        }
        // Prefer real online osu!standard top plays (#20 sweet spot & #100 floor) when synced;
        // never anchor recommendations to the currently selected map's difficulty.
        let ref_pp = top_stats
            .map(|(_, sweet, _, _)| sweet)
            .or(hist_best_pp);
        let floor_pp = top_stats.map(|(_, _, floor, _)| floor);
        let ref_sr = top_stats.map(|(_, _, _, avg_sr)| avg_sr);
        let active_mod = if self.std_playlist.tab == StdTab::Pp {
            self.std_playlist.pp_mod.clone()
        } else {
            "NM".to_string()
        };
        self.std_playlist.refresh_view(
            &self.mail,
            &self.std_history,
            top_stats,
            &top_by_bid,
            &pb_map,
            &pb_by_bid,
            ref_pp,
            floor_pp,
            ref_sr,
            &active_mod,
        );
        self.std_playlist.refresh_picked();

        if std::mem::take(&mut self.std_playlist.pending_next_key) {
            if let Some(entry) = self.std_playlist.pick_next(
                &self.mail,
                top_stats,
                &top_by_bid,
                &pb_map,
                &pb_by_bid,
                ref_pp,
                floor_pp,
                ref_sr,
                &active_mod,
            ) {
                let txt = entry.search_text();
                self.std_playlist.scan_status = format!("Copied: {txt}");
                to_copy = Some(txt);
            }
        }
        if std::mem::take(&mut self.std_playlist.pending_skip_key) {
            if let Some(p) = self.std_playlist.last_picked.clone() {
                to_snooze = Some(p);
            }
        }

        ui.horizontal_wrapped(|ui| {
            let can_next = !self.std_playlist.visible.is_empty();
            let next_resp = ui
                .add_enabled(can_next, theme::Btn::new("Next").primary())
                .on_hover_text("Copy the next matching standard map to clipboard.\nRight-click: snooze current pick for 12 h.");
            if next_resp.clicked() {
                if let Some(entry) = self.std_playlist.pick_next(
                    &self.mail,
                    top_stats,
                    &top_by_bid,
                    &pb_map,
                    &pb_by_bid,
                    ref_pp,
                    floor_pp,
                    ref_sr,
                    &active_mod,
                ) {
                    let txt = entry.search_text();
                    self.std_playlist.scan_status = format!("Copied: {txt}");
                    to_copy = Some(txt);
                }
            }
            next_resp.context_menu(|ui| {
                let last = self.std_playlist.last_picked.clone();
                if ui.add_enabled(last.is_some(), egui::Button::new("Skip for 12 h")).clicked() {
                    if let Some(p) = last {
                        to_snooze = Some(p);
                    }
                    ui.close();
                }
            });
            let rand_btn = ui
                .add(theme::Btn::new("Random").selected(self.std_playlist.random_mode))
                .on_hover_text("Toggle Random mode: shuffles the entire filtered playlist across different skills.\nRight-click: reshuffle with a new seed.");
            if rand_btn.clicked() {
                self.std_playlist.random_mode = !self.std_playlist.random_mode;
                if self.std_playlist.random_mode {
                    let nanos = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(1, |d| d.as_nanos() as u64);
                    self.std_playlist.random_seed = nanos.wrapping_add(1);
                    self.std_playlist.scan_status = "Random mode ON: shuffled across skills (right-click Random to reshuffle).".to_string();
                } else {
                    self.std_playlist.scan_status = "Random mode OFF.".to_string();
                }
            }
            rand_btn.context_menu(|ui| {
                if ui.button("Reshuffle").clicked() {
                    let nanos = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(1, |d| d.as_nanos() as u64);
                    self.std_playlist.random_mode = true;
                    self.std_playlist.random_seed = nanos.wrapping_add(1);
                    self.std_playlist.scan_status = "Playlist reshuffled.".to_string();
                    ui.close();
                }
            });
            if let Some((ref path, ref rep)) = current_std {
                if theme::button(ui, "+ Add current")
                    .on_hover_text("Save the currently selected osu!standard map to your standard playlist")
                    .clicked()
                {
                    self.std_playlist.record(path.clone(), rep);
                }
            }
            if self.std_playlist.scanning {
                let added = self.std_playlist.scan_added.load(std::sync::atomic::Ordering::Relaxed);
                if ui
                    .add(theme::Btn::new(format!("Cancel ({added})")))
                    .on_hover_text("Stop scanning the osu! library")
                    .clicked()
                {
                    self.std_playlist.scan_cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            } else if ui
                .add(theme::Btn::new("Scan Library"))
                .on_hover_text("Scan osu!lazer (client.realm) and osu!stable (Songs) for osu!standard maps (stored separately)")
                .clicked()
            {
                start_scan = true;
            }
            let sync_lbl = if self.std_playlist.syncing_top { "Syncing…" } else { "Sync Top" };
            if ui
                .add_enabled(!self.std_playlist.syncing_top, theme::Btn::new(sync_lbl))
                .on_hover_text("Fetch your online osu!standard top 100 plays from osu.ppy.sh to tailor PP recommendations")
                .clicked()
            {
                sync_top = true;
            }
            let sort_lbl = format!("Sort: {}", self.std_playlist.sort.label());
            if theme::button(ui, &sort_lbl)
                .on_hover_text("Cycle sort order")
                .clicked()
            {
                self.std_playlist.sort = self.std_playlist.sort.next();
            }
            let pf = self.std_playlist.played_filter;
            if ui
                .add(theme::Btn::new(pf.label()).selected(pf != PlayedFilter::All))
                .on_hover_text("Filter by played status (All / Unplayed / Played)")
                .clicked()
            {
                self.std_playlist.played_filter = pf.next();
            }
            ui.checkbox(&mut self.std_playlist.show_snoozed, "Snoozed");
        });
        {
            let count = self.std_playlist.visible_total;
            let total = self.std_playlist.total_count;
            let snoozed = self.std_playlist.snoozed_count;
            let label = if count > MAX_SHOWN {
                format!("{count} matching · showing top {MAX_SHOWN}")
            } else {
                format!("{count} / {total} maps")
            };
            let tip = if snoozed > 0 {
                format!("{count} matching of {total} indexed · {snoozed} snoozed")
            } else {
                format!("{count} matching of {total} indexed")
            };
            theme::dim_small(ui, label).on_hover_text(tip);
        }
        if self.std_playlist.scanning {
            let added = self.std_playlist.scan_added.load(std::sync::atomic::Ordering::Relaxed);
            theme::bar(ui, ((added % 500) as f32) / 500.0);
        }
        if !self.std_playlist.scan_status.is_empty() {
            theme::dim_small(ui, &self.std_playlist.scan_status);
        }

        ui.add_space(px(4.));
        let max_recorded_sr = (self.std_playlist.max_stars * 10.0).ceil() / 10.0;
        let sr_ceil = if self.std_playlist.total_count == 0 {
            12.0
        } else {
            max_recorded_sr.max(1.0)
        };
        if self.std_playlist.total_count > 0 && self.std_playlist.max_sr > sr_ceil {
            self.std_playlist.max_sr = sr_ceil;
        }
        ui.horizontal(|ui| {
            let sr_w = px(138.);
            ui.add(
                egui::TextEdit::singleline(&mut self.std_playlist.query)
                    .hint_text("Filter title, artist, mapper, skill…")
                    .desired_width((ui.available_width() - sr_w).max(px(100.))),
            );
            ui.label(RichText::new("★").color(DIM).size(theme::small()));
            ui.add(egui::DragValue::new(&mut self.std_playlist.min_sr).range(0.0..=sr_ceil).speed(0.1).max_decimals(1));
            ui.label(RichText::new("–").color(DIM).size(theme::small()));
            ui.add(egui::DragValue::new(&mut self.std_playlist.max_sr).range(0.0..=sr_ceil).speed(0.1).max_decimals(1))
                .on_hover_text(format!("Highest recorded star rating: {sr_ceil:.1}★"));
        });

        ui.add_space(px(3.));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = px(4.);
            ui.spacing_mut().item_spacing.y = px(3.);
            for &sk in SKILL_FILTERS {
                let active = if sk == "All" {
                    self.std_playlist.skills.is_empty()
                } else {
                    self.std_playlist.skills.contains(sk)
                };
                let tip = if sk == "All" {
                    "Clear all selected skillset filters"
                } else {
                    "Toggle skillset filter (select multiple to match maps containing all selected skills)"
                };
                if ui.add(theme::Btn::new(sk).selected(active)).on_hover_text(tip).clicked() {
                    if sk == "All" {
                        self.std_playlist.skills.clear();
                    } else if !self.std_playlist.skills.remove(sk) {
                        self.std_playlist.skills.insert(sk.to_string());
                    }
                }
            }
        });

        ui.add_space(px(5.));
        let (total_plays, best_pp, avg_acc, avg_ur) = self.std_history.summary();
        if total_plays > 0 {
            let mins = self.session_started.elapsed().as_secs() / 60;
            let mut parts = vec![format!("Plays: {total_plays}")];
            if mins > 0 {
                parts.push(format!("{mins}m"));
            }
            if let Some(bp) = self.std_history.session_best_pp {
                parts.push(format!("Session best: {bp:.0}pp"));
            }
            if let Some(p) = best_pp {
                parts.push(format!("All-time best: {p:.0}pp"));
            }
            if let Some(a) = avg_acc {
                parts.push(format!("Avg {a:.2}%"));
            }
            if let Some(u) = avg_ur {
                parts.push(format!("UR {u:.1}"));
            }
            theme::dim_small(ui, parts.join(" · "));
            egui::CollapsingHeader::new(RichText::new("Recent plays").color(DIM).size(theme::small()))
                .id_salt("std-recent-plays")
                .default_open(false)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = px(2.);
                    for r in self.std_history.records.iter().rev().take(12) {
                        let label = self
                            .std_playlist
                            .recent_labels
                            .get(&r.path)
                            .cloned()
                            .unwrap_or_else(|| {
                                r.path
                                    .file_stem()
                                    .map(|s| s.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| "?".to_string())
                            });
                        let rc = match r.rank.as_str() {
                            "SS" | "X" | "SSH" | "XH" => Color32::from_rgb(0xfb, 0xbf, 0x24),
                            "S" | "SH" => Color32::from_rgb(0x60, 0xa5, 0xfa),
                            "A" => Color32::from_rgb(0x4a, 0xde, 0x80),
                            "B" => Color32::from_rgb(0x38, 0xbd, 0xf8),
                            _ => TEXT,
                        };
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = px(6.);
                            ui.label(RichText::new(&r.rank).strong().color(rc).size(theme::small()));
                            ui.add(egui::Label::new(RichText::new(&label).color(TEXT).size(theme::small())).truncate());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if let Some(pp) = r.pp {
                                    ui.label(RichText::new(format!("{pp:.0}pp")).strong().color(ACCENT).size(theme::small()));
                                }
                                let mut meta = format!("{:.2}% · {}x/{}x", r.accuracy, r.combo, r.max_combo);
                                if !r.mods.is_empty() {
                                    meta = format!("{} · {meta}", r.mods);
                                }
                                if let Some(ur) = r.ur {
                                    meta.push_str(&format!(" · UR {ur:.0}"));
                                }
                                theme::dim_small(ui, meta);
                            });
                        });
                    }
                });
            ui.add_space(px(3.));
        }
        // Pin Top Plays summary card at the bottom (matching mania's rec-status card).
        if let Some((top1, sweet, floor, avg_sr)) = top_stats {
            egui::Panel::bottom("std-rec-status")
                .frame(egui::Frame::new().inner_margin(egui::Margin { top: 4, ..Default::default() }))
                .show_separator_line(false)
                .show(ui, |ui| {
                    theme::card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::dim_small(
                            ui,
                            format!("Top 1: {top1:.0}pp · #20: {sweet:.0}pp · #100: {floor:.0}pp · Avg {avg_sr:.2}★"),
                        );
                    });
                });
        }
        // Pin the currently picked map at the top using the same two-row card layout as the list.
        if let Some(e) = self.std_playlist.picked_entry.clone() {
            let (eff_sr, eff_ss) = e.for_mod(&active_mod);
            let pick_bg = self.card_bgs.get_by_path(&e.path).cloned();
            let frame = theme::card_frame(theme::ROW_CURRENT)
                .stroke(Stroke::new(1.0, theme::CHIP_ON.gamma_multiply(0.7)));
            theme::card_with_bg(ui, frame, pick_bg.as_ref(), |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = px(2.);
                ui.horizontal(|ui| {
                    let right_w = px(82.);
                    let left_w = (ui.available_width() - right_w).max(px(60.));
                    ui.scope(|ui| {
                        ui.set_max_width(left_w);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = px(5.);
                            ui.label(
                                RichText::new(format!("→ {eff_sr:.2}★"))
                                    .strong()
                                    .color(std_star_color(eff_sr))
                                    .size(theme::body()),
                            );
                            let title = format!("{} - {} [{}]", e.artist, e.title, e.version);
                            if ui
                                .add(egui::Label::new(RichText::new(&title).strong().color(TEXT)).truncate().sense(Sense::click()))
                                .on_hover_text("Click to copy current pick to clipboard")
                                .clicked()
                            {
                                to_copy = Some(e.search_text());
                            }
                        });
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let pp_txt = if self.std_playlist.tab == StdTab::Pp {
                            format!("~{:.0}pp", eff_ss * 0.85)
                        } else {
                            format!("{eff_ss:.0}pp SS")
                        };
                        ui.label(RichText::new(pp_txt).strong().color(theme::CHIP_ON));
                    });
                });
                ui.horizontal(|ui| {
                    let base_rate = if e.rate > 0.05 { e.rate } else { 1.0 };
                    let target_rate = if active_mod == "DT" { 1.5 } else { 1.0 };
                    let eff_bpm = (e.bpm_main / base_rate) * target_rate;
                    let eff_len = (e.drain_secs * base_rate) / target_rate;
                    let mod_prefix = if active_mod != "NM" { format!("{active_mod} · ") } else { String::new() };
                    let meta = if self.std_playlist.tab == StdTab::Pp {
                        format!("{mod_prefix}{} · AR {:.1} · {:.0} BPM", e.primary_skill, e.ar, eff_bpm)
                    } else {
                        format!("{mod_prefix}{} · AR {:.1} · CS {:.1} · {:.0} BPM · {}", e.primary_skill, e.ar, e.cs, eff_bpm, fmt::clock(eff_len))
                    };
                    theme::dim_small(ui, meta);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = px(5.);
                        if let Some(bid) = e.bid {
                            if ui
                                .add(egui::Button::new(RichText::new("Web").color(DIM).size(theme::small() * 0.9)).frame(false))
                                .on_hover_text(crate::app::BEATMAP_PAGE_TIP)
                                .clicked()
                            {
                                ms_rec::navigation::open_beatmap_page(bid, &self.units.client);
                            }
                        }
                        if ui
                            .add(egui::Button::new(RichText::new("Skip").color(DIM).size(theme::small() * 0.9)).frame(false))
                            .on_hover_text("Snooze this pick for 12 h")
                            .clicked()
                        {
                            to_snooze = Some(e.path.clone());
                        }
                    });
                });
            });
            ui.add_space(px(3.));
        }
        if self.std_playlist.total_count == 0 {
            theme::card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = px(4.);
                ui.label(RichText::new("Your osu!standard playlist is empty").strong().color(TEXT));
                theme::dim(ui, "Select standard maps in osu! to automatically add them here (stored separately in std.db so mania ratings and playlists stay isolated).");
            });
        } else if self.std_playlist.visible.is_empty() {
            theme::card(ui, |ui| {
                theme::dim(
                    ui,
                    if self.std_playlist.querying {
                        "Filtering osu!standard maps…"
                    } else {
                        "No standard maps match the current filter."
                    },
                );
            });
        } else {
            let shown_total = self.std_playlist.visible_total;
            let visible_rows = self.std_playlist.visible.clone();
            ScrollArea::vertical()
                .id_salt("std-playlist-rows")
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = px(4.);
                for (row_idx, e) in visible_rows.iter().enumerate() {
                    let (eff_sr, eff_ss) = e.for_mod(&active_mod);
                    let pb_opt = lookup_pb(e);
                    let is_picked = self.std_playlist.last_picked.as_ref() == Some(&e.path);
                    let row_bg = self.card_bgs.get_by_path(&e.path).cloned();
                    let row = ui.scope_builder(egui::UiBuilder::new().id_salt(("std-row", row_idx)).sense(Sense::click()), |ui| {
                        ui.style_mut().interaction.selectable_labels = false;
                        ui.spacing_mut().item_spacing.y = px(2.);
                        let hovered = ui.response().hovered();
                        let stroke = if is_picked {
                            Stroke::new(1.0, ACCENT.gamma_multiply(0.8))
                        } else {
                            Stroke::new(1.0, theme::BORDER)
                        };
                        let bg_col = if is_picked {
                            theme::ROW_CURRENT
                        } else if hovered {
                            theme::ROW_HOVER
                        } else {
                            theme::CARD
                        };
                        let frame = theme::card_frame(bg_col).stroke(stroke);
                        theme::card_with_bg(ui, frame, row_bg.as_ref(), |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = px(2.);
                            // Row 1: star rating + title on left, PP readout right-aligned (matching mania's row layout).
                            ui.horizontal(|ui| {
                                let right_w = px(82.);
                                let left_w = (ui.available_width() - right_w).max(px(60.));
                                ui.scope(|ui| {
                                    ui.set_max_width(left_w);
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = px(5.);
                                        ui.label(
                                            RichText::new(format!("{eff_sr:.2}★"))
                                                .strong()
                                                .color(std_star_color(eff_sr))
                                                .size(theme::body()),
                                        );
                                        let title = format!("{} - {} [{}]", e.artist, e.title, e.version);
                                        ui.add(egui::Label::new(RichText::new(&title).strong().color(TEXT)).truncate());
                                    });
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let pp_txt = if self.std_playlist.tab == StdTab::Pp {
                                        format!("~{:.0}pp", eff_ss * 0.85)
                                    } else {
                                        format!("{eff_ss:.0}pp SS")
                                    };
                                    let pp_tip = if self.std_playlist.tab == StdTab::Pp {
                                        let est_98 = eff_ss * 0.85;
                                        match ref_pp {
                                            Some(bp) => format!("{active_mod} Est. 98% FC: {est_98:.0}pp ({:+.0}pp vs best)\n{active_mod} SS: {eff_ss:.0}pp", est_98 - bp),
                                            None => format!("{active_mod} Est. 98% FC: {est_98:.0}pp\n{active_mod} SS: {eff_ss:.0}pp"),
                                        }
                                    } else {
                                        format!("100% FC (SS): {eff_ss:.0}pp")
                                    };
                                    ui.label(RichText::new(pp_txt).strong().color(TEXT))
                                        .on_hover_text(pp_tip);
                                });
                            });
                            // Row 2: metadata on left, PB / mods / Web / × right-aligned.
                            ui.horizontal(|ui| {
                                let base_rate = if e.rate > 0.05 { e.rate } else { 1.0 };
                                let target_rate = if active_mod == "DT" { 1.5 } else { 1.0 };
                                let eff_bpm = (e.bpm_main / base_rate) * target_rate;
                                let eff_len = (e.drain_secs * base_rate) / target_rate;
                                let mod_prefix = if active_mod != "NM" { format!("{active_mod} · ") } else { String::new() };
                                let meta = if self.std_playlist.tab == StdTab::Pp {
                                    format!("{mod_prefix}{} · AR {:.1} · {:.0} BPM", e.primary_skill, e.ar, eff_bpm)
                                } else {
                                    format!("{mod_prefix}{} · AR {:.1} · CS {:.1} · {:.0} BPM · {}", e.primary_skill, e.ar, e.cs, eff_bpm, fmt::clock(eff_len))
                                };
                                theme::dim_small(ui, meta);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = px(5.);
                                    if ui
                                        .add(egui::Button::new(RichText::new("×").color(DIM).size(theme::small())).frame(false))
                                        .on_hover_text("Remove from standard playlist")
                                        .clicked()
                                    {
                                        to_remove = Some(e.path.clone());
                                    }
                                    if let Some(bid) = e.bid {
                                        if ui
                                            .add(egui::Button::new(RichText::new("Web").color(DIM).size(theme::small() * 0.9)).frame(false))
                                            .on_hover_text(crate::app::BEATMAP_PAGE_TIP)
                                            .clicked()
                                        {
                                            ms_rec::navigation::open_beatmap_page(bid, &self.units.client);
                                        }
                                    }
                                    if !e.mods.is_empty() {
                                        ui.label(RichText::new(&e.mods).color(ACCENT).size(theme::small() * 0.9));
                                    }
                                    if let Some(pb) = pb_opt {
                                        let pb_txt = match pb.pp {
                                            Some(pp) => format!("PB {} {:.0}pp", pb.rank, pp),
                                            None => format!("PB {}", pb.rank),
                                        };
                                        ui.label(RichText::new(pb_txt).color(Color32::from_rgb(0x4a, 0xde, 0x80)).size(theme::small() * 0.9));
                                    }
                                });
                            });
                        });
                    });
                    let tip = format!(
                        "{} - {} [{}]\n\nClick: pick & copy · Ctrl+click / middle-click: copy only.\nRight-click: copy, skip for 12 h, website, remove.",
                        e.artist, e.title, e.version
                    );
                    let resp = row.response.on_hover_text(tip);
                    let copy_only = (resp.clicked() && ui.input(|i| i.modifiers.command)) || resp.middle_clicked();
                    if copy_only {
                        let txt = e.search_text();
                        self.std_playlist.scan_status = format!("Copied: {txt}");
                        to_copy = Some(txt);
                    } else if resp.clicked() {
                        let txt = e.search_text();
                        self.std_playlist.set_picked(e.clone(), row_idx + 1, &active_mod, ref_pp, top_stats, ref_sr);
                        self.std_playlist.pick_rand_cursor = None;
                        self.std_playlist.scan_status = format!("Copied: {txt}");
                        to_copy = Some(txt);
                    }
                    resp.context_menu(|ui| {
                        if ui.button("Copy search text").clicked() {
                            let txt = e.search_text();
                            self.std_playlist.scan_status = format!("Copied: {txt}");
                            to_copy = Some(txt);
                            ui.close();
                        }
                        if ui.button("Skip for 12 h").clicked() {
                            to_snooze = Some(e.path.clone());
                            ui.close();
                        }
                        if let Some(bid) = e.bid {
                            if ui.button("Open on osu! website").clicked() {
                                ms_rec::navigation::open_beatmap_page(bid, &self.units.client);
                                ui.close();
                            }
                        }
                        ui.separator();
                        if ui.button("Remove").clicked() {
                            to_remove = Some(e.path.clone());
                            ui.close();
                        }
                    });
                }
                if shown_total > MAX_SHOWN {
                    theme::dim_small(
                        ui,
                        format!(
                            "Showing top {MAX_SHOWN} of {shown_total} matching maps (Next & Random pick from all {shown_total})."
                        ),
                    );
                }
            });
        }

        if start_scan {
            self.start_std_scan();
        }
        if sync_top {
            self.sync_std_top_plays();
        }
        if self.std_playlist.write_prefs(&mut self.s.display.std) {
            self.request_save();
        }
        if let Some(p) = to_snooze {
            self.std_playlist.snooze_12h(&p);
        }
        if let Some(p) = to_remove {
            self.std_playlist.remove(&p);
        }
        if let Some(text) = to_copy {
            self.copy(text);
        }
    }

    /// Scan osu!lazer (`client.realm`) and osu!stable (`Songs`) on a background thread for osu!standard maps (capped at 500 new maps per run).
    fn start_std_scan(&mut self) {
        if self.std_playlist.scanning {
            return;
        }
        let mail = self.mail.clone();
        self.std_playlist.scan_cancel.store(false, std::sync::atomic::Ordering::Relaxed);
        self.std_playlist.scan_added.store(0, std::sync::atomic::Ordering::Relaxed);
        let cancel = self.std_playlist.scan_cancel.clone();
        let added_counter = self.std_playlist.scan_added.clone();
        self.std_playlist.scanning = true;
        self.std_playlist.scan_status = "Scanning osu! library for standard maps…".to_string();
        std::thread::Builder::new()
            .name("std-scan".into())
            .spawn(move || {
                const MAX_NEW: usize = 500;
                let mut added = 0usize;
                // Deduplicate against SQLite directly (O(1) RAM regardless of library size)
                // plus at most MAX_NEW newly added paths from this run.
                let db_conn = open_std_db().ok();
                let mut seen_new: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
                let mut try_add = |p: PathBuf| -> bool {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return true;
                    }
                    if seen_new.contains(&p) {
                        return false;
                    }
                    if let Some(ref conn) = db_conn {
                        let exists: i64 = conn
                            .query_row(
                                "SELECT EXISTS(SELECT 1 FROM std_maps WHERE path = ?1)",
                                params![p.to_string_lossy().as_ref()],
                                |r| r.get(0),
                            )
                            .unwrap_or(0);
                        if exists != 0 {
                            return false;
                        }
                    }
                    if ms_std::read_osu_mode(&p) != Some(0) {
                        return false;
                    }
                    let Ok(bytes) = std::fs::read(&p) else { return false };
                    let Ok(rep) = ms_std::analyze_bytes(&bytes, 1.0, "") else { return false };
                    seen_new.insert(p.clone());
                    mail.send(crate::app::Msg::StdScanEntry(Box::new(
                        StdPlaylistEntry::from_report(p, &rep),
                    )));
                    added += 1;
                    added_counter.store(added, std::sync::atomic::Ordering::Relaxed);
                    added >= MAX_NEW
                };

                // 1. osu!lazer (client.realm -> files/a/ab/sha256)
                let lazer = ms_data::paths::lazer_data();
                if lazer.join("client.realm").is_file() {
                    if let Ok(rows) = ms_data::imports::snapshot(None, true, None) {
                        let files_root = lazer.join("files");
                        for row in rows {
                            let Some(sha) = row.get("map").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
                                continue;
                            };
                            if let Some(p) = ms_data::paths::local_file(sha, &files_root).filter(|p| p.is_file()) {
                                if try_add(p) {
                                    mail.send(crate::app::Msg::StdScanDone(added));
                                    return;
                                }
                            }
                        }
                    }
                }

                // 2. osu!stable (Songs folder)
                let songs = ms_data::imports::stable_songs(&ms_data::paths::stable_data());
                if let Ok(dirs) = std::fs::read_dir(&songs) {
                    'outer: for dir in dirs.flatten() {
                        let Ok(files) = std::fs::read_dir(dir.path()) else { continue };
                        for f in files.flatten() {
                            let p = f.path();
                            if p.extension().and_then(|s| s.to_str()).is_none_or(|ext| !ext.eq_ignore_ascii_case("osu")) {
                                continue;
                            }
                            if try_add(p) {
                                break 'outer;
                            }
                        }
                    }
                }
                mail.send(crate::app::Msg::StdScanDone(added));
            })
            .ok();
    }

    /// Render the isolated osu!standard Stats page when `Stats` is open in standard mode.
    pub fn std_stats_ui(&mut self, ui: &mut egui::Ui) {
        let mut sync_top = false;
        let top_stats = self.std_history.top_stats();
        let (total_plays, best_pp, avg_acc, avg_ur) = self.std_history.summary();

        ScrollArea::vertical()
            .id_salt("std-stats-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = px(6.);

                // Summary card
                theme::card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = px(4.);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("osu!standard Stats").strong().color(TEXT));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let sync_lbl = if self.std_playlist.syncing_top { "Syncing…" } else { "Sync Top" };
                            if ui.add_enabled(!self.std_playlist.syncing_top, theme::Btn::new(sync_lbl)).clicked() {
                                sync_top = true;
                            }
                        });
                    });
                    if let Some((top1, sweet, floor, avg_sr)) = top_stats {
                        theme::dim_small(
                            ui,
                            format!("Online Top Plays:  #1 {top1:.0}pp · #20 {sweet:.0}pp · #100 {floor:.0}pp · Avg {avg_sr:.2}★"),
                        );
                    } else {
                        theme::dim_small(ui, "No online osu!standard top plays synced yet.");
                    }
                    if total_plays > 0 {
                        let mut parts = vec![format!("Local: {total_plays} play{}", if total_plays == 1 { "" } else { "s" })];
                        if let Some(bp) = self.std_history.session_best_pp {
                            parts.push(format!("Session best {bp:.0}pp"));
                        }
                        if let Some(p) = best_pp {
                            parts.push(format!("All-time {p:.0}pp"));
                        }
                        if let Some(a) = avg_acc {
                            parts.push(format!("Avg {a:.2}%"));
                        }
                        if let Some(u) = avg_ur {
                            parts.push(format!("UR {u:.1}"));
                        }
                        theme::dim_small(ui, parts.join(" · "));
                    }
                });

                // Library skillset distribution card
                self.std_playlist.refresh_summary();
                if self.std_playlist.total_count > 0 {
                    let max_c = self.std_playlist.skill_counts.first().map_or(1, |x| x.1).max(1) as f32;
                    theme::card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = px(3.);
                        ui.label(
                            RichText::new(format!("Indexed Library Skills ({} maps)", self.std_playlist.total_count))
                                .strong()
                                .color(TEXT)
                                .size(theme::small()),
                        );
                        for (skill, c) in &self.std_playlist.skill_counts {
                            let c = *c;
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = px(6.);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(px(88.), px(14.)),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.set_width(px(88.));
                                        ui.label(RichText::new(skill.as_str()).color(DIM).size(theme::small()));
                                    },
                                );
                                let bar_w = (ui.available_width() - px(46.)).max(px(24.));
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(bar_w, px(8.)), Sense::hover());
                                ui.painter().rect_filled(rect, px(3.), Color32::from_white_alpha(20));
                                let frac = (c as f32 / max_c).clamp(0.0, 1.0);
                                let fill = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() * frac, rect.height()));
                                ui.painter().rect_filled(fill, px(3.), ACCENT);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(px(40.), px(14.)),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        ui.set_width(px(40.));
                                        ui.label(RichText::new(format!("{c}")).color(TEXT).size(theme::small()));
                                    },
                                );
                            });
                        }
                    });
                }

                // Online Top Plays list
                if !self.std_history.top_plays.is_empty() {
                    theme::card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = px(3.);
                        ui.label(
                            RichText::new(format!("Top Plays ({})", self.std_history.top_plays.len()))
                                .strong()
                                .color(TEXT)
                                .size(theme::small()),
                        );
                        for (i, p) in self.std_history.top_plays.iter().take(50).enumerate() {
                            let rc = match p.rank.as_str() {
                                "SS" | "X" | "SSH" | "XH" => Color32::from_rgb(0xfb, 0xbf, 0x24),
                                "S" | "SH" => Color32::from_rgb(0x60, 0xa5, 0xfa),
                                "A" => Color32::from_rgb(0x4a, 0xde, 0x80),
                                "B" => Color32::from_rgb(0x38, 0xbd, 0xf8),
                                _ => TEXT,
                            };
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = px(5.);
                                ui.label(RichText::new(format!("#{}", i + 1)).color(DIM).size(theme::small()));
                                ui.label(RichText::new(&p.rank).strong().color(rc).size(theme::small()));
                                let left_w = (ui.available_width() - px(150.)).max(px(60.));
                                ui.scope(|ui| {
                                    ui.set_max_width(left_w);
                                    ui.add(egui::Label::new(RichText::new(&p.title).color(TEXT).size(theme::small())).truncate());
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = px(5.);
                                    if ui
                                        .add(egui::Button::new(RichText::new("Web").color(DIM).size(theme::small() * 0.9)).frame(false))
                                        .on_hover_text(crate::app::BEATMAP_PAGE_TIP)
                                        .clicked()
                                    {
                                        ms_rec::navigation::open_beatmap_page(p.bid, &self.units.client);
                                    }
                                    ui.label(RichText::new(format!("{:.0}pp", p.pp)).strong().color(ACCENT).size(theme::small()));
                                    let mut meta = format!("{:.1}%", p.acc);
                                    if !p.mods.is_empty() {
                                        meta = format!("{} {meta}", p.mods);
                                    }
                                    theme::dim_small(ui, meta);
                                });
                            });
                        }
                    });
                }
            });

        if sync_top {
            self.sync_std_top_plays();
        }
    }

    /// Fetch the player's online osu!standard top 100 plays from osu.ppy.sh (no API key needed).
    fn sync_std_top_plays(&mut self) {
        if self.std_playlist.syncing_top {
            return;
        }
        let user_id = ms_data::store::kv_get(&self.db, "user_id")
            .and_then(|v| v.as_i64())
            .or_else(|| {
                ms_data::store::kv_get(&self.db, "website_user")
                    .and_then(|v| v.get("id").and_then(|x| x.as_i64()))
            });
        let Some(id) = user_id else {
            self.std_playlist.scan_status = "No osu! user ID linked yet (link your profile in Settings).".to_string();
            return;
        };
        self.std_playlist.syncing_top = true;
        self.std_playlist.scan_status = "Fetching osu!standard top 100 plays…".to_string();
        let mail = self.mail.clone();
        std::thread::Builder::new()
            .name("std-top-plays".into())
            .spawn(move || {
                let url = format!("https://osu.ppy.sh/users/{id}/scores/best?mode=osu&limit=100");
                let res = (|| -> Result<Vec<StdTopPlay>, String> {
                    let resp = ureq::get(&url)
                        .set("User-Agent", "osulens/1.0")
                        .set("Accept", "application/json")
                        .timeout(std::time::Duration::from_secs(20))
                        .call()
                        .map_err(|e| e.to_string())?;
                    let body = resp.into_string().map_err(|e| e.to_string())?;
                    let rows: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
                    let mut out = Vec::new();
                    for s in rows.as_array().map_or(&[][..], Vec::as_slice) {
                        let Some(bid) = s["beatmap_id"].as_i64() else { continue };
                        let Some(pp) = s["pp"].as_f64().filter(|&p| p > 0.0) else { continue };
                        let stars = s["beatmap"]["difficulty_rating"].as_f64().unwrap_or(0.0);
                        let acc = s["accuracy"].as_f64().unwrap_or(0.0) * 100.0;
                        let rank = s["rank"].as_str().unwrap_or("").to_string();
                        let mods = s["mods"]
                            .as_array()
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|m| m["acronym"].as_str().or_else(|| m.as_str()))
                                    .collect::<Vec<_>>()
                                    .join("")
                            })
                            .unwrap_or_default();
                        let title = s["beatmapset"]["title"].as_str().unwrap_or("").to_string();
                        let played_at = s["ended_at"].as_str().unwrap_or("").to_string();
                        out.push(StdTopPlay { bid, pp, stars, acc, rank, mods, title, played_at });
                    }
                    Ok(out)
                })();
                mail.send(crate::app::Msg::StdTopPlays(res));
            })
            .ok();
    }
}

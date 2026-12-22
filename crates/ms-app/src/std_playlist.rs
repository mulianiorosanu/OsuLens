//! Isolated osu!standard playlist store & view.
//! Stored in `<cache>/std_playlist.json` so standard maps never pollute mania's recommender DB.
use crate::app::App;
use crate::fmt;
use crate::theme::{self, px, ACCENT, DIM, TEXT};
use eframe::egui::{self, Align, Color32, Layout, RichText, ScrollArea, Sense, Stroke};
use ms_std::StdReport;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const FILE_NAME: &str = "std_playlist.json";
const HISTORY_FILE_NAME: &str = "std_history.json";
const HISTORY_LIMIT: usize = 500;
const MAX_SHOWN: usize = 25;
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

    fn matches(&self, query: &str, skill: &str, min_sr: f64, max_sr: f64) -> bool {
        if self.stars < min_sr || self.stars > max_sr {
            return false;
        }
        if skill != "All"
            && self.primary_skill != skill
            && !self.skills.iter().any(|s| s == skill)
        {
            return false;
        }
        if query.is_empty() {
            return true;
        }
        let q = query.to_ascii_lowercase();
        self.title.to_ascii_lowercase().contains(&q)
            || self.artist.to_ascii_lowercase().contains(&q)
            || self.version.to_ascii_lowercase().contains(&q)
            || self.creator.to_ascii_lowercase().contains(&q)
            || self.primary_skill.to_ascii_lowercase().contains(&q)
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

#[derive(Default)]
pub struct StdHistory {
    pub records: Vec<StdScoreRecord>,
    pub session_plays: u32,
    pub session_best_pp: Option<f64>,
}

fn history_path() -> PathBuf {
    ms_data::paths::cache().join(HISTORY_FILE_NAME)
}

impl StdHistory {
    pub fn load() -> Self {
        let records: Vec<StdScoreRecord> = std::fs::read_to_string(history_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self { records, session_plays: 0, session_best_pp: None }
    }

    pub fn record(&mut self, res: &crate::app::StdResult) {
        let pp = res.play_pp.as_ref().map(|p| p.pp);
        let fc_pp = res.play_pp.as_ref().map(|p| p.fc_pp);
        self.session_plays = self.session_plays.saturating_add(1);
        if let Some(v) = pp {
            self.session_best_pp = Some(self.session_best_pp.map_or(v, |cur| cur.max(v)));
        }
        self.records.push(StdScoreRecord {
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
        });
        if self.records.len() > HISTORY_LIMIT {
            let excess = self.records.len() - HISTORY_LIMIT;
            self.records.drain(0..excess);
        }
        let p = history_path();
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.records) {
            let _ = std::fs::write(&p, json);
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

pub struct StdPlaylist {
    pub entries: Vec<StdPlaylistEntry>,
    pub tab: StdTab,
    pub pp_mod: String,
    pub query: String,
    pub skill: String,
    pub min_sr: f64,
    pub max_sr: f64,
    pub sort: StdSort,
    pub played_filter: PlayedFilter,
    pub last_picked: Option<PathBuf>,
    pub show_snoozed: bool,
    pub scanning: bool,
    pub scan_status: String,
    pub scan_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub scan_added: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    dirty: bool,
}

impl Default for StdPlaylist {
    fn default() -> Self {
        Self::load()
    }
}

fn store_path() -> PathBuf {
    ms_data::paths::cache().join(FILE_NAME)
}

impl StdPlaylist {
    pub fn load() -> Self {
        let entries: Vec<StdPlaylistEntry> = std::fs::read_to_string(store_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            entries,
            tab: StdTab::Pp,
            pp_mod: "NM".to_string(),
            query: String::new(),
            skill: "All".to_string(),
            min_sr: 0.0,
            max_sr: 12.0,
            sort: StdSort::Recent,
            played_filter: PlayedFilter::All,
            last_picked: None,
            show_snoozed: false,
            scanning: false,
            scan_status: String::new(),
            scan_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            scan_added: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            dirty: false,
        }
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
        self.skill = p.pl_skill.clone();
        self.min_sr = p.pl_min_sr;
        self.max_sr = p.pl_max_sr;
        self.played_filter = match p.pl_played.as_str() {
            "played" => PlayedFilter::Played,
            "unplayed" => PlayedFilter::Unplayed,
            _ => PlayedFilter::All,
        };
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
        let changed = p.pl_tab != tab
            || p.pl_pp_mod != self.pp_mod
            || p.pl_sort != sort
            || p.pl_skill != self.skill
            || (p.pl_min_sr - self.min_sr).abs() > 1e-3
            || (p.pl_max_sr - self.max_sr).abs() > 1e-3
            || p.pl_played != played;
        if changed {
            p.pl_tab = tab;
            p.pl_pp_mod = self.pp_mod.clone();
            p.pl_sort = sort;
            p.pl_skill = self.skill.clone();
            p.pl_min_sr = self.min_sr;
            p.pl_max_sr = self.max_sr;
            p.pl_played = played;
        }
        changed
    }

    pub fn save_if_dirty(&mut self) {
        if !self.dirty {
            return;
        }
        let p = store_path();
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.entries) {
            if std::fs::write(&p, json).is_ok() {
                self.dirty = false;
            }
        }
    }

    /// Insert or update an entry for `(path, mods, rate)`. Returns true if changed.
    pub fn record(&mut self, path: PathBuf, rep: &StdReport) -> bool {
        let next = StdPlaylistEntry::from_report(path.clone(), rep);
        if let Some(existing) = self.entries.iter_mut().find(|e| e.path == path) {
            if (existing.rate - next.rate).abs() < 1e-3
                && existing.mods == next.mods
                && (existing.stars - next.stars).abs() < 1e-3
            {
                existing.added_at = next.added_at;
                self.dirty = true;
                return false;
            }
            *existing = next;
        } else {
            self.entries.push(next);
        }
        self.dirty = true;
        self.save_if_dirty();
        true
    }

    pub fn remove(&mut self, path: &PathBuf) {
        let before = self.entries.len();
        self.entries.retain(|e| &e.path != path);
        if self.entries.len() != before {
            self.dirty = true;
            self.save_if_dirty();
        }
    }

    pub fn filtered_indices(&self) -> Vec<usize> {
        let q = self.query.trim();
        let now_s = ms_data::store::now() as i64;
        let mut idx: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                (self.show_snoozed || e.snoozed_until <= now_s)
                    && e.matches(q, &self.skill, self.min_sr, self.max_sr)
            })
            .map(|(i, _)| i)
            .collect();
        match self.sort {
            StdSort::Recommended | StdSort::Recent => idx.sort_by(|&a, &b| self.entries[b].added_at.cmp(&self.entries[a].added_at)),
            StdSort::Stars => idx.sort_by(|&a, &b| self.entries[b].stars.total_cmp(&self.entries[a].stars)),
            StdSort::Bpm => idx.sort_by(|&a, &b| self.entries[b].bpm_main.total_cmp(&self.entries[a].bpm_main)),
            StdSort::Pp => idx.sort_by(|&a, &b| self.entries[b].ss_pp.total_cmp(&self.entries[a].ss_pp)),
            StdSort::Title => idx.sort_by(|&a, &b| {
                self.entries[a]
                    .title
                    .to_ascii_lowercase()
                    .cmp(&self.entries[b].title.to_ascii_lowercase())
            }),
        }
        idx
    }

    /// Cycle through the given filtered indices (simple deterministic next after `last_picked`).
    pub fn pick_next_from(&mut self, filtered: &[usize]) -> Option<StdPlaylistEntry> {
        if filtered.is_empty() {
            return None;
        }
        let pos = self
            .last_picked
            .as_ref()
            .and_then(|p| filtered.iter().position(|&i| &self.entries[i].path == p))
            .map_or(0, |i| (i + 1) % filtered.len());
        let picked = self.entries[filtered[pos]].clone();
        self.last_picked = Some(picked.path.clone());
        Some(picked)
    }

    /// Pick a pseudo-random map from the given filtered indices (avoiding repeating `last_picked` when possible).
    pub fn pick_random_from(&mut self, filtered: &[usize]) -> Option<StdPlaylistEntry> {
        if filtered.is_empty() {
            return None;
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos() as usize);
        let mut pos = nanos % filtered.len();
        if filtered.len() > 1 && self.last_picked.as_ref() == Some(&self.entries[filtered[pos]].path) {
            pos = (pos + 1) % filtered.len();
        }
        let picked = self.entries[filtered[pos]].clone();
        self.last_picked = Some(picked.path.clone());
        Some(picked)
    }

    /// Hide a map from picks for 12 hours.
    pub fn snooze_12h(&mut self, path: &PathBuf) {
        if let Some(e) = self.entries.iter_mut().find(|e| &e.path == path) {
            e.snoozed_until = ms_data::store::now() as i64 + 12 * 3600;
            self.dirty = true;
            self.save_if_dirty();
        }
    }

    /// Insert an entry from a background library scan without overwriting an existing entry.
    pub fn insert_scanned(&mut self, entry: StdPlaylistEntry) {
        if !self.entries.iter().any(|e| e.path == entry.path) {
            self.entries.push(entry);
            self.dirty = true;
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
            let sr_label = if self.std_playlist.min_sr <= 0.05 && self.std_playlist.max_sr >= 11.95 {
                "Star Filter".to_string()
            } else {
                format!("{:.1}–{:.1}★", self.std_playlist.min_sr, self.std_playlist.max_sr)
            };
            ui.menu_button(sr_label, |ui| {
                if ui
                    .selectable_label(self.std_playlist.min_sr <= 0.05 && self.std_playlist.max_sr >= 11.95, "All Stars")
                    .clicked()
                {
                    self.std_playlist.min_sr = 0.0;
                    self.std_playlist.max_sr = 12.0;
                    ui.close();
                }
                ui.separator();
                for &(lbl, lo, hi) in &[
                    ("1★–2★ (Normal)", 1.0, 2.0),
                    ("2★–3★ (Hard)", 2.0, 3.0),
                    ("3★–4★ (Hard+)", 3.0, 4.0),
                    ("4★–5★ (Insane)", 4.0, 5.0),
                    ("5★–6★ (Insane+)", 5.0, 6.0),
                    ("6★–7★ (Expert)", 6.0, 7.0),
                    ("7★–8★ (Expert+)", 7.0, 8.0),
                    ("8★+ (Master)", 8.0, 12.0),
                ] {
                    let active = (self.std_playlist.min_sr - lo).abs() < 1e-2 && (self.std_playlist.max_sr - hi).abs() < 1e-2;
                    if ui.selectable_label(active, lbl).clicked() {
                        self.std_playlist.min_sr = lo;
                        self.std_playlist.max_sr = hi;
                        ui.close();
                    }
                }
            });
            let sk_label = if self.std_playlist.skill == "All" {
                "Skillsets".to_string()
            } else {
                format!("Skill: {}", self.std_playlist.skill)
            };
            ui.menu_button(sk_label, |ui| {
                for &sk in SKILL_FILTERS {
                    if ui.selectable_label(self.std_playlist.skill == sk, sk).clicked() {
                        self.std_playlist.skill = sk.to_string();
                        self.std_playlist.tab = StdTab::Library;
                        ui.close();
                    }
                }
            });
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

        let (_, hist_best_pp, _, _) = self.std_history.summary();
        // Build O(1) PB lookup map once per frame instead of linear-scanning std_history per row.
        let mut pb_map: std::collections::HashMap<&std::path::Path, &StdScoreRecord> =
            std::collections::HashMap::with_capacity(self.std_history.records.len().min(512));
        for r in &self.std_history.records {
            pb_map
                .entry(r.path.as_path())
                .and_modify(|cur| {
                    let better = r
                        .pp
                        .unwrap_or(-1.0)
                        .total_cmp(&cur.pp.unwrap_or(-1.0))
                        .then_with(|| r.accuracy.total_cmp(&cur.accuracy));
                    if better.is_gt() {
                        *cur = r;
                    }
                })
                .or_insert(r);
        }
        let ref_pp = hist_best_pp
            .or_else(|| current_std.as_ref().and_then(|(_, r)| r.pp_milestones.last().map(|m| m.total * 0.85)));
        let ref_sr = current_std.as_ref().map(|(_, r)| r.stars);
        let active_mod = if self.std_playlist.tab == StdTab::Pp {
            self.std_playlist.pp_mod.clone()
        } else {
            "NM".to_string()
        };
        let compute_indices = |pl: &StdPlaylist| -> Vec<usize> {
            let mut list: Vec<usize> = pl
                .filtered_indices()
                .into_iter()
                .filter(|&i| {
                    let played = pb_map.contains_key(pl.entries[i].path.as_path());
                    match pl.played_filter {
                        PlayedFilter::All => true,
                        PlayedFilter::Played => played,
                        PlayedFilter::Unplayed => !played,
                    }
                })
                .filter(|&i| {
                    if pl.tab != StdTab::Pp {
                        return true;
                    }
                    let e = &pl.entries[i];
                    let (_, eff_ss) = e.for_mod(&active_mod);
                    if let Some(pb_pp) = pb_map.get(e.path.as_path()).and_then(|pb| pb.pp) {
                        if eff_ss > 0.0 && pb_pp >= eff_ss * 0.99 {
                            return false;
                        }
                    }
                    true
                })
                .collect();
            if pl.sort == StdSort::Recommended {
                let target_pp = ref_pp.unwrap_or(0.0);
                list.sort_by(|&a, &b| {
                    let score = |i: usize| -> f64 {
                        let e = &pl.entries[i];
                        let (eff_sr, eff_ss) = e.for_mod(&active_mod);
                        let est_98 = eff_ss * 0.85;
                        if target_pp > 10.0 {
                            let gain = est_98 - target_pp;
                            if gain >= -target_pp * 0.15 {
                                -gain.abs() + if gain > 0.0 { 15.0 } else { 0.0 }
                            } else {
                                -1000.0 + est_98
                            }
                        } else if let Some(sr) = ref_sr {
                            -(eff_sr - sr).abs()
                        } else {
                            eff_ss
                        }
                    };
                    score(b).total_cmp(&score(a))
                });
            }
            list
        };

        let visible_for_pick = compute_indices(&self.std_playlist);

        ui.horizontal_wrapped(|ui| {
            let can_next = !visible_for_pick.is_empty();
            let next_resp = ui
                .add_enabled(can_next, theme::Btn::new("Next").primary())
                .on_hover_text("Copy the next matching standard map to clipboard.\nRight-click: snooze current pick for 12 h.");
            if next_resp.clicked() {
                if let Some(entry) = self.std_playlist.pick_next_from(&visible_for_pick) {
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
            if ui
                .add_enabled(can_next, theme::Btn::new("Random"))
                .on_hover_text("Pick a random matching standard map")
                .clicked()
            {
                if let Some(entry) = self.std_playlist.pick_random_from(&visible_for_pick) {
                    let txt = entry.search_text();
                    self.std_playlist.scan_status = format!("Copied: {txt}");
                    to_copy = Some(txt);
                }
            }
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
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let count = visible_for_pick.len();
                let total = self.std_playlist.entries.len();
                let now_s = ms_data::store::now() as i64;
                let snoozed = self.std_playlist.entries.iter().filter(|e| e.snoozed_until > now_s).count();
                let label = if count > MAX_SHOWN {
                    format!("{count} matching · top {MAX_SHOWN}")
                } else {
                    format!("{count}/{total} maps")
                };
                let tip = if snoozed > 0 {
                    format!("{count} matching of {total} indexed · {snoozed} snoozed")
                } else {
                    format!("{count} matching of {total} indexed")
                };
                theme::dim_small(ui, label).on_hover_text(tip);
            });
        });
        if self.std_playlist.scanning {
            let added = self.std_playlist.scan_added.load(std::sync::atomic::Ordering::Relaxed);
            theme::bar(ui, ((added % 500) as f32) / 500.0);
        }
        if !self.std_playlist.scan_status.is_empty() {
            theme::dim_small(ui, &self.std_playlist.scan_status);
        }

        ui.add_space(px(4.));
        ui.horizontal(|ui| {
            let sr_w = px(138.);
            ui.add(
                egui::TextEdit::singleline(&mut self.std_playlist.query)
                    .hint_text("Filter title, artist, mapper, skill…")
                    .desired_width((ui.available_width() - sr_w).max(px(100.))),
            );
            ui.label(RichText::new("★").color(DIM).size(theme::small()));
            ui.add(egui::DragValue::new(&mut self.std_playlist.min_sr).range(0.0..=12.0).speed(0.1).max_decimals(1));
            ui.label(RichText::new("–").color(DIM).size(theme::small()));
            ui.add(egui::DragValue::new(&mut self.std_playlist.max_sr).range(0.0..=12.0).speed(0.1).max_decimals(1));
        });

        ui.add_space(px(3.));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = px(4.);
            ui.spacing_mut().item_spacing.y = px(3.);
            for &sk in SKILL_FILTERS {
                let active = self.std_playlist.skill == sk;
                if ui.add(theme::Btn::new(sk).selected(active)).clicked() {
                    self.std_playlist.skill = sk.to_string();
                }
            }
        });

        ui.add_space(px(5.));
        let (total_plays, best_pp, avg_acc, avg_ur) = self.std_history.summary();
        if total_plays > 0 {
            let mut parts = vec![format!("Plays: {total_plays}")];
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
                            .entries
                            .iter()
                            .find(|e| e.path == r.path)
                            .map(|e| format!("{} [{}]", e.title, e.version))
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
        let indices = visible_for_pick;
        // Pin the currently picked map at the top (matching mania's Playlist window).
        if let Some(picked_idx) = self
            .std_playlist
            .last_picked
            .as_ref()
            .and_then(|p| self.std_playlist.entries.iter().position(|e| &e.path == p))
        {
            let e = &self.std_playlist.entries[picked_idx];
            let pick_bg = self.card_bgs.get_by_path(&e.path).cloned();
            let frame = theme::card_frame(theme::ROW_CURRENT)
                .stroke(Stroke::new(1.0, theme::CHIP_ON.gamma_multiply(0.7)));
            theme::card_with_bg(ui, frame, pick_bg.as_ref(), |ui| {
                ui.set_width((ui.available_width()).max(px(120.)));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("→ {:.2}★", e.stars))
                            .strong()
                            .color(std_star_color(e.stars))
                            .size(theme::small()),
                    );
                    let title = format!("{} - {} [{}]", e.artist, e.title, e.version);
                    if ui
                        .add(egui::Label::new(RichText::new(&title).strong().color(TEXT).size(theme::small())).truncate().sense(Sense::click()))
                        .on_hover_text("Click to copy current pick to clipboard")
                        .clicked()
                    {
                        to_copy = Some(e.search_text());
                    }
                });
            });
            ui.add_space(px(3.));
        }
        if self.std_playlist.entries.is_empty() {
            theme::card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = px(4.);
                ui.label(RichText::new("Your osu!standard playlist is empty").strong().color(TEXT));
                theme::dim(ui, "Select standard maps in osu! to automatically add them here (stored separately in std_playlist.json so mania ratings and playlists stay isolated).");
            });
        } else if indices.is_empty() {
            theme::card(ui, |ui| {
                theme::dim(ui, "No standard maps match the current filter.");
            });
        } else {
            let shown_total = indices.len();
            let cap = shown_total.min(MAX_SHOWN);
            ScrollArea::vertical()
                .id_salt("std-playlist-rows")
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = px(4.);
                for &idx in indices.iter().take(cap) {
                    let e = &self.std_playlist.entries[idx];
                    let (eff_sr, eff_ss) = e.for_mod(&active_mod);
                    let pb_opt = pb_map.get(e.path.as_path()).copied();
                    let is_picked = self.std_playlist.last_picked.as_ref() == Some(&e.path);
                    let stroke = if is_picked {
                        Stroke::new(1.0, ACCENT.gamma_multiply(0.8))
                    } else {
                        Stroke::new(1.0, theme::BORDER)
                    };
                    let row_bg = self.card_bgs.get_by_path(&e.path).cloned();
                    let frame = theme::card_frame(if is_picked { theme::ROW_CURRENT } else { theme::CARD }).stroke(stroke);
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
                                    let resp = ui
                                        .add(
                                            egui::Label::new(RichText::new(&title).strong().color(TEXT))
                                                .truncate()
                                                .sense(Sense::click()),
                                        )
                                        .on_hover_text("Click to copy for osu! song search\nRight-click: snooze or remove.");
                                    if resp.clicked() {
                                        let txt = e.search_text();
                                        self.std_playlist.last_picked = Some(e.path.clone());
                                        self.std_playlist.scan_status = format!("Copied: {txt}");
                                        to_copy = Some(txt);
                                    }
                                    resp.context_menu(|ui| {
                                        if ui.button("Snooze 12 h").clicked() {
                                            to_snooze = Some(e.path.clone());
                                            ui.close();
                                        }
                                        if ui.button("Remove").clicked() {
                                            to_remove = Some(e.path.clone());
                                            ui.close();
                                        }
                                    });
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
                            let meta = if self.std_playlist.tab == StdTab::Pp {
                                format!("{} · AR {:.1} · {:.0} BPM", e.primary_skill, e.ar, e.bpm_main)
                            } else {
                                format!("{} · AR {:.1} · CS {:.1} · {:.0} BPM · {}", e.primary_skill, e.ar, e.cs, e.bpm_main, fmt::clock(e.drain_secs))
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
        let existing: std::collections::HashSet<PathBuf> =
            self.std_playlist.entries.iter().map(|e| e.path.clone()).collect();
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
                let mut seen = existing;
                let mut try_add = |p: PathBuf| -> bool {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return true;
                    }
                    if seen.contains(&p) || ms_std::read_osu_mode(&p) != Some(0) {
                        return false;
                    }
                    let Ok(bytes) = std::fs::read(&p) else { return false };
                    let Ok(rep) = ms_std::analyze_bytes(&bytes, 1.0, "") else { return false };
                    seen.insert(p.clone());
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
}

//! The selected map's background image behind the main and playlist windows (user 2026-11-21: "the background image
//! changes with the selected map"): found, decoded, blurred and dimmed off the UI thread; the newest selection wins.
use crate::app::{Mail, Msg};
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use ms_data::paths;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime};

const FADE: f64 = 0.3; // seconds a new image takes to come in
/// One map's image, blurred, at its own brightness (the window dims it by how bright the part it shows is);
/// `lum`: its brightness on a GRID × GRID raster.
pub struct Images {
    pub light: ColorImage,
    pub card: ColorImage,
    pub lum: Vec<f32>,
}

pub const GRID: usize = 16;

/// The background file a chart names: its `[Events]` line `0,0,"file",…`.
pub fn named(chart: &str) -> Option<String> {
    let events = chart.split("[Events]").nth(1)?;
    events.lines().take_while(|l| !l.starts_with('[')).find_map(|l| {
        let mut parts = l.splitn(3, ',');
        if parts.next()?.trim() != "0" || parts.next().is_none() {
            return None;
        }
        let rest = parts.next()?.trim();
        let name = if let Some(after_q) = rest.strip_prefix('"') {
            after_q.split('"').next()?
        } else {
            rest.split(',').next()?
        };
        let clean = name.trim().replace('\\', "/");
        (!clean.is_empty()).then_some(clean)
    })
}

/// lazer keeps files by hash: every chart's image hash, read from its database when a chart is new to us.
#[derive(Default)]
struct Index {
    by_chart: HashMap<String, String>,
    read: Option<(Option<SystemTime>, Instant)>,
}

impl Index {
    fn file(&mut self, chart: &str) -> Option<PathBuf> {
        let root = paths::lazer_data();
        let realm = root.join("client.realm");
        let stamp = std::fs::metadata(&realm).ok().and_then(|m| m.modified().ok());
        // A chart without an image misses every time: one read per change of the database, a minute apart at most.
        let stale = self.read.is_none_or(|(at, when)| at != stamp && when.elapsed().as_secs() >= 60);
        if !self.by_chart.contains_key(chart) && stale {
            if let Ok(found) = ms_data::imports::with_copy(&realm, ms_data::realm::backgrounds) {
                self.by_chart = found;
            }
            self.read = Some((stamp, Instant::now()));
        }
        paths::local_file(self.by_chart.get(chart)?, &root).filter(|p| p.is_file())
    }
}

/// Resolve a background filename next to a `.osu` chart, falling back to a case-insensitive
/// match in the parent folder (handles mismatched casing in some beatmap archives).
fn resolve_beside(dir: &Path, rel: &str) -> Option<PathBuf> {
    let exact = dir.join(rel);
    if exact.is_file() {
        return Some(exact);
    }
    let long = paths::long_path(&exact);
    if long.is_file() {
        return Some(long);
    }
    let target = rel.replace('\\', "/");
    let mut cur = dir.to_path_buf();
    for seg in target.split('/').filter(|s| !s.is_empty()) {
        let lower = seg.to_ascii_lowercase();
        let next = std::fs::read_dir(paths::long_path(&cur))
            .ok()?
            .filter_map(Result::ok)
            .find(|e| e.file_name().to_string_lossy().to_ascii_lowercase() == lower)?
            .path();
        cur = next;
    }
    cur.is_file().then_some(cur)
}

/// osu!stable's `osu!.db` index: md5 -> (folder, .osu filename) for resolving playlist card backgrounds.
#[derive(Default)]
struct StableIndex {
    by_md5: HashMap<String, (String, String)>,
    read: Option<(Option<SystemTime>, Instant)>,
}

impl StableIndex {
    fn chart_path(&mut self, md5: &str) -> Option<PathBuf> {
        let root = paths::stable_data();
        let db = root.join("osu!.db");
        let stamp = std::fs::metadata(&db).ok().and_then(|m| m.modified().ok());
        let stale = self.read.is_none_or(|(at, when)| at != stamp && when.elapsed().as_secs() >= 60);
        let key = md5.to_ascii_lowercase();
        if !self.by_md5.contains_key(&key) && stale {
            if let Ok(bytes) = std::fs::read(&db) {
                if let Ok((_, charts)) = ms_data::stable::library(&bytes) {
                    self.by_md5 = charts
                        .into_iter()
                        .map(|c| (c.md5.to_ascii_lowercase(), (c.folder, c.file)))
                        .collect();
                }
            }
            self.read = Some((stamp, Instant::now()));
        }
        let (folder, file) = self.by_md5.get(&key)?;
        let path = root.join("Songs").join(folder).join(file);
        if path.is_file() { Some(path) } else { Some(paths::long_path(&path)).filter(|p| p.is_file()) }
    }
}

/// Shared lazer/stable beatmap background indices so `Backdrop` and `CardBgs` do not duplicate
/// full `client.realm` and `osu!.db` maps in RAM.
fn shared_indices() -> &'static Mutex<(Index, StableIndex)> {
    static INDICES: OnceLock<Mutex<(Index, StableIndex)>> = OnceLock::new();
    INDICES.get_or_init(|| Mutex::new((Index::default(), StableIndex::default())))
}

/// Fallback for maps where `[Events]` omitted or altered the background line (e.g. rate-changed
/// difficulties): picks a `bg`/`background` image or the largest `.jpg`/`.jpeg`/`.png` in the folder.
fn fallback_image_in_dir(dir: &Path) -> Option<PathBuf> {
    let entries: Vec<PathBuf> = std::fs::read_dir(paths::long_path(dir))
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png"))
        })
        .collect();
    if entries.is_empty() {
        return None;
    }
    entries
        .iter()
        .find(|p| {
            p.file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|n| {
                    let l = n.to_ascii_lowercase();
                    l == "bg" || l == "background" || l.starts_with("bg_") || l.starts_with("bg ")
                })
        })
        .cloned()
        .or_else(|| {
            entries
                .into_iter()
                .max_by_key(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
        })
}

fn find(chart: &Path, index: &mut Index) -> Option<PathBuf> {
    // beside the chart: stable's Songs folder (with long-path and case-insensitive fallback)
    let read_chart = std::fs::read(chart).or_else(|_| std::fs::read(paths::long_path(chart))).ok();
    let beside = read_chart
        .and_then(|d| named(&String::from_utf8_lossy(&d)))
        .and_then(|n| resolve_beside(chart.parent()?, &n));
    beside
        .or_else(|| index.file(chart.file_name()?.to_str()?))
        .or_else(|| fallback_image_in_dir(chart.parent()?))
}

fn find_pick(sha: Option<&str>, md5: Option<&str>, realm: &mut Index, stable: &mut StableIndex) -> Option<PathBuf> {
    if let Some(s) = sha {
        if let Some(p) = realm.file(s) {
            return Some(p);
        }
        // Also try reading the .osu file directly by sha if it exists in lazer files
        if let Some(osu) = paths::local_file(s, &paths::lazer_data()).filter(|p| p.is_file()) {
            if let Some(p) = find(&osu, realm) {
                return Some(p);
            }
        }
    }
    if let Some(m) = md5 {
        if let Some(osu) = stable.chart_path(m) {
            return find(&osu, realm);
        }
    }
    None
}

fn decode_card(data: &[u8]) -> Option<ColorImage> {
    let full = image::load_from_memory(data).ok()?;
    let thumb = full.thumbnail(360, 140).to_rgba8();
    Some(colour(&thumb))
}

pub struct CardBgRequest {
    pub key: String,
    pub sha: Option<String>,
    pub md5: Option<String>,
    pub set_id: Option<i64>,
    pub path: Option<PathBuf>,
}

/// Per-card background image cache for the Playlist window, decoded off the UI thread.
pub struct CardBgs {
    tx: Sender<CardBgRequest>,
    requested: std::collections::HashSet<String>,
    installed_seen: std::collections::HashSet<String>,
    textures: HashMap<String, Option<TextureHandle>>,
    order: std::collections::VecDeque<String>,
}

impl CardBgs {
    pub fn new(mail: Mail) -> Self {
        let (tx, rx) = channel::<CardBgRequest>();
        std::thread::Builder::new()
            .name("card-bgs".into())
            .spawn(move || {
                while let Ok(req) = rx.recv() {
                    let found = {
                        let mut guard = shared_indices().lock().unwrap_or_else(|e| e.into_inner());
                        let (realm, stable) = &mut *guard;
                        req.path
                            .as_deref()
                            .and_then(|p| {
                                find(p, realm).or_else(|| {
                                    // Resolve content-addressed stable blob paths (`stable/files/a/ab/<sha256>`) via osu!.db or Songs.
                                    let data = std::fs::read(p).or_else(|_| std::fs::read(paths::long_path(p))).ok()?;
                                    let md5 = format!("{:x}", md5::compute(&data));
                                    if let Some(real_osu) = stable.chart_path(&md5) {
                                        if let Some(bg) = find(&real_osu, realm) {
                                            return Some(bg);
                                        }
                                    }
                                    let text = String::from_utf8_lossy(&data);
                                    let set_id = beatmap_set_id(&text);
                                    let bg = named(&text);
                                    if set_id.is_some() || bg.is_some() {
                                        return find_in_stable_songs(set_id, bg.as_deref());
                                    }
                                    None
                                })
                            })
                            .or_else(|| find_pick(req.sha.as_deref(), req.md5.as_deref(), realm, stable))
                            .or_else(|| req.set_id.and_then(|id| find_in_stable_songs(Some(id), None)))
                    };
                    let img = found
                        .and_then(|p| std::fs::read(&p).or_else(|_| std::fs::read(paths::long_path(&p))).ok())
                        .and_then(|d| decode_card(&d));
                    mail.send(Msg::CardBg(req.key, img));
                }
            })
            .expect("a thread");
        CardBgs {
            tx,
            requested: std::collections::HashSet::new(),
            installed_seen: std::collections::HashSet::new(),
            textures: HashMap::new(),
            order: std::collections::VecDeque::new(),
        }
    }

    pub fn get(&mut self, sha: Option<&str>, md5: Option<&str>, set_id: Option<i64>, installed: bool) -> Option<&TextureHandle> {
        let key = sha.or(md5)?;
        // If a web map was just downloaded, retry its lookup once even if we previously cached None.
        if installed && self.installed_seen.insert(key.to_string()) {
            if self.textures.get(key).is_some_and(Option::is_none) {
                self.textures.remove(key);
                self.requested.remove(key);
            }
        }
        if !self.textures.contains_key(key) && self.requested.insert(key.to_string()) {
            let _ = self.tx.send(CardBgRequest {
                key: key.to_string(),
                sha: sha.map(str::to_string),
                md5: md5.map(str::to_string),
                set_id,
                path: None,
            });
        }
        self.textures.get(key).and_then(Option::as_ref)
    }

    pub fn get_by_path(&mut self, path: &Path) -> Option<&TextureHandle> {
        let key = path.to_string_lossy().into_owned();
        if !self.textures.contains_key(&key) && self.requested.insert(key.clone()) {
            let _ = self.tx.send(CardBgRequest {
                key: key.clone(),
                sha: None,
                md5: None,
                set_id: None,
                path: Some(path.to_path_buf()),
            });
        }
        self.textures.get(&key).and_then(Option::as_ref)
    }

    pub fn arrived(&mut self, ctx: &egui::Context, key: String, img: Option<ColorImage>) {
        let tex = img.map(|ci| ctx.load_texture(format!("card-bg-{key}"), ci, TextureOptions::LINEAR));
        self.textures.insert(key.clone(), tex);
        if let Some(pos) = self.order.iter().position(|k| k == &key) {
            self.order.remove(pos);
        }
        self.order.push_back(key);
        while self.order.len() > 128 {
            if let Some(old) = self.order.pop_front() {
                self.textures.remove(&old);
                self.requested.remove(&old);
                self.installed_seen.remove(&old);
            }
        }
    }
}

fn colour(img: &image::RgbaImage) -> ColorImage {
    ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw())
}

pub fn decode(data: &[u8]) -> Option<Images> {
    let full = image::load_from_memory(data).ok()?;
    let card = colour(&full.thumbnail(480, 200).to_rgba8());
    // Small, then stretched by the GPU's linear filter: a wide blur for the cost of a thumbnail.
    let light = image::imageops::blur(&full.thumbnail(320, 320).to_rgba8(), 2.5);
    let (w, h) = (light.width() as usize, light.height() as usize);
    let mut lum = vec![(0f32, 0u32); GRID * GRID];
    for (x, y, p) in light.enumerate_pixels() {
        let cell = &mut lum[(y as usize * GRID / h.max(1)).min(GRID - 1) * GRID + (x as usize * GRID / w.max(1)).min(GRID - 1)];
        *cell = (cell.0 + (0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])) / 255., cell.1 + 1);
    }
    // an image under 16 px a side leaves cells empty: they take the whole image's brightness
    let all = lum.iter().map(|c| c.0).sum::<f32>() / lum.iter().map(|c| c.1).sum::<u32>().max(1) as f32;
    Some(Images { light: colour(&light), card, lum: lum.into_iter().map(|(s, n)| if n == 0 { all } else { s / n as f32 }).collect() })
}

type Shown = (TextureHandle, TextureHandle, std::sync::Arc<Vec<f32>>);

pub struct Backdrop {
    tx: Sender<(PathBuf, Option<String>)>,
    wanted: Option<PathBuf>,
    shown: Option<Shown>,
    before: Option<Shown>, // fades out under the new one
    since: f64,
}

/// Extract `BeatmapSetID:` from a `.osu` file's text when present and positive.
fn beatmap_set_id(chart: &str) -> Option<i64> {
    chart
        .lines()
        .find_map(|l| l.trim().strip_prefix("BeatmapSetID:"))
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|&id| id > 0)
}

/// Fallback for freshly downloaded maps not yet written into `osu!.db`:
/// locates the beatmap folder in `osu!stable\Songs` by `BeatmapSetID:` prefix,
/// or by a specific background filename when `set_id` is absent.
fn find_in_stable_songs(set_id: Option<i64>, named_bg: Option<&str>) -> Option<PathBuf> {
    let songs = paths::stable_data().join("Songs");
    let entries = std::fs::read_dir(paths::long_path(&songs)).ok()?;
    let prefix = set_id.map(|id| format!("{id} "));
    let prefix_exact = set_id.map(|id| id.to_string());
    let mut name_hit = None;

    for entry in entries.filter_map(Result::ok) {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let folder = entry.file_name().to_string_lossy().into_owned();
        let id_match = prefix.as_deref().is_some_and(|p| folder.starts_with(p))
            || prefix_exact.as_deref().is_some_and(|p| folder == p);
        if id_match {
            if let Some(bg) = named_bg {
                if let Some(p) = resolve_beside(&dir, bg) {
                    return Some(p);
                }
            }
            if let Some(p) = fallback_image_in_dir(&dir) {
                return Some(p);
            }
        }
        if name_hit.is_none() {
            if let Some(bg) = named_bg {
                let lower = bg.to_ascii_lowercase();
                let generic = matches!(lower.as_str(), "bg.jpg" | "bg.jpeg" | "bg.png" | "background.jpg" | "background.jpeg" | "background.png");
                if !generic {
                    if let Some(p) = resolve_beside(&dir, bg) {
                        name_hit = Some(p);
                    }
                }
            }
        }
    }
    name_hit
}

impl Backdrop {
    pub fn new(mail: Mail) -> Self {
        let (tx, rx) = channel::<(PathBuf, Option<String>)>();
        std::thread::Builder::new().name("backdrop".into()).spawn(move || {
            while let Ok(mut req) = rx.recv() {
                while let Ok(newer) = rx.try_recv() {
                    req = newer;
                }
                let (chart, md5) = req;
                let sha = chart.file_name().and_then(|s| s.to_str()).filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
                let found = {
                    let mut guard = shared_indices().lock().unwrap_or_else(|e| e.into_inner());
                    let (index, stable) = &mut *guard;
                    // 1) Try beside the chart directly (stable Songs path) or lazer client.realm
                    let mut found = find(&chart, index);
                    // 2) For OsuLens's content-addressed stable blob store, resolve the real Songs folder via osu!.db + md5
                    if found.is_none() {
                        if let Some(m) = md5.as_deref() {
                            if let Some(real_osu) = stable.chart_path(m) {
                                found = find(&real_osu, index);
                            }
                        }
                    }
                    // 3) Also try find_pick with (sha, md5)
                    if found.is_none() {
                        found = find_pick(sha, md5.as_deref(), index, stable);
                    }
                    // 4) Fallback for freshly downloaded web maps not yet flushed into osu!.db
                    if found.is_none() {
                        let raw = std::fs::read(&chart).or_else(|_| std::fs::read(paths::long_path(&chart))).ok();
                        if let Some(text) = raw.as_deref().map(String::from_utf8_lossy) {
                            let set_id = beatmap_set_id(&text);
                            let bg = named(&text);
                            found = find_in_stable_songs(set_id, bg.as_deref());
                        }
                    }
                    found
                };
                let images = found
                    .as_ref()
                    .and_then(|p| std::fs::read(p).or_else(|_| std::fs::read(paths::long_path(p))).ok())
                    .and_then(|d| decode(&d));
                mail.send(Msg::Backdrop(chart, images.map(Box::new)));
            }
        }).expect("a thread");
        Backdrop { tx, wanted: None, shown: None, before: None, since: 0. }
    }

    /// The selected chart changed (optional `md5` lets OsuLens's stable blob store resolve the real Songs folder).
    pub fn want_with_md5(&mut self, chart: &Path, md5: Option<String>) {
        if self.wanted.as_deref() != Some(chart) {
            self.wanted = Some(chart.to_path_buf());
            let _ = self.tx.send((chart.to_path_buf(), md5));
        }
    }

    /// The selected chart changed.
    #[allow(dead_code)]
    pub fn want(&mut self, chart: &Path) {
        self.want_with_md5(chart, None);
    }

    pub fn arrived(&mut self, ctx: &egui::Context, chart: PathBuf, images: Option<Box<Images>>) {
        if self.wanted.as_ref() != Some(&chart) {
            return;
        }
        self.before = self.shown.take();
        self.shown = images.map(|i| {
            (
                ctx.load_texture("backdrop", i.light, TextureOptions::LINEAR),
                ctx.load_texture("backdrop-card", i.card, TextureOptions::LINEAR),
                std::sync::Arc::new(i.lum),
            )
        });
        self.since = ctx.input(|i| i.time);
    }

    /// The currently loaded sharp card background texture for the selected map, if any.
    pub fn current_texture(&self) -> Option<&TextureHandle> {
        self.shown.as_ref().map(|(_, card, _)| card)
    }

    /// The image's layers, oldest first, each with its opacity; repaints only while one fades.
    pub fn layers(&mut self, ctx: &egui::Context) -> Vec<crate::theme::Layer> {
        let fade = ((ctx.input(|i| i.time) - self.since) / FADE).clamp(0., 1.) as f32;
        if fade < 1. {
            ctx.request_repaint();
        } else {
            self.before = None;
        }
        let layer = |t: &Shown, fade| crate::theme::Layer { window: t.0.id(), size: t.0.size_vec2(), lum: t.2.clone(), fade };
        let old = self.before.as_ref().map(|t| layer(t, if self.shown.is_some() { 1. } else { 1. - fade }));
        old.into_iter().chain(self.shown.as_ref().map(|s| layer(s, fade))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chart_names_its_background_and_a_video_line_is_not_one() {
        let chart = "[General]\nAudioFilename: a.mp3\n[Events]\n//Background and Video events\nVideo,0,\"v.mp4\"\n0,0,\"sub\\bg image.jpg\",0,0\n[TimingPoints]\n0,0,\"no.png\"\n";
        assert_eq!(named(chart).as_deref(), Some("sub/bg image.jpg"));
        assert_eq!(named("[Events]\n2,100,200\n[HitObjects]\n"), None);
    }

    #[test]
    fn a_file_that_is_no_image_gives_none_and_an_image_gives_both_sizes() {
        assert!(decode(b"not an image").is_none());
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(1280, 720, image::Rgba([200, 100, 50, 255]))).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let i = decode(&png).unwrap();
        assert_eq!((i.light.size, i.lum.len()), ([320, 180], GRID * GRID));
        assert!(i.lum.iter().all(|l| (l - 0.46).abs() < 0.02), "its brightness everywhere: {:?}", &i.lum[..3]);
    }
}

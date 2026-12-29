//! The main window: glanceable difficulty of the selected map, kept small as an OBS source.
use crate::app::{open_external, App};
use crate::fmt::{self, bold, plain, small};
use crate::theme::{self, px, ACCENT, DIM, TEXT};
use crate::viewer::Analysis;
use eframe::egui::{self, epaint::{text::{LayoutJob, TextFormat, TextWrapping}, Mesh, Vertex, WHITE_UV}, Align, Color32, FontId, Layout, RichText, Sense, Shape, Stroke, TextStyle, Ui, Vec2};
use ms_model::skills;
use ms_rec::catalog::SUPPORTED_KEYS;
use ms_rec::stats::Page;
use ms_rec::worker::Task;
use std::sync::Arc;
use std::time::Instant;

const BAR_FULL: f32 = 10.; // fixed scale for the skill bars: comparable across maps
const BAR_ROW: f32 = 18.;
const BAR_LABEL: f32 = 96.;  // the longest skill name
const BAR_VALUE: f32 = 40.;  // "10.00" and its gap
const CARD_GAP: f32 = 5.; // between the window's cards
const CARD_PAD: f32 = 14.; // a card's own margins and outline, top and bottom
const DAN_CARD_H: f32 = 304.; // initial unscaled height estimate before first measurement
const HEAD: f32 = 52.; // three lines of skills, or the rating badge
const BARS_TIP: &str = "Each skill is the rating of the sections that show it, on the same scale as the overall number: a section can count toward several skills (Stream and Technical, Chordstream and Bracket); overall charges its work once. Bars: fixed 0–10, comparable across maps. Stamina is the hardest 4 minutes, a shorter map counted with rest.";

/// Rows for the skills after the first: past 3 they wrap once, and the head grows by that line.
fn rows_for(skills: usize) -> usize {
    if skills > 3 { 2 } else { 1 }
}

fn head_height(skills: usize) -> f32 {
    px(HEAD) + (rows_for(skills) - 1) as f32 * theme::body()
}

/// The area under a curve, fading out downwards, with the curve drawn on top.
fn strip(rect: egui::Rect, points: &[(f32, f32)], color: Color32) -> Shape {
    let mut m = Mesh::default();
    for (i, &(x, y)) in points.iter().enumerate() {
        // as strong at a peak as at a valley's own height: the fade follows the card, not the curve
        let at = |y: f32| color.gamma_multiply(0.08 + 0.5 * ((rect.bottom() - y) / rect.height().max(1.)).clamp(0., 1.));
        m.vertices.push(Vertex { pos: egui::pos2(x, y), uv: WHITE_UV, color: at(y) });
        m.vertices.push(Vertex { pos: egui::pos2(x, rect.bottom()), uv: WHITE_UV, color: at(rect.bottom()) });
        if i > 0 {
            let n = (2 * i) as u32;
            m.indices.extend([n - 2, n - 1, n, n - 1, n + 1, n]);
        }
    }
    let line = Shape::line(points.iter().map(|&(x, y)| egui::pos2(x, y)).collect(), Stroke::new(px(1.5), color));
    Shape::Vec(vec![Shape::mesh(m), line])
}

/// 0–1 per skill, for type size and opacity: shrinks with distance from the top rating, and each entry is a step smaller
/// than the one before even at nearly the same rating, so the second row fits (user 2026-11-02).
pub fn skill_sizes(ratings: &[f64]) -> Vec<f32> {
    let first = ratings.first().copied().unwrap_or(1.);
    let mut sizes: Vec<f32> = Vec::new();
    for r in ratings {
        let f = ((r / first - 0.3) / 0.7).min(1.) as f32;
        sizes.push(sizes.last().map_or(f, |prev| f.min(prev - 0.25)).max(0.));
    }
    sizes
}

fn shown_bars(a: &Analysis) -> impl Iterator<Item = &(String, String, f64)> {
    a.bars.iter().filter(|b| b.2 >= 0.05)
}

/// Your Stats level on the Skills family holding this calculator skill: its subskill when measured, else the family.
fn your_skill(page: &Page, keys: i64, sk: &str) -> Option<f64> {
    let mut out = None;
    for n in skills::dimensions(keys) {
        if n.members.contains(&sk) {
            if let Some(v) = page.groups.get(&n.key).and_then(|g| g.value) {
                if out.is_none() || n.key.contains('/') {
                    out = Some(v);
                }
            }
        }
    }
    out
}

/// A chart's rating against yours, both in fitted units, read on the shown (osu!) scale.
fn versus(keys: i64, v: f64, you: Option<f64>) -> String {
    let st = |x| ms_rec::shown::stars(keys, x);
    you.map_or(String::new(), |y| format!(" · you {:.1} ({:+.1})", st(y), st(v) - st(y)))
}

/// Song time at this rate.
fn at_rate(chart_ms: f64, rate: f64) -> String {
    fmt::clock(chart_ms / 1000. / rate)
}

/// Map Dan-Overlay's quintile sublevels to mania-tracker.com's compact superscript marks.
fn sublevel_mark(sub: &str) -> &'static str {
    match sub {
        "Low" => "--",
        "Mid-Low" => "-",
        "Mid" => "",
        "Mid-High" => "+",
        "High" => "++",
        _ => "",
    }
}

/// "Artist - Title [Version]": what osu!'s song search finds.
pub fn search_text(a: &Analysis) -> String {
    format!("{} - {} [{}]", a.artist, a.title, a.version)
}

/// Hardest 10-second sliding crux window (real time at current rate) mapped to screen X coordinates.
pub(crate) fn crux_window(pts: &[f64], span: Option<(f64, f64)>, rate: f64, rect: egui::Rect) -> Option<(f32, f32, f64, f64)> {
    let (t0, t1) = span?;
    let span_ms = (t1 - t0).max(1.0);
    let win_ms = 10_000.0 * rate;
    if span_ms <= win_ms * 1.2 || pts.len() < 4 {
        return None;
    }
    let win_pts = ((win_ms / span_ms) * pts.len() as f64).round().max(1.0) as usize;
    if win_pts >= pts.len() {
        return None;
    }
    let mut sum: f64 = pts[..win_pts].iter().sum();
    let mut best = (0usize, sum);
    for i in 1..=(pts.len() - win_pts) {
        sum += pts[i + win_pts - 1] - pts[i - 1];
        if sum > best.1 {
            best = (i, sum);
        }
    }
    let n = (pts.len() - 1).max(1) as f32;
    let x0 = rect.left() + best.0 as f32 * rect.width() / n;
    let x1 = rect.left() + (best.0 + win_pts - 1) as f32 * rect.width() / n;
    let t_start = t0 + span_ms * (best.0 as f64 / n as f64);
    let t_end = t0 + span_ms * ((best.0 + win_pts - 1) as f64 / n as f64);
    Some((x0, x1, t_start, t_end))
}

impl App {
    /// Shared Auto / std / mania toggle button used in both the main window and the Playlist window.
    pub(crate) fn mode_filter_button(&mut self, ui: &mut Ui) {
        use crate::app::GameModeFilter;
        let (label, tip) = match self.game_mode_filter {
            GameModeFilter::Auto => ("Auto", "Mode: Auto-switch between osu!standard and osu!mania. Click to lock osu!standard."),
            GameModeFilter::Standard => ("std", "Mode: Locked to osu!standard. Click to lock osu!mania."),
            GameModeFilter::Mania => ("mania", "Mode: Locked to osu!mania. Click to return to Auto-switch."),
        };
        if ui.add(theme::Btn::new(label).selected(self.game_mode_filter != GameModeFilter::Auto)).on_hover_text(tip).clicked() {
            self.game_mode_filter = match self.game_mode_filter {
                GameModeFilter::Auto => GameModeFilter::Standard,
                GameModeFilter::Standard => GameModeFilter::Mania,
                GameModeFilter::Mania => GameModeFilter::Auto,
            };
        }
    }
    /// Hover: a crosshair with the song time and the local difficulty; ticks at the tech passages and the peak, named
    /// when the pointer is on them.
    fn timeline(&mut self, ui: &mut Ui, a: &Arc<Analysis>, height: f32) {
        let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
        if a.timeline.is_empty() {
            return;
        }
        let step = (a.timeline.len() / (rect.width() as usize).max(1)).max(1); // one point per pixel at most
        let pts: Vec<f64> = a.timeline.chunks(step).map(|c| c.iter().copied().fold(f64::MIN, f64::max)).collect();
        let top = (pts.iter().copied().fold(0., f64::max) * 1.05).max(1e-9); // own peak: no dead band under the text
        let n = (pts.len() - 1).max(1) as f32;
        let points: Vec<(f32, f32)> = pts.iter().enumerate().map(|(i, v)| (rect.left() + i as f32 * rect.width() / n, rect.bottom() - rect.height() * (*v / top) as f32)).collect();
        let p = ui.painter_at(rect.expand(px(4.))); // room for the marker's dot on a peak
        // Highlight the hardest 10-second crux window (real time at current rate).
        let crux_range = crux_window(&pts, a.span, a.rate, rect);
        if let Some((x0, x1, _, _)) = crux_range {
            let band = egui::Rect::from_min_max(egui::pos2(x0, rect.top()), egui::pos2(x1, rect.bottom()));
            p.rect_filled(band, 0., Color32::from_rgb(0xf6, 0xc4, 0x53).gamma_multiply(0.10));
            p.hline(x0..=x1, rect.top(), Stroke::new(px(1.5), Color32::from_rgb(0xf6, 0xc4, 0x53).gamma_multiply(0.55)));
        }
        p.add(strip(rect, &points, theme::PURPLE));
        let draw_overlay = |curve: &[f32], color: Color32| {
            if curve.len() >= 2 {
                let last = (curve.len() - 1) as f32;
                let pts: Vec<egui::Pos2> = curve
                    .iter()
                    .enumerate()
                    .map(|(i, &v)| {
                        egui::pos2(
                            rect.left() + i as f32 * rect.width() / last,
                            rect.bottom() - rect.height() * v.clamp(0.0, 1.0),
                        )
                    })
                    .collect();
                p.add(Shape::line(pts, Stroke::new(px(1.2), color)));
            }
        };
        if self.show_ln_layer {
            draw_overlay(&a.ln_curve, Color32::from_rgb(0xf6, 0xc4, 0x53).gamma_multiply(0.85));
        }
        if self.show_jack_layer {
            draw_overlay(&a.jack_curve, Color32::from_rgb(0xff, 0x7b, 0x72).gamma_multiply(0.85));
        }
        response.context_menu(|ui| {
            ui.checkbox(&mut self.show_ln_layer, "LN density layer");
            ui.checkbox(&mut self.show_jack_layer, "Jack density layer");
        });
        if let (Some(live), Some((t0, t1))) = (self.live, a.span) {
            let f = (((live - t0) / (t1 - t0).max(1.)) as f32).clamp(0., 1.);
            let x = rect.left() + rect.width() * f;
            let mut done: Vec<(f32, f32)> = points.iter().copied().take_while(|q| q.0 <= x).collect();
            if let (Some(last), Some(next)) = (done.last().copied(), points.get(done.len())) {
                let t = (x - last.0) / (next.0 - last.0).max(1e-3);
                done.push((x, last.1 + (next.1 - last.1) * t));
            }
            p.add(strip(rect, &done, ACCENT));
            // where the play is: a line, and a dot riding the curve
            p.vline(x, rect.y_range(), Stroke::new(px(1.5), TEXT.gamma_multiply(0.85)));
            if let Some(&(_, y)) = done.last() {
                p.circle(egui::pos2(x, y), px(3.5), TEXT, Stroke::new(px(1.5), ACCENT));
            }
        }
        let Some(hover) = response.hover_pos() else { return };
        // x ↔ chart time over the notes' span, as the live marker.
        let ms_at = |x: f32| a.span.map(|(t0, t1)| t0 + (t1 - t0) * ((x - rect.left()) / rect.width()).clamp(0., 1.) as f64);
        let x_at = |ms: f64| a.span.map(|(t0, t1)| rect.left() + rect.width() * (((ms - t0) / (t1 - t0).max(1.)) as f32).clamp(0., 1.));
        let time = |x: f32| ms_at(x).map_or(String::new(), |ms| format!("{} · ", at_rate(ms, a.rate)));
        let mut marks: Vec<(f32, String)> = a.tech.iter().filter_map(|w| {
            let why = if w.why.is_empty() { String::new() } else { format!("\n{}", w.why) };
            Some((x_at(w.t * 1000.)?, format!("Tech passage · {} · pattern {:.0}% / rhythm {:.0}%{why}", at_rate(w.t * 1000., a.rate), 100. * w.pattern, 100. * w.rhythm)))
        }).collect();
        let peak = (0..pts.len()).max_by(|&i, &j| pts[i].total_cmp(&pts[j])).unwrap_or(0);
        marks.push((points[peak].0, format!("Peak · {}difficulty {:.1}", time(points[peak].0), ms_rec::shown::stars(a.keys, pts[peak]))));
        for (x, _) in &marks {
            p.vline(*x, (rect.bottom() - 6.)..=rect.bottom(), Stroke::new(2., ACCENT));
        }
        p.vline(hover.x, rect.y_range(), Stroke::new(1., TEXT.gamma_multiply(0.5)));
        let text = match marks.into_iter().filter(|m| (m.0 - hover.x).abs() <= 4.).min_by(|a, b| (a.0 - hover.x).abs().total_cmp(&(b.0 - hover.x).abs())) {
            Some((_, name)) => name,
            None => {
                let i = (((hover.x - rect.left()) / rect.width()).clamp(0., 1.) * n).round() as usize;
                let mut base = format!("{}difficulty {:.1}", time(hover.x), ms_rec::shown::stars(a.keys, pts[i.min(pts.len() - 1)]));
                let frac = ((hover.x - rect.left()) / rect.width()).clamp(0., 1.);
                if self.show_ln_layer && !a.ln_curve.is_empty() {
                    let li = (frac * (a.ln_curve.len() - 1) as f32).round() as usize;
                    base.push_str(&format!(" · LN {:.0}%", a.ln_curve[li.min(a.ln_curve.len() - 1)] * 100.));
                }
                if self.show_jack_layer && !a.jack_curve.is_empty() {
                    let ji = (frac * (a.jack_curve.len() - 1) as f32).round() as usize;
                    base.push_str(&format!(" · Jack {:.0}%", a.jack_curve[ji.min(a.jack_curve.len() - 1)] * 100.));
                }
                if let Some((x0, x1, t_start, t_end)) = crux_range {
                    if hover.x >= x0 && hover.x <= x1 {
                        let choke = a.dan_report.as_ref().map_or(String::new(), |r| format!(" · choke {:.1} NPS", r.choke_10s_nps));
                        format!("{base}\nHardest 10s crux: {}–{}{choke}", at_rate(t_start, a.rate), at_rate(t_end, a.rate))
                    } else {
                        base
                    }
                } else {
                    base
                }
            }
        };
        response.on_hover_text_at_pointer(text);
    }

    /// One skill of the head: its rating against yours, what it is made of, its tech passages.
    fn skill_tip(&self, a: &Analysis, i: usize) -> String {
        let e = &a.entries[i];
        let you = self.you(a.keys).and_then(|p| e.parts.first().and_then(|s| your_skill(p, a.keys, s)));
        let mut lines = vec![format!("{} {:.1}{}", e.name, ms_rec::shown::stars(a.keys, e.rating), versus(a.keys, e.rating, you))];
        if e.parts.len() > 1 {
            lines.push(e.parts.iter().map(|p| a.names.iter().find(|n| n.0 == *p).map_or(p.as_str(), |n| n.1.as_str())).collect::<Vec<_>>().join(" + "));
        }
        if e.parts.iter().any(|p| p == "technical") && !a.tech.is_empty() {
            lines.push("Tech passages (song time):".into());
            lines.extend(a.tech.iter().map(|w| format!("  {}  pattern {:.0}% / rhythm {:.0}%{}", at_rate(w.t * 1000., a.rate), 100. * w.pattern, 100. * w.rhythm, if w.why.is_empty() { String::new() } else { format!(": {}", w.why) })));
        }
        lines.join("\n")
    }

    /// Badge, skills, NPS, all centred on one fixed height: the timeline below keeps its size from map to map, and the NPS
    /// never pushes the skill rows apart (user 2026-11-01: the gap under the top skill). Right-click: the map menu.
    fn head(&mut self, ui: &mut Ui, a: &Arc<Analysis>) {
        let d = self.s.display.clone();
        let (rect, area) = ui.allocate_exact_size(Vec2::new(ui.available_width(), head_height(d.skills)), Sense::click());
        area.context_menu(|ui| self.map_menu(ui, a));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)));
        if d.rating {
            let v = ms_calc::py::round_digits(ms_rec::shown::stars(a.keys, a.overall), 2);
            let (text, pill) = fmt::rating_colours(v);
            let you = self.you(a.keys).and_then(|p| Some((p.groups.get("overall")?.value?, p)));
            let versus = you.map_or(String::new(), |(y, _)| format!("\n{:+.1} vs your {}K {:.1}{}", v - ms_rec::shown::stars(a.keys, y), a.keys, ms_rec::shown::stars(a.keys, y), ms_rec::dans::ability(a.keys, y, "overall").map_or(String::new(), |d| format!(" · ≈ {d}"))));
            theme::gradient(&mut ui, &format!("{v:.2}"), theme::body() * 2.4, None, &text, Some(pill))
                .on_hover_text(format!("Overall difficulty: level a well-rounded player needs for controlled, accurate play. Provisional calibration: one decimal is already generous.{versus}"));
            ui.add_space(theme::px(4.));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let (true, Some(v)) = (d.nps, a.nps) {
                let peak = a.peak_nps.map_or(String::new(), |(n, at)| format!("\nDensest 2 s: {n:.1} NPS at {}", at_rate(at, a.rate)));
                theme::gradient(ui, &format!("{v:.1}"), theme::body() * 1.9, Some((" NPS", theme::body() * 0.9)), &fmt::nps_colours(v), None).on_hover_text(format!("Notes per second, first to last note, at this rate{peak}"));
            }
            let first = a.entries.first().map_or(1., |e| e.rating);
            let sizes = skill_sizes(&a.entries.iter().map(|e| e.rating).collect::<Vec<_>>());
            let format = |i: usize| {
                let (r, f) = (a.entries[i].rating / first, sizes[i]);
                let family = if r >= 0.85 && i < 2 { egui::FontFamily::Name("bold".into()) } else { egui::FontFamily::Proportional };
                TextFormat { font_id: FontId::new(theme::body() * (0.70 + 0.55 * f), family), color: TEXT.gamma_multiply(0.55 + 0.45 * f), ..TextFormat::default() }
            };
            // Names only, sized by rating: the overall is the card's one number, skill stars are in Details (user 2026-11-09).
            // A comma ends every skill but the row's last: without the old numbers, same-sized names ran together (user 2026-11-09).
            // A tag sits beside its name in the accent colour, Tech before it and Stamina after ("Tech Stream", "LN Release
            // Stamina", user 2026-11-12), never under the theme's theme::small() size ("the font on the modifier on the 3rd skill is way too small").
            let tagged = |i: usize| -> (String, String) {
                let t = &a.entries[i].tags;
                (t.iter().filter(|t| *t == "Tech").map(|t| format!("{t} ")).collect(), t.iter().filter(|t| *t != "Tech").map(|t| format!(" {t}")).collect())
            };
            let comma = |i: usize, end: usize| if i + 1 < end { "," } else { "" };
            let text = |i: usize, end: usize| { let (b, f) = tagged(i); format!("{b}{}{f}{}", a.entries[i].name, comma(i, end)) };
            let width = ui.available_width();
            let row = |range: std::ops::Range<usize>| {
                let mut j = LayoutJob::default();
                for i in range.clone() {
                    let f = format(i);
                    let small = TextFormat { font_id: FontId::new((f.font_id.size * 0.62).max(theme::small()), egui::FontFamily::Proportional), color: ACCENT, valign: Align::TOP, ..TextFormat::default() };
                    let (b, t) = tagged(i);
                    let gap = if i > range.start { px(8.) } else { 0. };
                    if !b.is_empty() {
                        j.append(&b, gap, small.clone());
                    }
                    j.append(&a.entries[i].name, if b.is_empty() { gap } else { 0. }, f.clone());
                    if !t.is_empty() {
                        j.append(&t, 0., small);
                    }
                    j.append(comma(i, range.end), 0., f);
                }
                j.wrap = TextWrapping::truncate_at_width(width);
                j
            };
            let n = a.entries.len();
            let top = (d.skills > 0).then(|| a.entries.first().map(|_| row(0..1))).flatten();
            let rest_range = n.min(1)..d.skills.min(n).max(n.min(1));
            let mut rest = row(rest_range.clone());
            rest.wrap.max_rows = rows_for(d.skills); // past 3 skills the second row wraps once
            rest.wrap.break_anywhere = false;
            let shown: Vec<String> = a.entries[..d.skills.min(n)].iter().flat_map(|e| e.parts.clone()).collect();
            let tags: Vec<String> = a.tags.iter().cloned().chain(ms_calc::card::also_line(&a.also, &shown)).collect();
            let tags = (!tags.is_empty()).then(|| tags.join(" · "));
            let lines = ui.fonts_mut(|f| {
                let mut h = top.clone().map_or(theme::body() * 1.2, |j| f.layout_job(j).size().y);
                h += f.layout_job(rest.clone()).size().y;
                h + tags.as_ref().map_or(0., |_| theme::body() * 1.2)
            });
            ui.allocate_ui_with_layout(ui.available_size(), Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                ui.add_space(((head_height(d.skills) - lines) / 2.).max(0.));
                match (top, a.entries.first()) {
                    (Some(job), Some(_)) => {
                        ui.label(job).on_hover_text(self.skill_tip(a, 0));
                    }
                    (None, Some(_)) => {} // Skills shown: 0
                    _ => { ui.label("too sparse to characterise"); }
                }
                // One galley for the row, each skill its own hover: the glyph under the pointer names it.
                let (pos, galley, r) = egui::Label::new(rest).layout_in_ui(ui);
                ui.painter().galley(pos, galley.clone(), TEXT);
                if let Some(h) = r.hover_pos() {
                    let at = galley.cursor_from_pos(h - pos).index.0;
                    let mut end = 0;
                    let hit = rest_range.clone().find(|&i| {
                        end += text(i, rest_range.end).chars().count();
                        at < end
                    });
                    if let Some(i) = hit {
                        r.on_hover_text_at_pointer(self.skill_tip(a, i));
                    }
                }
                if let Some(t) = tags {
                    theme::dim(ui, t);
                }
            });
        });
    }

    /// One row per skill the map has: zeros said nothing and pushed the footer off the window. A hovered row shows your
    /// level for that skill as a faint tick.
    fn details(&self, ui: &mut Ui, a: &Arc<Analysis>) {
        let rows: Vec<&(String, String, f64)> = shown_bars(a).collect();
        let (area, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), rows.len() as f32 * px(BAR_ROW)), Sense::hover());
        let p = ui.painter().clone();
        let font = egui::FontId::proportional(theme::body());
        let page = self.you(a.keys);
        for (i, (key, name, value)) in rows.into_iter().enumerate() {
            let row = egui::Rect::from_min_size(area.min + Vec2::new(0., i as f32 * px(BAR_ROW)), Vec2::new(area.width(), px(BAR_ROW)));
            let hover = ui.interact(row, ui.scope_id().with(("bar", i)), Sense::hover());
            p.text(row.left_center(), egui::Align2::LEFT_CENTER, name, font.clone(), theme::TEXT);
            p.text(row.right_center(), egui::Align2::RIGHT_CENTER, format!("{:.2}", ms_rec::shown::stars(a.keys, *value)), font.clone(), theme::TEXT);
            let track = egui::Rect::from_min_max(egui::pos2(row.left() + px(BAR_LABEL), row.center().y - px(3.)), egui::pos2(row.right() - px(BAR_VALUE), row.center().y + px(3.)));
            p.rect_filled(track, 3., theme::BUTTON);
            let mut fill = track;
            fill.set_width(track.width() * (*value as f32 / BAR_FULL).clamp(0., 1.));
            p.rect_filled(fill, 3., ACCENT);
            let you = page.and_then(|pg| your_skill(pg, a.keys, key));
            if let (true, Some(y)) = (hover.hovered(), you) {
                let x = track.left() + track.width() * (y as f32 / BAR_FULL).clamp(0., 1.);
                p.vline(x, (track.top() - 3.)..=(track.bottom() + 3.), Stroke::new(2., TEXT.gamma_multiply(0.6)));
            }
            hover.on_hover_text(format!("{name} {:.2}{}{}\n\n{BARS_TIP}", ms_rec::shown::stars(a.keys, *value), versus(a.keys, *value, you), if you.is_some() { " (the tick is you)" } else { "" }));
        }
    }

    /// The context line, each part with its own explanation.
    /// The chart's length at this rate, or what is left of it in play, with its tooltip.
    fn length(&self, a: &Analysis) -> Option<(String, String)> {
        let (t0, t1) = a.span?;
        let playing = self.live;
        let left = (t1 - playing.unwrap_or(t0).max(t0)).max(0.) / 1000. / a.rate;
        // no "left": the number going down says so (user 2026-11-22)
        Some((fmt::clock(left), if playing.is_some() { "Time left at this rate." } else { "First to last note at this rate." }.into()))
    }

    fn context_line(&self, ui: &mut Ui, a: &Arc<Analysis>) {
        let ln_share = a.ln_notes / a.notes.max(1) as f64;
        let dan = a.dan();
        let mut parts: Vec<(String, String)> = vec![(format!("{}K", a.keys), "Keymode".into())];
        if let Some(sr) = a.osu_stars {
            let sr_tip = match &a.dan_report {
                Some(r) => format!("osu! star rating: {sr:.2}★ · Sunny SR: {:.2}", r.sunny_sr),
                None => format!("osu! star rating: {sr:.2}★"),
            };
            parts.push((format!("{sr:.2}★"), sr_tip));
        }
        if let Some(d) = dan {
            parts.push((d, "The dan this map's difficulty matches. Every map reads on the tap dans, its holds counted in part; one whose holds make it about a quarter of a dan harder on the LN dans too; a 4K map with 10% of its notes in fast same-column runs reads on the Vibro dans too.".into()));
        }
        if let Some(l) = a.o2jam_shown().filter(|_| self.s.display.o2jam) {
            parts.push((format!("O2Jam Lv. {l:.0}"), format!("O2Jam level {l:.1} at this rate: our calc's ratings mapped onto O2Jam levels, fitted on 4,400 O2Jam charts, 2,600 osu! conversions of them and osu! maps named with their level (typically off by 5–6 levels). Shown on maps that read on the LN dans: O2Jam's charts are LN charts, so a rice map's level has nothing to read off.")));
        }
        // The rate and the mods are the pills beside the title (`mods`, user 2026-11-21); an unknown rate is not said
        // (user 2026-11-22: "remove x1.00 (osu rate unknown) text from the card").
        if a.mods.ends_with(crate::viewer::RANDOM_ESTIMATE) {
            parts.push(("≈ Random".into(), "Random is on and osu! hasn't dealt its shuffle yet: the difficulty and skills are the average over three shuffles.".into()));
        }
        // Chart length, or time left (real seconds at this rate) in play.
        // beside the graph when that shows (user 2026-11-22)
        if let Some(length) = self.length(a).filter(|_| !self.s.display.timeline) {
            parts.push(length);
        }
        // Long-note heads / all note heads: each LN counts once.
        parts.push((format!("LN {:.0}%", 100. * ln_share), format!("{:.0} long notes of {} notes", a.ln_notes, a.notes)));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.;
            for (i, (text, tip)) in parts.into_iter().enumerate() {
                if i > 0 {
                    theme::dim(ui, "  ·  ");
                }
                theme::dim(ui, text).on_hover_text(tip);
            }
            if let Some(r) = &a.dan_report {
                let reform_tint = Color32::from_rgb(0x7c, 0xb8, 0xff);
                let ln_tint = Color32::from_rgb(0xf6, 0xc4, 0x53);
                if let Some(e) = &r.reform_isor {
                    theme::dim(ui, "  ·  ");
                    let short = e.short.trim_end_matches(|c: char| c.is_ascii_alphabetic());
                    let badge_txt = if short.is_empty() { e.short.as_str() } else { short };
                    let mark = sublevel_mark(&e.sublevel);
                    let tip = format!("Reform (ISOR): {} · {} (DP {:.2}, {} ruler)", e.label, e.sublevel, e.dp, e.ruler_used);
                    crate::dan_icons::badge_with_mark(ui, Some(&format!("reform:{}", e.short)), badge_txt, mark, reform_tint, px(24.))
                        .on_hover_text(tip);
                }
                if let Some(e) = &r.ln_course {
                    if r.ln_route == "ln" || ln_share >= 0.15 {
                        theme::dim(ui, "  ");
                        let tip = format!("LN Course: {} ({}, DP {:.2})", e.label, e.ln_family_label, e.dp);
                        crate::dan_icons::badge(ui, Some(&format!("ln:{}", e.stage_key)), &e.short, ln_tint, px(24.))
                            .on_hover_text(tip);
                    }
                }
            }
        });
    }

    /// Right-click on the title or the head.
    fn map_menu(&mut self, ui: &mut Ui, a: &Analysis) {
        if ui.button("Copy “Artist - Title [Version]”").clicked() {
            self.copy(search_text(a));
            ui.close();
        }
        // lazer keeps files by hash (files/0/04/…): its folder is no map's set, so stable only (user 2026-11-21)
        if self.units.client.starts_with("stable") && ui.button("Open folder").on_hover_text("The map's set folder in Songs").clicked() {
            if let Some(dir) = a.path.parent() {
                open_external(&dir.to_string_lossy());
            }
            ui.close();
        }
        if ui.add_enabled(a.bid.is_some(), egui::Button::new("Open beatmap page")).on_hover_text(crate::app::BEATMAP_PAGE_TIP).clicked() {
            ms_rec::navigation::open_beatmap_page(a.bid.unwrap_or(0), &self.units.client);
            ui.close();
        }
        ui.menu_button("Convert to", |ui| {
            for k in SUPPORTED_KEYS.filter(|k| *k != a.keys) {
                if ui.button(format!("{k}K")).on_hover_text("Adds it to osu! as its own difficulty, without the playlist").clicked() {
                    self.q.put(Task::ConvertSelected { path: a.path.clone(), keys: k });
                    ui.close();
                }
            }
        });
    }

    /// The rate and the mods that are on, as lazer's song select lists them: right-aligned pills, in lazer's order
    /// (the rate first from the left).
    /// Every mod that is on in osu!, as lazer lists them (user 2026-11-22: "show all mods just like lazer").
    pub(crate) fn mod_pills(&self, ui: &mut Ui) {
        let Some(list) = &self.obs.mods else { return };
        let changes = "The difficulty, the skills and the dan are those of the chart as it is played with it.";
        let mods: Vec<theme::ModShown> = list.iter().filter_map(|m| {
            let acronym = m.get("acronym").or(Some(m)).and_then(|a| a.as_str())?.to_uppercase();
            let setting = |k: &str| m.get("settings").and_then(|s| s.get(k)).and_then(serde_json::Value::as_f64);
            // lazer's `ExtendedIconInformation`: a rate that is not the mod's own, Difficulty Adjust's accuracy
            let (more, tip) = match acronym.as_str() {
                "DT" | "NC" | "HT" | "DC" => {
                    let own = if matches!(acronym.as_str(), "DT" | "NC") { 1.5 } else { 0.75 };
                    (setting("speed_change").filter(|r| (r - own).abs() > 1e-6).map(|r| format!("{r:.2}x")), "The rate everything here is shown at.")
                }
                "DA" => (setting("overall_difficulty").map(|od| format!("OD {od:.1}")), changes),
                "IN" | "HO" | "CS" | "NR" | "RD" | "WU" | "WD" | "HR" | "EZ" => (None, changes),
                _ => (None, ""),
            };
            // osu! lists only the settings that are not the mod's own
            let custom = more.is_some() || m.get("settings").and_then(|s| s.as_object()).is_some_and(|s| !s.is_empty() && acronym != "DT" && acronym != "NC" && acronym != "HT" && acronym != "DC" || s.keys().any(|k| k != "speed_change"));
            Some((acronym, more, tip.to_string(), custom))
        }).collect();
        if !mods.is_empty() {
            theme::mod_row(ui, &mods);
        }
    }

    /// The map's card: title and difficulty name left, the mods top right.
    fn title_card(&mut self, ui: &mut Ui, a: &Arc<Analysis>) {
        let d = self.s.display.clone();
        if !(d.title || d.version || d.info) {
            return;
        }
        let bg = self.backdrop.current_texture().cloned();
        theme::card_with_bg(ui, theme::card_frame(theme::CARD), bg.as_ref(), |ui| {
            ui.spacing_mut().item_spacing.y = px(3.);
            ui.set_width(ui.available_width());
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                let full = ui.available_width();
                self.mod_pills(ui);
                let pills = ui.min_rect().bottom();
                ui.with_layout(Layout::top_down(Align::Min), |ui| self.title(ui, a, full, pills));
            });
            if d.info {
                self.context_line(ui, a);
            }
        });
    }

    /// `full` = the card's width, `pills` = the bottom of the mod pills right of the title.
    fn title(&mut self, ui: &mut Ui, a: &Arc<Analysis>, full: f32, pills: f32) {
        let d = self.s.display.clone();
        let mut lines = Vec::new();
        if d.title {
            let job = theme::title_job(if a.title.is_empty() { "?" } else { &a.title }, &a.artist, ui.available_width());
            lines.push(ui.add(egui::Label::new(job).sense(Sense::click())));
        }
        if d.version {
            // One row, never two: under the mod pills it has the card's whole width, and past that it ends in … (user
            // 2026-11-22: "Trixta" wrapped to a row of its own beside the free space under the pill).
            // (a quarter line of overlap is the row's own headroom: the pill is a little taller than the title row)
            let width = if ui.cursor().top() + theme::body() * 0.25 >= pills { full } else { ui.available_width() };
            let label = egui::Label::new(RichText::new(format!("[{}]  {}", a.version, a.creator)).color(DIM)).truncate().sense(Sense::click());
            lines.push(ui.allocate_ui(Vec2::new(width, 0.), |ui| ui.add(label)).inner);
        }
        for r in lines {
            let r = r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Click: copy “Artist - Title [Version]” for osu!'s search. Right-click: more.");
            if r.clicked() {
                self.copy(search_text(a));
            }
            r.context_menu(|ui| self.map_menu(ui, a));
        }
    }

    /// The selected map's prediction, or why there is none yet. Under 50 own plays it is mostly the population's guess, so
    /// none is shown (user 2026-11-02 kept that gate).
    fn prediction(&self, ui: &mut Ui) {
        if !self.s.display.prediction {
            return;
        }
        if let Some(c) = self.card.as_ref().filter(|c| c.sure) {
            let (line, tip) = fmt::prediction_line(c, self.card_is_pp(), &self.units);
            // the pick shown here, offered under the target: why
            let learning = self.views[self.mode()].target.as_ref().filter(|p| ms_rec::navigation::same_map(p, None, Some(&c.md5), c.bid)).and_then(|p| fmt::learning_note(p));
            theme::line(ui, &line, 1).on_hover_text(learning.map_or(tip.clone(), |l| format!("{tip}\n{l}")));
        } else if let (None, Some(note)) = (&self.card, &self.card_note) {
            theme::dim_small(ui, note);
        }
    }

    /// The saved shape is 100 %: the tighter side sets the scale, so nothing is ever cut (user 2026-11-22). The
    /// details' rows are not part of the shape: they come on top of it.
    pub fn main_scale(&self, window: Vec2) -> f32 {
        let (w, h) = crate::settings::MAIN;
        let extra_base = if self.extra_scale > 0. { self.extra / self.extra_scale } else { 0. };
        theme::fit((window.x / w).min(window.y / (h + extra_base)))
    }

    pub fn main_ui(&mut self, ui: &mut Ui) {
        if !ui.ctx().egui_wants_keyboard_input() {
            let kb = &self.s.keys_bind;
            let (k_down, k_up, k_reset, k_det, k_pl, k_mini) = (
                kb.key("rate_down"),
                kb.key("rate_up"),
                kb.key("rate_reset"),
                kb.key("toggle_details"),
                kb.key("toggle_playlist"),
                kb.key("toggle_mini"),
            );
            let (down, up, reset, det, pl, mini) = ui.input(|i| {
                let p = |opt: Option<egui::Key>| opt.is_some_and(|key| i.key_pressed(key));
                (p(k_down), p(k_up), p(k_reset), p(k_det), p(k_pl), p(k_mini))
            });
            if down || up || reset {
                let base = self.preview_rate.unwrap_or_else(|| self.obs.rate.filter(|r| *r != 0.).unwrap_or(1.));
                let next = if reset {
                    None
                } else if down {
                    Some((((base - 0.05) * 20.).round() / 20.).clamp(0.50, 2.00))
                } else {
                    Some((((base + 0.05) * 20.).round() / 20.).clamp(0.50, 2.00))
                };
                if next != self.preview_rate {
                    self.preview_rate = next;
                    self.refresh();
                }
            }
            if det {
                self.toggle_details(ui.ctx());
            }
            if pl {
                self.s.recs_open = !self.s.recs_open;
                self.request_save();
            }
            if mini {
                self.s.mini_open = !self.s.mini_open;
                self.request_save();
            }
        }
        ui.spacing_mut().item_spacing.y = px(2.);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = px(3.);
            ui.spacing_mut().item_spacing.y = px(3.);
            ui.spacing_mut().button_padding.x = px(5.);
            if ui.add(theme::Btn::new("☰ Playlist").selected(self.s.recs_open)).on_hover_text("Show or hide the playlist window (Next, Skip, Tracking, PP/NPS/Skills lists)").clicked() {
                self.s.recs_open = !self.s.recs_open;
                self.request_save();
            }
            if ui.add(theme::Btn::new("Mini").selected(self.s.mini_open)).on_hover_text("Show or hide the compact Mini HUD (big MSD, Reform ISOR dan, length, LN %, live PP)").clicked() {
                self.s.mini_open = !self.s.mini_open;
                self.request_save();
            }
            // Next to Playlist, not beside the NPS where it read as part of it (user 2026-11-02).
            if ui.add(theme::Btn::new(if self.s.details { "▴ Details" } else { "▾ Details" }).selected(self.s.details)).on_hover_text("Skill details: one bar per skill the map has").clicked() {
                self.toggle_details(ui.ctx());
            }
            // Beside Details, by name (user 2026-11-21: "get rid of the '...' button and add a \"Settings\" button").
            if ui.add(theme::Btn::new("Settings").selected(self.open.menu)).on_hover_text("Settings and website maps").clicked() {
                self.open.menu = !self.open.menu;
            }
            // Manual gamemode toggle (Auto / std / mania).
            self.mode_filter_button(ui);
            // Quick rate preview selector for scouting target dans without changing osu! mods.
            let rate_label = match self.preview_rate {
                Some(r) => format!("{r:.2}x*"),
                None => "Rate".to_string(),
            };
            let mut next_rate: Option<Option<f64>> = None;
            let cur_dp_rate = self.analysis().and_then(|a| {
                a.dan_report
                    .as_ref()
                    .and_then(|r| r.reform_isor.as_ref().or(r.reform_legacy.as_ref()))
                    .map(|e| (e.dp, a.rate))
            });
            let ladder_base = self.analysis().filter(|a| a.std_report.is_none()).map(|a| {
                let pred_acc = self.card.as_ref().filter(|c| c.sure).map(|c| c.acc_mid);
                (a.rate, pred_acc)
            });
            egui::ComboBox::from_id_salt("rate_preview")
                .selected_text(RichText::new(&rate_label).color(if self.preview_rate.is_some() { ACCENT } else { TEXT }))
                .width(px(62.))
                .show_ui(ui, |ui| {
                    if ui.selectable_label(self.preview_rate.is_none(), "Live (osu!)").clicked() {
                        next_rate = Some(None);
                    }
                    if let Some((cur_rate, pred_acc)) = ladder_base {
                        ui.separator();
                        theme::dim_small(ui, "Rate Ladder (Comfort → Push)");
                        let snap = |r: f64| ((r * 20.0).round() / 20.0).clamp(0.50, 2.00);
                        let steps: [(&str, f64, &str); 3] = if let Some(acc) = pred_acc {
                            let cur_miss = (1.0 - acc).clamp(0.005, 0.30);
                            let rate_for = |goal: f64| {
                                let ratio = ((1.0 - goal) / cur_miss).clamp(0.15, 6.0);
                                snap(cur_rate * ratio.powf(1.0 / 4.5))
                            };
                            [
                                ("Comfort (~97.5%)", rate_for(0.975), "Learn pattern & timing cleanly before speeding up."),
                                ("Target (~96.0%)", rate_for(0.960), "Balanced improvement rate; step up +0.05× once you clear ≥96%."),
                                ("Push (~93.5%)", rate_for(0.935), "Speed & stamina push rate slightly above comfort."),
                            ]
                        } else {
                            [
                                ("Comfort (-0.10×)", snap(cur_rate - 0.10), "Slower rate to learn pattern reading cleanly."),
                                ("Current", snap(cur_rate), "Current selected rate."),
                                ("Push (+0.05×)", snap(cur_rate + 0.05), "Step up +0.05× once comfortable."),
                            ]
                        };
                        for (lbl, r, tip) in steps {
                            let active = self.preview_rate.is_some_and(|p| (p - r).abs() < 1e-4);
                            if ui
                                .selectable_label(active, format!("{lbl}  →  {r:.2}x"))
                                .on_hover_text(tip)
                                .clicked()
                            {
                                next_rate = Some(Some(r));
                            }
                        }
                    }
                    ui.separator();
                    for &r in &[0.75, 0.80, 0.85, 0.90, 0.95, 1.00, 1.05, 1.10, 1.15, 1.20, 1.25, 1.30, 1.40, 1.50] {
                        let active = self.preview_rate.is_some_and(|p| (p - r).abs() < 1e-4);
                        if ui.selectable_label(active, format!("{r:.2}x")).clicked() {
                            next_rate = Some(Some(r));
                        }
                    }
                    if let Some((cur_dp, cur_rate)) = cur_dp_rate {
                        ui.separator();
                        theme::dim_small(ui, "Target Reform Dan");
                        // Approximate DP-per-log-rate slope (~13.5 DP per e-fold of rate).
                        let cur_idx = ((cur_dp as isize) - 1).clamp(0, (ms_dan::estimators::DAN_ORDER.len() - 1) as isize);
                        for delta in -3isize..=3isize {
                            if delta == 0 {
                                continue;
                            }
                            let tidx = cur_idx + delta;
                            if tidx < 0 || tidx >= ms_dan::estimators::DAN_ORDER.len() as isize {
                                continue;
                            }
                            let target_dp = (tidx as f64) + 1.5; // middle of target tier
                            let est_rate = (cur_rate * ((target_dp - cur_dp) / 13.5).exp()).clamp(0.50, 2.00);
                            let snapped = ((est_rate * 20.0).round() / 20.0).clamp(0.50, 2.00);
                            let name = ms_dan::estimators::DAN_ORDER[tidx as usize];
                            if ui
                                .button(format!("{name}  →  ~{snapped:.2}x"))
                                .on_hover_text(format!("Estimated rate to land near {name} (mid). Clicking previews {snapped:.2}x so the full estimators verify it."))
                                .clicked()
                            {
                                next_rate = Some(Some(snapped));
                            }
                        }
                    }
                })
                .response
                .on_hover_text("Preview this chart's ratings and dan estimates at another rate without changing mods in osu!.");
            if let Some(nr) = next_rate {
                if self.preview_rate != nr {
                    self.preview_rate = nr;
                    self.refresh();
                }
            }
            // One-click shortcuts for the selected map (folder on stable, beatmap page on web).
            if let Some(a) = self.analysis().cloned() {
                if self.units.client.starts_with("stable") {
                    if ui.add(theme::Btn::new("Dir")).on_hover_text("Open the map's set folder in Songs").clicked() {
                        if let Some(dir) = a.path.parent() {
                            open_external(&dir.to_string_lossy());
                        }
                    }
                }
                if let Some(bid) = a.bid {
                    if ui.add(theme::Btn::new("Web")).on_hover_text(crate::app::BEATMAP_PAGE_TIP).clicked() {
                        ms_rec::navigation::open_beatmap_page(bid, &self.units.client);
                    }
                }
            }
        });
        ui.add_space(theme::px(4.));
        let analysis = self.analysis().cloned();
        let d = self.s.display.clone();
        let foot = if d.status { px(22.) } else { 0. };
        let rows = analysis.as_ref().map_or(0, |a| shown_bars(a).count()) as f32;
        let is_std_shown = self.game_mode_filter != crate::app::GameModeFilter::Mania
            && analysis.as_ref().is_some_and(|a| a.std_report.is_some());
        let show_dan = d.dan_estimates
            && self.game_mode_filter != crate::app::GameModeFilter::Standard
            && analysis.as_ref().is_some_and(|a| a.std_report.is_none() && (a.dan_report.is_some() || a.dan_7k.is_some()));
        let dan_base = if self.dan_card_h > 0. { self.dan_card_h.clamp(120., 360.) } else { DAN_CARD_H };
        let dan_height = if show_dan { px(dan_base) + px(CARD_GAP) } else { 0. };
        let detail_height = if self.s.details && !is_std_shown { rows * px(BAR_ROW) + px(CARD_PAD) + px(CARD_GAP) } else { 0. };
        let std_extra_base = if is_std_shown && !self.s.display.std.compact {
            let has_res = analysis.as_ref().is_some_and(|a| self.std_result.as_ref().is_some_and(|r| r.path == a.path));
            let est = (if self.s.display.std.show_breakdown { 132. + CARD_GAP } else { 0. })
                + (if self.s.display.std.show_pp { 96. + CARD_GAP } else { 0. })
                + (if has_res { 104. + CARD_GAP } else { 0. });
            if self.std_extra_h > 10. { self.std_extra_h.clamp(40., 460.) } else { est }
        } else {
            0.
        };
        // Details, 4K dan card, and osu!standard cards add their height under an unchanged base window.
        // Compute unscaled `extra_base` so `main_scale` solves `window.y / (h + extra_base)`
        // in closed form without oscillating during a manual resize drag.
        let extra_base = if analysis.is_some() || !self.s.details {
            (if self.s.details && !is_std_shown { rows * BAR_ROW + CARD_PAD + CARD_GAP } else { 0. })
                + (if show_dan { dan_base + CARD_GAP } else { 0. })
                + std_extra_base
        } else if self.extra_scale > 0. {
            self.extra / self.extra_scale
        } else {
            0.
        };
        let extra = extra_base * theme::scale();
        let prev_base = if self.extra_scale > 0. { self.extra / self.extra_scale } else { 0. };
        let dragging_resize = ui.ctx().input(|i| i.pointer.any_down());
        if !dragging_resize && (extra_base - prev_base).abs() > 2.0 {
            (self.extra, self.extra_scale) = (extra, theme::scale());
            let (w, h) = self.s.win;
            let max_h = ui.ctx().input(|i| i.viewport().monitor_size.map_or(960., |m| (m.y * 0.92).max(520.)));
            let base_h = if show_dan { h.clamp(220., 340.) } else { h.clamp(220., max_h) };
            let target_h = (base_h + extra).min(max_h);
            self.resized = Some((w, target_h));
            crate::resize::inner(ui.ctx(), "OsuLens", Vec2::new(w, target_h));
        } else {
            (self.extra, self.extra_scale) = (extra, theme::scale());
        }
        if let Some(a) = &analysis {
            use crate::app::GameModeFilter;
            let is_std = a.std_report.is_some();
            if self.game_mode_filter == GameModeFilter::Standard && !is_std {
                theme::card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    theme::dim(ui, "Locked to osu!standard");
                    theme::dim_small(ui, "Select an osu!standard map, or switch mode to Auto / mania.");
                });
            } else if self.game_mode_filter == GameModeFilter::Mania && is_std {
                theme::card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    theme::dim(ui, "Locked to osu!mania");
                    theme::dim_small(ui, "Select an osu!mania map, or switch mode to Auto / std.");
                });
            } else if let Some(std_rep) = a.std_report.clone() {
                self.std_main_ui(ui, a, &std_rep, foot);
            } else {
            ui.spacing_mut().item_spacing.y = px(CARD_GAP);
            self.title_card(ui, a);
            theme::card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = px(2.);
                self.prediction(ui);
                self.head(ui, a);
                if self.s.display.timeline {
                    let height = (ui.available_height() - foot - detail_height - dan_height - px(CARD_PAD)).max(px(30.));
                    ui.horizontal(|ui| {
                        // the length right of the graph, at the card's edge, in the body's size (user 2026-11-22: "too small
                        // and takes too much of the graph")
                        let length = self.length(a);
                        let room = length.as_ref().map_or(0., |_| ui.painter().layout_no_wrap("00:00".into(), FontId::proportional(theme::body()), DIM).size().x + px(6.));
                        let width = ui.available_width() - room;
                        ui.spacing_mut().item_spacing.x = 0.;
                        ui.allocate_ui(Vec2::new(width, height), |ui| self.timeline(ui, a, height));
                        if let Some((text, tip)) = length {
                            ui.allocate_ui_with_layout(Vec2::new(room, height), Layout::right_to_left(Align::Center), |ui| theme::dim(ui, text).on_hover_text(tip));
                        }
                    });
                }
            });
            if show_dan {
                if let Some(report) = &a.dan_report {
                    let report = report.clone();
                    let resp = theme::card(ui, |ui| self.dan_panel(ui, &report));
                    let s = theme::scale();
                    if s > 0. {
                        let measured = resp.response.rect.height() / s;
                        if measured > 10. && (measured - self.dan_card_h).abs() > 1. {
                            self.dan_card_h = measured;
                            ui.ctx().request_repaint();
                        }
                    }
                } else if let Some(d7) = &a.dan_7k {
                    let d7 = d7.clone();
                    let o2 = a.o2jam;
                    let resp = theme::card(ui, |ui| self.dan_7k_panel(ui, &d7, o2));
                    let s = theme::scale();
                    if s > 0. {
                        let measured = resp.response.rect.height() / s;
                        if measured > 10. && (measured - self.dan_card_h).abs() > 1. {
                            self.dan_card_h = measured;
                            ui.ctx().request_repaint();
                        }
                    }
                }
            }
            if self.s.details {
                theme::card(ui, |ui| self.details(ui, a));
            }
            }
        } else if let Some(p) = &self.pending {
            theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            if d.title {
                theme::line(ui, &vec![bold(p.title.clone()), plain("  "), small(p.artist.clone())], 1);
            }
            if d.version {
                ui.add(egui::Label::new(RichText::new(format!("[{}]  {}", p.version, p.creator)).color(DIM)).truncate());
            }
            if d.info {
                theme::dim(ui, p.context.clone());
            }
            self.prediction(ui);
            ui.horizontal(|ui| {
                ui.label(RichText::new("…").size(theme::body() * 3.).color(theme::BORDER));
                ui.label("Calculating…");
            });
            });
        } else {
            theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            let text = self.shown.as_ref().and_then(|s| s.result.as_ref().err().cloned()).unwrap_or_else(|| "Select a standard or mania map in osu!".to_string());
            if let Some(s) = &self.shown {
                ui.label(s.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new("–").size(theme::body() * 3.).color(theme::BORDER));
                ui.label(text);
            });
            });
        }
        if !d.status {
            return;
        }
        // The status line's row (`foot` above): while the library is analysed whole (first launch, calculator change) it
        // reads the count over a thin bar (user 2026-11-13: "in the bottom in the empty space"); a few new maps show only
        // in the playlist window ("its annoying if it keeps showing up on main window").
        let tab = self.views.get(self.mode()).filter(|v| v.big).and_then(|v| v.analysing.clone());
        let (note, done, total) = self.bg_progress(true).or(tab).unwrap_or_default();
        let busy = total > 0 && done < total;
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            if busy {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), px(3.)), egui::Sense::hover());
                let mut fill = rect;
                fill.set_width(rect.width() * (done as f32 / total as f32).clamp(0., 1.));
                ui.painter().rect_filled(rect, 1., theme::BUTTON);
                ui.painter().rect_filled(fill, 1., theme::ACCENT);
            }
            ui.horizontal(|ui| {
                // Drawn here: the watcher replaces self.foot on every status, which erased a stored notice.
                let continuing = self.web.continued && self.web.info.as_ref().is_some_and(|i| i.running);
                let flash = self.flash.as_ref().filter(|f| f.1 > Instant::now()).map_or("", |f| f.0.as_str());
                // once, when it ends: asked for after it had ended too, an old notice repainted the app without pause
                if let Some(f) = self.flash.as_ref().filter(|f| f.1 > Instant::now()) {
                    ui.ctx().request_repaint_after(f.1.saturating_duration_since(Instant::now()));
                }
                let progress = if busy { note.as_str() } else { "" };
                let foot = [flash, progress, self.foot.as_str(), if continuing { "website maps continuing" } else { "" }].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join(" · ");
                ui.add(egui::Label::new(RichText::new(&foot).color(DIM).text_style(TextStyle::Small)).truncate()).on_hover_text(foot);
            });
        });
    }

    /// Compact card displaying the 7K Sunny SR dan estimate (`sr_means_7k.json`) and optional O2Jam level.
    fn dan_7k_panel(&mut self, ui: &mut Ui, e: &ms_dan::Dan7kEstimate, o2jam: Option<f64>) {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = px(3.);
        let tint = Color32::from_rgb(0x4f, 0xd1, 0xc5);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = px(6.);
            ui.label(RichText::new("7K Dan Estimate").strong().color(ACCENT));
            let o2 = o2jam.map_or(String::new(), |lv| format!(" · O2Jam Lv.{lv:.1}"));
            ui.label(RichText::new(format!("SR {:.2} · {} ruler{o2}", e.sunny_sr, e.ruler)).color(DIM).text_style(TextStyle::Small))
                .on_hover_text("Estimated from Sunny SR calibrated against calib/dan4k/sr_means_7k.json (uses tech/speed/stream rulers when available).");
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = px(6.);
            crate::dan_icons::badge_with_mark(ui, None, &e.tier, sublevel_mark(&e.sublevel), tint, px(24.));
            ui.label(RichText::new(format!("{}{} · {}", e.label, if e.beyond { "+" } else { "" }, e.sublevel)).strong().color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(format!("Tier {:.2}", e.dp)).color(DIM).text_style(TextStyle::Small));
            });
        });
        let frac = (e.dp - e.dp.floor()).clamp(0.0, 1.0) as f32;
        let (bar_rect, bar_resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), px(4.)), Sense::hover());
        let p = ui.painter();
        p.rect_filled(bar_rect, px(2.), theme::BUTTON);
        let mut fill = bar_rect;
        fill.set_width((bar_rect.width() * frac).max(px(2.)));
        p.rect_filled(fill, px(2.), tint.gamma_multiply(0.85));
        bar_resp.on_hover_text(format!("7K ladder position {:.2} ({:.0}% through {})", e.dp, frac * 100., e.label));
    }

    /// Card displaying selected Dan-Overlay 4K dan estimates for the selected map
    /// (or a compact badge strip), plus optional clickable skillset playlist chips.
    fn dan_panel(&mut self, ui: &mut Ui, r: &ms_dan::DanReport) {
        let dd = self.s.display.dan.clone();
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = px(2.);

        let reform_tint = Color32::from_rgb(0x7c, 0xb8, 0xff);
        let cel_tint = Color32::from_rgb(0xc8, 0xa8, 0xff);
        let sig_tint = Color32::from_rgb(0xff, 0x9b, 0xa8);
        let shoe_tint = Color32::from_rgb(0x4f, 0xd1, 0xc5);
        let ln_tint = Color32::from_rgb(0xf6, 0xc4, 0x53);

        let meta_tip = format!(
            "Sunny SR {:.2}: Dan-Overlay's 4K star-rating estimate.\n\
             Choke {:.1} NPS: peak 10-second sustained density — high values relative to overall density mean a harder spike/choke section.\n\
             Family: {} ({:.0}% confidence) · Route: {}.",
            r.sunny_sr, r.choke_10s_nps, r.family, r.family_confidence * 100., r.ln_route.to_uppercase()
        );

        if dd.compact {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(px(6.), px(4.));
                let badge = |ui: &mut Ui, icon_key: Option<String>, short: &str, mark: &str, tint: Color32, tip: String| {
                    crate::dan_icons::badge_with_mark(ui, icon_key.as_deref(), short, mark, tint, px(24.)).on_hover_text(tip);
                };
                if dd.reform_isor {
                    if let Some(e) = &r.reform_isor {
                        let s = e.short.trim_end_matches(|c: char| c.is_ascii_alphabetic());
                        badge(ui, Some(format!("reform:{}", e.short)), if s.is_empty() { &e.short } else { s }, sublevel_mark(&e.sublevel), reform_tint, format!("Reform (ISOR): {} · {} (DP {:.2})", e.label, e.sublevel, e.dp));
                    }
                }
                if dd.reform_legacy {
                    if let Some(e) = &r.reform_legacy {
                        let s = e.short.trim_end_matches(|c: char| c.is_ascii_alphabetic());
                        badge(ui, Some(format!("reform:{}", e.short)), if s.is_empty() { &e.short } else { s }, sublevel_mark(&e.sublevel), reform_tint, format!("Reform (SR v3): {} · {} (DP {:.2})", e.label, e.sublevel, e.dp));
                    }
                }
                if dd.reform_minacalc {
                    if let Some(e) = &r.reform_minacalc {
                        let s = e.short.trim_end_matches(|c: char| c.is_ascii_alphabetic());
                        badge(ui, Some(format!("reform:{}", e.short)), if s.is_empty() { &e.short } else { s }, sublevel_mark(&e.sublevel), reform_tint, format!("Reform (MSD): {} · {} (DP {:.2}, {})", e.label, e.sublevel, e.dp, e.breakdown_text));
                    }
                }
                if dd.celestial_isor {
                    if let Some(e) = &r.celestial_isor {
                        badge(ui, Some(format!("celestial:{}", e.tier)), &e.short, "", cel_tint, format!("Celestial (ISOR): {} (DP {:.2})", e.label, e.dp));
                    }
                }
                if dd.celestial_legacy {
                    if let Some(e) = &r.celestial_legacy {
                        badge(ui, Some(format!("celestial:{}", e.tier)), &e.short, "", cel_tint, format!("Celestial (SR): {} (DP {:.2})", e.label, e.dp));
                    }
                }
                if dd.signicial {
                    if let Some(e) = &r.signicial {
                        badge(ui, Some(format!("signicial:{}", e.stage_key)), &e.short, "", sig_tint, format!("Signicial: {} (DP {:.2})", e.label, e.dp));
                    }
                }
                if dd.shoegazer {
                    if let Some(e) = &r.shoegazer {
                        badge(ui, Some(format!("shoegazer:{}", e.stage_key)), &e.short, "", shoe_tint, format!("Shoegazer: {} (DP {:.2})", e.label, e.dp));
                    }
                }
                if dd.ln_course {
                    if let Some(e) = &r.ln_course {
                        badge(ui, Some(format!("ln:{}", e.stage_key)), &e.short, "", ln_tint, format!("LN Course: {} (DP {:.2})", e.label, e.dp));
                    }
                }
            });
            return;
        }

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = px(6.);
            ui.label(RichText::new("4K Dan Estimates").strong().color(ACCENT))
                .on_hover_text("Multiple community dan rulers computed from this chart. DP (Dan Points) is a continuous difficulty index where each whole step roughly corresponds to a dan tier.");
            // Flag when Reform rulers strongly disagree (gimmicks, heavy tech/jack, or rate-skewed maps).
            let reform_dps: Vec<(&str, f64)> = [
                r.reform_isor.as_ref().map(|e| ("ISOR", e.dp)),
                r.reform_legacy.as_ref().map(|e| ("SR v3", e.dp)),
                r.reform_minacalc.as_ref().map(|e| ("MSD", e.dp)),
            ]
            .into_iter()
            .flatten()
            .collect();
            if reform_dps.len() >= 2 {
                let min_dp = reform_dps.iter().map(|(_, v)| *v).fold(f64::INFINITY, f64::min);
                let max_dp = reform_dps.iter().map(|(_, v)| *v).fold(f64::NEG_INFINITY, f64::max);
                let spread = max_dp - min_dp;
                if spread >= 0.75 {
                    let high = spread >= 1.5;
                    let col = if high {
                        Color32::from_rgb(0xff, 0x7b, 0x72)
                    } else {
                        Color32::from_rgb(0xf6, 0xc4, 0x53)
                    };
                    let detail = reform_dps
                        .iter()
                        .map(|(n, v)| format!("{n}: {v:.2}"))
                        .collect::<Vec<_>>()
                        .join(" · ");
                    let tip = format!(
                        "High estimator spread ({spread:.2} DP across Reform rulers).\n{detail}\n\nThis usually indicates a gimmicky, heavily patterned, or rate-skewed chart."
                    );
                    ui.label(
                        RichText::new(format!("Δ{spread:.1}"))
                            .color(col)
                            .strong()
                            .text_style(TextStyle::Small),
                    )
                    .on_hover_text(tip);
                }
            }
            let sub = if r.tech_subtype != "generic" {
                format!(" · {}", r.tech_subtype.replace('_', " "))
            } else {
                String::new()
            };
            let meta = format!(
                "SR {:.2} · Choke {:.1} NPS · {} ({:.0}%){sub} · {}",
                r.sunny_sr, r.choke_10s_nps, r.family, r.family_confidence * 100., r.ln_route.to_uppercase()
            );
            ui.add(egui::Label::new(RichText::new(&meta).color(DIM).text_style(TextStyle::Small)).truncate())
                .on_hover_text(meta_tip);
        });
        // Slim progress bar showing position between the current Reform tier and the next tier.
        if let Some(ref_est) = r.reform_isor.as_ref().or(r.reform_legacy.as_ref()) {
            let dp = ref_est.dp;
            let idx = ((dp as isize) - 1).clamp(0, (ms_dan::estimators::DAN_ORDER.len() - 1) as isize) as usize;
            let next_idx = idx + 1;
            let frac = if dp >= 1.0 && next_idx < ms_dan::estimators::DAN_ORDER.len() {
                (dp - dp.floor()).clamp(0.0, 1.0)
            } else if next_idx >= ms_dan::estimators::DAN_ORDER.len() {
                1.0
            } else {
                0.0
            };
            let cur_name = ms_dan::estimators::DAN_ORDER[idx];
            let tip = if next_idx < ms_dan::estimators::DAN_ORDER.len() {
                let next_name = ms_dan::estimators::DAN_ORDER[next_idx];
                format!(
                    "{cur_name} → {next_name}: {:.0}% (DP {dp:.2}, +{:.2} to {next_name})\nSublevel: {}",
                    frac * 100.0,
                    (1.0 - frac).max(0.0),
                    ref_est.sublevel
                )
            } else {
                format!("{cur_name} (top Reform tier · DP {dp:.2})")
            };
            ui.add_space(px(1.));
            let (bar_rect, bar_resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), px(4.)), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(bar_rect, px(2.), theme::BUTTON);
            let mut fill = bar_rect;
            fill.set_width((bar_rect.width() * frac as f32).max(px(2.)));
            painter.rect_filled(fill, px(2.), reform_tint.gamma_multiply(0.85));
            for q in [0.2_f32, 0.4, 0.6, 0.8] {
                let x = bar_rect.left() + bar_rect.width() * q;
                painter.vline(x, bar_rect.y_range(), Stroke::new(1., theme::CARD.gamma_multiply(0.75)));
            }
            bar_resp.on_hover_text(tip);
        }
        ui.add_space(px(2.));

        let row = |ui: &mut Ui, name: &str, icon_key: Option<String>, badge_text: &str, sub_mark: &str, badge_tint: Color32, value: String, meta: String, tip: String| {
            let fs = theme::body();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = px(6.);
                ui.add_sized([px(108.), px(24.)], egui::Label::new(RichText::new(name).color(DIM).size(fs * 0.94)));
                crate::dan_icons::badge_with_mark(ui, icon_key.as_deref(), badge_text, sub_mark, badge_tint, px(24.)).on_hover_text(&tip);
                ui.label(RichText::new(value).strong().color(TEXT).size(fs * 0.98)).on_hover_text(&tip);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(meta).color(DIM).size(fs * 0.90)).truncate()).on_hover_text(&tip);
                });
            });
        };

        if dd.reform_isor {
            if let Some(e) = &r.reform_isor {
                let corr = if e.corrections.is_empty() { String::new() } else { format!(" · {}", e.corrections.join(", ")) };
                let short = e.short.trim_end_matches(|c: char| c.is_ascii_alphabetic());
                let badge_txt = if short.is_empty() { e.short.as_str() } else { short };
                let mark = sublevel_mark(&e.sublevel);
                row(
                    ui,
                    "Reform (ISOR)",
                    Some(format!("reform:{}", e.short)),
                    badge_txt,
                    mark,
                    reform_tint,
                    format!("{} · {}", e.label, e.sublevel),
                    format!("DP {:.2} · {}", e.dp, e.ruler_used),
                    format!("Reform (ISOR): blends star rating, 10s choke NPS, and MinaCalc MSD with pattern corrections to place the map on the Reform dan ladder.\nDP (Dan Points) is the continuous score; sublevels range Low (--) to High (++).\n\n{}{corr}", e.detail),
                );
            }
        }
        if dd.reform_legacy {
            if let Some(e) = &r.reform_legacy {
                let corr = if e.corrections.is_empty() { String::new() } else { format!(" · {}", e.corrections.join(", ")) };
                let short = e.short.trim_end_matches(|c: char| c.is_ascii_alphabetic());
                let badge_txt = if short.is_empty() { e.short.as_str() } else { short };
                let mark = sublevel_mark(&e.sublevel);
                row(
                    ui,
                    "Reform (SR v3)",
                    Some(format!("reform:{}", e.short)),
                    badge_txt,
                    mark,
                    reform_tint,
                    format!("{} · {}", e.label, e.sublevel),
                    format!("DP {:.2} · {}", e.dp, e.ruler_used),
                    format!("Reform (SR v3): legacy Sunny SR-based estimate with jack, stamina, and marathon adjustments.\n\n{}{corr}", e.detail),
                );
            }
        }
        if dd.reform_minacalc {
            if let Some(e) = &r.reform_minacalc {
                let short = e.short.trim_end_matches(|c: char| c.is_ascii_alphabetic());
                let badge_txt = if short.is_empty() { e.short.as_str() } else { short };
                let mark = sublevel_mark(&e.sublevel);
                row(
                    ui,
                    "Reform (MSD)",
                    Some(format!("reform:{}", e.short)),
                    badge_txt,
                    mark,
                    reform_tint,
                    format!("{} · {}", e.label, e.sublevel),
                    format!("DP {:.2} · {}", e.dp, e.breakdown_text),
                    format!("Reform (MSD): MinaCalc role breakdown (jack, speed, tech, stamina). The bottleneck role is the hardest individual skill holding back a pass.\n\n{} (composite: {}, bottleneck: {})", e.explanation, e.composite_dan, e.bottleneck_role),
                );
            } else {
                row(
                    ui,
                    "Reform (MSD)",
                    None,
                    "—",
                    "",
                    DIM,
                    "unavailable".to_string(),
                    "msd.exe not found".to_string(),
                    "Place msd.exe in tools/bin/ to enable MinaCalc role estimates and Ridge correction.".to_string(),
                );
            }
        }
        if dd.celestial_isor {
            if let Some(e) = &r.celestial_isor {
                row(
                    ui,
                    "Celestial (ISOR)",
                    Some(format!("celestial:{}", e.tier)),
                    &e.short,
                    "",
                    cel_tint,
                    format!("{}{}", e.label, if e.beyond { "+" } else { "" }),
                    format!("{} · DP {:.2} · {:.0}%", e.short, e.dp, e.confidence * 100.),
                    "Dan Celestial (35-slot ladder) mapped from ISOR continuous DP via celestial_ruler.json.".to_string(),
                );
            }
        }
        if dd.celestial_legacy {
            if let Some(e) = &r.celestial_legacy {
                row(
                    ui,
                    "Celestial (SR)",
                    Some(format!("celestial:{}", e.tier)),
                    &e.short,
                    "",
                    cel_tint,
                    format!("{}{}", e.label, if e.beyond { "+" } else { "" }),
                    format!(
                        "{} · DP {:.2} · {}",
                        e.short,
                        e.dp,
                        if e.source == "legacy_sr" {
                            "legacy SR".to_string()
                        } else {
                            e.source.replace('_', " ")
                        }
                    ),
                    "Dan Celestial derived from Sunny SR / MSD profiles (celestial_profiles.json).".to_string(),
                );
            }
        }
        if dd.signicial {
            if let Some(e) = &r.signicial {
                let sub = if e.subtitle.is_empty() { String::new() } else { format!(" · {}", e.subtitle) };
                row(
                    ui,
                    "Signicial",
                    Some(format!("signicial:{}", e.stage_key)),
                    &e.short,
                    "",
                    sig_tint,
                    format!("{}{sub}", e.label),
                    format!("{} · DP {:.2} · {:.0}%", e.short, e.dp, e.confidence * 100.),
                    "Dan Signicial 18-stage estimate (Stage I–X + Alpha–Theta) from signicial_profiles.json.".to_string(),
                );
            }
        }
        if dd.shoegazer {
            if let Some(e) = &r.shoegazer {
                row(
                    ui,
                    "Shoegazer",
                    Some(format!("shoegazer:{}", e.stage_key)),
                    &e.short,
                    "",
                    shoe_tint,
                    e.label.clone(),
                    format!("DP {:.2} · {:.0}%", e.dp, e.confidence * 100.),
                    "Dan Shoegazer 12-stage estimate (1st–10th, Luminal, Tachyon) from shoegazer_profiles.json.".to_string(),
                );
            }
        }
        if dd.ln_course {
            if let Some(e) = &r.ln_course {
                let tag = if r.ln_route == "ln" { "" } else { " (ref)" };
                row(
                    ui,
                    "LN Course",
                    Some(format!("ln:{}", e.stage_key)),
                    &e.short,
                    "",
                    ln_tint,
                    format!("{}{tag}", e.label),
                    format!("{} · DP {:.2}", e.ln_family_label, e.dp),
                    "LN Course 16-stage estimate (1st–10th, Yoake–Yokaze). '(ref)' means the map isn't primarily LN, shown for reference only.".to_string(),
                );
            }
        }

        // Compact accuracy-goal preview (Reform equivalent at 96% / 98% / 99%) + local rating feedback.
        if let Some(ref_est) = r.reform_isor.as_ref().or(r.reform_legacy.as_ref()) {
            let (l96, _, _) = ms_dan::reform_for_acc(ref_est.dp, 0.96);
            let (l98, _, _) = ms_dan::reform_for_acc(ref_est.dp, 0.98);
            let (l99, _, _) = ms_dan::reform_for_acc(ref_est.dp, 0.99);
            ui.add_space(px(2.));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(px(6.), px(2.));
                theme::dim_small(ui, format!("Acc: 96% → {l96}  ·  98% → {l98}  ·  99% → {l99}"))
                    .on_hover_text("Estimated effective Reform dan performance for each accuracy milestone (anchored at the 96% pass threshold).");
            });
            if let Some(a) = self.analysis().cloned() {
                let fb_key = crate::dan_feedback::make_key(&a.title, &a.version, a.rate);
                let cur = crate::dan_feedback::get(&fb_key);
                ui.add_space(px(2.));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = px(4.);
                    theme::dim_small(ui, "Rate:");
                    for (v, lbl, tip) in [
                        (crate::dan_feedback::Verdict::Underrated, "Under", "Flag as harder than estimated (saved locally)"),
                        (crate::dan_feedback::Verdict::Accurate, "Fair", "Flag as accurately estimated (saved locally)"),
                        (crate::dan_feedback::Verdict::Overrated, "Over", "Flag as easier than estimated (saved locally)"),
                    ] {
                        let sel = cur == Some(v);
                        if ui.add(egui::Button::new(lbl).small().selected(sel)).on_hover_text(tip).clicked() {
                            crate::dan_feedback::toggle(fb_key.clone(), v);
                        }
                    }
                });
            }
        }

        if dd.playlists {
            ui.add_space(px(3.));
            let mut open_preset = None;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(px(4.), px(3.));
                theme::dim_small(ui, "Playlists:");
                for &id in &r.recognized_skillsets {
                    if let Some(preset) = ms_dan::find_preset(id) {
                        if ui
                            .small_button(preset.label)
                            .on_hover_text(format!("{} — click to open a 4K {} playlist", preset.description, preset.label))
                            .clicked()
                        {
                            open_preset = Some(preset);
                        }
                    }
                }
            });
            if let Some(preset) = open_preset {
                self.s.open_skillset_playlist(&format!("4K {}", preset.label), preset.skills, 4);
                self.s.recs_open = true;
                self.clear_custom(format!("Loading 4K {}…", preset.label));
                self.sync_rec();
            }
        }
    }

    /// Details grow the window by their rows (main_ui resizes); collapsing returns to the compact size.
    fn toggle_details(&mut self, ctx: &egui::Context) {
        // The size being left is the one to come back to, whatever tracking caught (user 2026-11-02: it came back smaller).
        let now = ctx.input(|i| i.viewport_rect().size());
        if self.resized.is_none() && now.x > 1. {
            self.s.win = (now.x, now.y - self.extra);
        }
        self.s.details = !self.s.details;
        self.request_save();
    }

    /// Remember the sizes and places the player gave the window. `resized`: our own request has not landed yet.
    pub fn track_window(&mut self, ctx: &egui::Context) {
        // Size from the viewport itself: Wayland has no window position, so `inner_rect` is None there and G835LX never
        // saved a size (2026-11-02: 442×238 on screen, 442×214 saved).
        let (size, outer, fullscreen, maximized, minimized) = ctx.input(|i| {
            let v = i.viewport();
            (i.viewport_rect().size(), v.outer_rect, v.fullscreen, v.maximized, v.minimized)
        });
        if fullscreen == Some(true) || maximized == Some(true) || minimized == Some(true) {
            return;
        }
        {
            let size = (size.x, size.y);
            if self.resized.take_if(|w| (w.0 - size.0).abs() < 8. && (w.1 - size.1).abs() < 8.).is_none() && self.resized.is_none() && size.0 > 1. {
                let compact = (size.0, (size.1 - self.extra).max(200.));
                if self.s.win != compact {
                    self.s.win = compact;
                    self.request_save();
                }
            }
        }
        if let Some(o) = outer {
            let p = Some((o.left(), o.top()));
            if self.s.win_pos != p {
                self.s.win_pos = p;
                self.request_save();
            }
        }
    }
}

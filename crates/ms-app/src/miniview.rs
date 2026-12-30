//! Compact Mini HUD window: stylized big MSD number, live PP reader, Reform ISOR dan (text),
//! map length, title & difficulty name, LN percentage, and LN dan (only when not reference).
use crate::app::App;
use crate::fmt;
use crate::live_pp::LivePpSnapshot;
use crate::theme::{self, px, ACCENT, CONVERT, DIM, PURPLE, TEXT};
use crate::viewer::Analysis;
use eframe::egui::{
    self,
    epaint::text::{LayoutJob, TextFormat},
    Align, Color32, CornerRadius, FontFamily, FontId, Layout, RichText, Sense, Shape, Stroke, Ui,
    Vec2,
};
use std::path::PathBuf;
use std::time::Instant;

const STRIP_ANIM_SECS: f32 = 0.24;
const PP_ANIM_SECS: f32 = 0.24;

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MiniPpMode {
    #[default]
    None,
    MapSs,
    Live,
    Result,
}

/// Smooth transition state for the Mini HUD when switching between song select, live play, and results.
#[derive(Clone, Debug)]
pub struct MiniAnim {
    initialized: bool,
    last_frame: Option<Instant>,
    pub strip_t: f32,
    last_strip: Option<(crate::watcher::LivePlay, bool, f64)>,
    strip_h_unscaled: f32,
    pp_mode: MiniPpMode,
    pub pp_t: f32,
    pub disp_pp: Option<f64>,
    from_stops: [Color32; 2],
    to_stops: [Color32; 2],
    last_path: Option<PathBuf>,
}

impl Default for MiniAnim {
    fn default() -> Self {
        Self {
            initialized: false,
            last_frame: None,
            strip_t: 0.0,
            last_strip: None,
            strip_h_unscaled: 28.0,
            pp_mode: MiniPpMode::None,
            pp_t: 1.0,
            disp_pp: None,
            from_stops: [ACCENT, Color32::from_rgb(0x7c, 0xb8, 0xff)],
            to_stops: [ACCENT, Color32::from_rgb(0x7c, 0xb8, 0xff)],
            last_path: None,
        }
    }
}

impl MiniAnim {
    fn target_pp_state(snap: Option<&LivePpSnapshot>) -> (MiniPpMode, Option<f64>, [Color32; 2]) {
        match snap {
            Some(s) => match s.live_pp {
                Some(live_pp) if s.in_play => (MiniPpMode::Live, Some(live_pp), [PURPLE, ACCENT]),
                Some(live_pp) => (MiniPpMode::Result, Some(live_pp), [Color32::from_rgb(0xff, 0xe0, 0x82), CONVERT]),
                None => (MiniPpMode::MapSs, Some(s.ss_pp), [ACCENT, Color32::from_rgb(0x7c, 0xb8, 0xff)]),
            },
            None => (MiniPpMode::None, None, [DIM, DIM]),
        }
    }

    pub fn current_stops(&self) -> [Color32; 2] {
        let e = ease_out_cubic(self.pp_t);
        [
            self.from_stops[0].lerp_to_gamma(self.to_stops[0], e),
            self.from_stops[1].lerp_to_gamma(self.to_stops[1], e),
        ]
    }

    pub fn strip_ease(&self) -> f32 {
        ease_out_cubic(self.strip_t)
    }

    pub fn pp_ease(&self) -> f32 {
        ease_out_cubic(self.pp_t)
    }

    pub fn is_animating(&self, has_strip: bool, snap: Option<&LivePpSnapshot>) -> bool {
        let target_strip = if has_strip { 1.0 } else { 0.0 };
        let (_, target_pp, _) = Self::target_pp_state(snap);
        (self.strip_t - target_strip).abs() > 1e-3
            || self.pp_t < 0.999
            || matches!((self.disp_pp, target_pp), (Some(c), Some(t)) if (t - c).abs() >= 0.35)
    }

    /// Advance transition timers for one Mini HUD frame.
    pub fn step(
        &mut self,
        now: Instant,
        snap: Option<&LivePpSnapshot>,
        live_strip: Option<(&crate::watcher::LivePlay, bool, f64)>,
        current_path: Option<&PathBuf>,
    ) {
        let target_strip = if live_strip.is_some() { 1.0 } else { 0.0 };
        if let Some((lp, is_mania, rate)) = live_strip {
            self.last_strip = Some((lp.clone(), is_mania, rate));
        }
        let (mode, target_pp, target_stops) = Self::target_pp_state(snap);

        if !self.initialized {
            self.initialized = true;
            self.last_frame = Some(now);
            self.strip_t = target_strip;
            self.pp_mode = mode;
            self.pp_t = 1.0;
            self.disp_pp = target_pp;
            self.from_stops = target_stops;
            self.to_stops = target_stops;
            self.last_path = current_path.cloned();
            if target_strip == 0.0 {
                self.last_strip = None;
            }
            return;
        }

        let raw_dt = self.last_frame.map_or(0.0, |p| now.saturating_duration_since(p).as_secs_f32());
        self.last_frame = Some(now);
        let same_map = current_path.is_some() && current_path == self.last_path.as_ref();
        self.last_path = current_path.cloned();

        // Smoothly expand / collapse the live telemetry strip without jumping after an idle stretch
        let strip_starting = (target_strip - self.strip_t).abs() > 0.99;
        let dt_strip = if strip_starting { raw_dt.min(0.016) } else { raw_dt.min(0.05) };
        if target_strip > self.strip_t {
            self.strip_t = (self.strip_t + dt_strip / STRIP_ANIM_SECS).min(1.0);
        } else if target_strip < self.strip_t {
            self.strip_t = (self.strip_t - dt_strip / STRIP_ANIM_SECS).max(0.0);
        }
        if self.strip_t <= 0.0 && target_strip == 0.0 {
            self.last_strip = None;
        }

        // Cross-blend hero PP gradient & fade eyebrow / sub-line on phase switches
        let mode_changed = mode != self.pp_mode;
        if mode_changed {
            self.from_stops = self.current_stops();
            self.to_stops = target_stops;
            self.pp_mode = mode;
            self.pp_t = 0.0;
        } else if self.pp_t < 1.0 {
            self.pp_t = (self.pp_t + raw_dt.min(0.05) / PP_ANIM_SECS).min(1.0);
        }

        // Glide displayed PP smoothly when switching modes on the same map; snap on a new map
        match (self.disp_pp, target_pp) {
            (Some(cur), Some(tgt)) if same_map => {
                if (tgt - cur).abs() < 0.35 {
                    self.disp_pp = Some(tgt);
                } else {
                    let dt_pp = if mode_changed { raw_dt.min(0.016) } else { raw_dt.min(0.05) };
                    let alpha = 1.0 - (-f64::from(dt_pp) * 18.0).exp();
                    self.disp_pp = Some(cur + (tgt - cur) * alpha);
                }
            }
            (_, tgt) => self.disp_pp = tgt,
        }
    }

    #[cfg(test)]
    pub fn rewind_clock(&mut self, delta: std::time::Duration) {
        if let Some(t) = self.last_frame {
            self.last_frame = t.checked_sub(delta).or(Some(t));
        }
    }
}

/// Smooth Etterna/MSD colour spectrum for the big MSD hero number.
pub fn msd_colours(msd: f64) -> Vec<Color32> {
    const STOPS: [(f64, u32); 7] = [
        (10.0, 0x9aa4b2), // beginner cool slate
        (15.0, 0x57d68d), // emerald green
        (20.0, 0x56ccf2), // sky-cyan
        (25.0, 0x7c9eff), // electric periwinkle
        (30.0, 0xc084fc), // luminous violet
        (35.0, 0xf6c453), // warm gold
        (40.0, 0xff6b6b), // crimson-coral
    ];
    let rgb = |c: u32| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    let mix = |a: u32, b: u32, f: f64| -> u32 {
        [16, 8, 0].iter().fold(0, |out, s| {
            let (x, y) = (f64::from((a >> s) & 255), f64::from((b >> s) & 255));
            out | (((x * (1.0 - f) + y * f).round() as u32) << s)
        })
    };
    let sample = |x: f64| -> u32 {
        if x <= STOPS[0].0 {
            return STOPS[0].1;
        }
        for w in STOPS.windows(2) {
            if x <= w[1].0 {
                let f = ((x - w[0].0) / (w[1].0 - w[0].0)).clamp(0.0, 1.0);
                return mix(w[0].1, w[1].1, f);
            }
        }
        STOPS[STOPS.len() - 1].1
    };
    let lo = (msd - 4.0).max(STOPS[0].0);
    vec![rgb(sample(lo)), rgb(sample(msd))]
}

/// Difficulty-based osu! star rating colour gradient for dark HUD backgrounds.
/// Follows osu!lazer's star spectrum from Easy (blue/cyan) through Normal (green),
/// Hard (yellow), Insane (coral/pink), Expert (magenta/violet), and 9★+ prismatic gold→violet.
pub fn sr_colours(sr: f64) -> Vec<Color32> {
    const STOPS: [(f64, u32); 10] = [
        (0.10, 0x9aa4b2), // beginner grey
        (1.25, 0x4fc0ff), // Easy cyan-blue
        (2.00, 0x4fffd5), // Normal mint
        (2.50, 0x7cff4f), // Normal lime green
        (3.30, 0xf6f05c), // Hard yellow
        (4.20, 0xff8068), // Hard/Insane coral-orange
        (4.90, 0xff4e6f), // Insane rose-red
        (5.80, 0xc645b8), // Expert magenta
        (6.70, 0x8583ff), // Expert+ electric indigo-violet (lifted for dark card readability)
        (8.50, 0xb084ff), // 8★+ luminous violet
    ];
    const HIGH: [(f64, u32); 5] = [
        (9.0, 0xf6f05c),  // gold
        (10.0, 0xff8068), // coral
        (11.0, 0xff4e6f), // crimson-pink
        (12.0, 0xd85be8), // magenta
        (13.5, 0x8583ff), // electric violet
    ];
    let rgb = |c: u32| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    let mix = |a: u32, b: u32, f: f64| -> u32 {
        [16, 8, 0].iter().fold(0, |out, s| {
            let (x, y) = (f64::from((a >> s) & 255), f64::from((b >> s) & 255));
            out | (((x * (1.0 - f) + y * f).round() as u32) << s)
        })
    };
    let sample = |spec: &[(f64, u32)], x: f64| -> u32 {
        if x <= spec[0].0 {
            return spec[0].1;
        }
        for w in spec.windows(2) {
            if x <= w[1].0 {
                let f = ((x - w[0].0) / (w[1].0 - w[0].0)).clamp(0.0, 1.0);
                return mix(w[0].1, w[1].1, f);
            }
        }
        spec[spec.len() - 1].1
    };
    if sr >= 9.0 {
        // Multi-stop prismatic gradient for 9★+ maps (matches osu!lazer's high-SR text gradient)
        let mut out: Vec<Color32> = HIGH.iter().filter(|(t, _)| *t < sr).map(|(_, c)| rgb(*c)).collect();
        out.push(rgb(sample(&HIGH, sr)));
        if out.len() == 1 {
            out.push(rgb(HIGH[1].1));
        }
        return out;
    }
    let lo = (sr - 0.8).max(STOPS[0].0);
    vec![rgb(sample(&STOPS, lo)), rgb(sample(&STOPS, sr))]
}

fn lerp_stops(stops: &[Color32], f: f32) -> Color32 {
    if stops.len() <= 1 {
        return stops.first().copied().unwrap_or(Color32::WHITE);
    }
    let at = f.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
    let i = (at.floor() as usize).min(stops.len() - 2);
    stops[i].lerp_to_gamma(stops[i + 1], at - i as f32)
}

/// Draw a glossy 2D-gradient galley with a crisp dark drop shadow and subtle ambient glow.
fn paint_stylized_galley(
    ui: &Ui,
    origin: egui::Pos2,
    galley: &egui::Galley,
    stops: &[Color32],
    span_w: f32,
    span_h: f32,
) {
    let painter = ui.painter();
    let atlas = ui.fonts_mut(|f| f.font_image_size());
    let op = ui.opacity();
    let glow_col = stops.last().copied().unwrap_or(ACCENT).gamma_multiply(0.18 * op);
    let shadow_col = Color32::from_black_alpha((205.0 * op).round() as u8);
    let shadow_off = Vec2::new(px(1.3), px(2.0));

    for row in &galley.rows {
        let base_mesh = &row.row.visuals.mesh;
        if base_mesh.vertices.is_empty() {
            continue;
        }
        let row_origin = origin.to_vec2() + row.pos.to_vec2();

        // Subtle colored soft bloom behind the digits
        for off in [Vec2::new(-px(1.0), 0.0), Vec2::new(px(1.0), 0.0), Vec2::new(0.0, px(1.0))] {
            let mut glow = base_mesh.clone();
            for v in &mut glow.vertices {
                v.pos += row_origin + off;
                v.uv.x /= atlas[0] as f32;
                v.uv.y /= atlas[1] as f32;
                v.color = glow_col;
            }
            painter.add(Shape::mesh(glow));
        }

        // Crisp dark drop shadow for readability over any beatmap background
        let mut shadow = base_mesh.clone();
        for v in &mut shadow.vertices {
            v.pos += row_origin + shadow_off;
            v.uv.x /= atlas[0] as f32;
            v.uv.y /= atlas[1] as f32;
            v.color = shadow_col;
        }
        painter.add(Shape::mesh(shadow));

        // 2D glossy gradient fill: horizontal spectrum + vertical upper sheen
        let mut fill = base_mesh.clone();
        for v in &mut fill.vertices {
            v.pos += row_origin;
            v.uv.x /= atlas[0] as f32;
            v.uv.y /= atlas[1] as f32;
            let fx = ((v.pos.x - origin.x) / span_w.max(1.0)).clamp(0.0, 1.0);
            let fy = ((v.pos.y - origin.y) / span_h.max(1.0)).clamp(0.0, 1.0);
            let base = lerp_stops(stops, fx);
            // Brighten upper half slightly for a crisp metallic/glass highlight
            let glossy = if fy < 0.45 {
                base.lerp_to_gamma(Color32::WHITE, (0.45 - fy) * 0.42)
            } else {
                base.lerp_to_gamma(Color32::from_rgb(0x10, 0x10, 0x18), (fy - 0.45) * 0.14)
            };
            v.color = if op < 1.0 { glossy.gamma_multiply(op) } else { glossy };
        }
        painter.add(Shape::mesh(fill));
    }
}

/// Return the exact inked bounding box of a galley's glyphs relative to its origin,
/// allowing pixel-accurate visual centering (ignoring empty descender space on uppercase labels)
/// and exact digit baseline alignment.
fn galley_ink_rect(galley: &egui::Galley) -> egui::Rect {
    let mut r = egui::Rect::NOTHING;
    for row in &galley.rows {
        for v in &row.row.visuals.mesh.vertices {
            r.extend_with(egui::pos2(row.pos.x + v.pos.x, row.pos.y + v.pos.y));
        }
    }
    if r.is_positive() {
        r
    } else {
        egui::Rect::from_min_size(egui::Pos2::ZERO, galley.size())
    }
}

/// Return the bottom-most inked pixel Y coordinate within a galley (relative to galley origin),
/// giving the exact visual baseline for digits (`0`–`9`) independent of font line-height padding.
fn galley_ink_bottom(galley: &egui::Galley) -> f32 {
    let r = galley_ink_rect(galley);
    if r.max.y > 0.0 { r.max.y } else { galley.size().y * 0.78 }
}

/// Draw a stylized hero metric (`main_text` + optional smaller baseline-aligned `frac_text` +
/// optional styled `unit_tag` on the right, either as a tinted pill or clean baseline label).
fn stylized_hero(
    ui: &mut Ui,
    main_text: &str,
    frac_text: Option<&str>,
    unit_tag: Option<(&str, bool)>, // (text, as_pill)
    main_size: f32,
    stops: &[Color32],
    a11y_label: String,
) -> egui::Response {
    let mut main_job = LayoutJob::default();
    main_job.append(
        main_text,
        0.0,
        TextFormat {
            font_id: FontId::new(main_size, FontFamily::Name("bold".into())),
            color: Color32::WHITE,
            ..TextFormat::default()
        },
    );
    let main_galley = ui.fonts_mut(|f| f.layout_job(main_job));
    let frac_galley = frac_text.map(|ft| {
        let mut fj = LayoutJob::default();
        fj.append(
            ft,
            0.0,
            TextFormat {
                font_id: FontId::new(main_size * 0.64, FontFamily::Name("bold".into())),
                color: Color32::WHITE,
                ..TextFormat::default()
            },
        );
        ui.fonts_mut(|f| f.layout_job(fj))
    });

    let accent = *stops.last().unwrap_or(&ACCENT);
    let unit_galley = unit_tag.map(|(u, as_pill)| {
        let sz = if as_pill {
            (main_size * 0.31).max(theme::small() * 0.88)
        } else {
            (main_size * 0.42).max(theme::small())
        };
        let font = FontId::new(sz, FontFamily::Name("bold".into()));
        let g = ui.fonts_mut(|f| {
            f.layout_no_wrap(
                u.to_string(),
                font.clone(),
                if as_pill { TEXT } else { accent.lerp_to_gamma(Color32::WHITE, 0.25) },
            )
        });
        // Reference baseline at the unit's font size using a digit so descenders (like "pp")
        // sit naturally below the number's baseline while the bowls rest squarely on it.
        let ref_base = if as_pill {
            g.size().y
        } else {
            let ref_g = ui.fonts_mut(|f| f.layout_no_wrap("0".to_string(), font, Color32::WHITE));
            galley_ink_bottom(&ref_g)
        };
        (g, as_pill, ref_base)
    });

    let num_w = main_galley.size().x + frac_galley.as_ref().map_or(0.0, |g| g.size().x);
    let unit_gap = if unit_galley.is_some() { px(4.5) } else { 0.0 };
    let unit_w = unit_galley.as_ref().map_or(0.0, |(g, as_pill, _)| {
        if *as_pill { galley_ink_rect(g).width() + px(10.0) } else { g.size().x }
    });
    let total_w = num_w + unit_gap + unit_w;
    let total_h = main_galley.size().y;

    let (rect, response) = ui.allocate_exact_size(Vec2::new(total_w, total_h), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, a11y_label.clone()));

    let main_origin = egui::emath::GuiRounding::round_to_pixels(rect.min, ui.pixels_per_point());
    let main_base = galley_ink_bottom(&main_galley);
    paint_stylized_galley(ui, main_origin, &main_galley, stops, num_w, total_h);

    if let Some(fg) = frac_galley {
        // Snap the fractional digits' exact ink bottom to the integer digits' exact ink bottom
        let frac_base = galley_ink_bottom(&fg);
        let frac_y = main_origin.y + (main_base - frac_base);
        let frac_origin = egui::emath::GuiRounding::round_to_pixels(
            egui::pos2(rect.left() + main_galley.size().x, frac_y),
            ui.pixels_per_point(),
        );
        let tail_stops = [lerp_stops(stops, 0.72), accent];
        paint_stylized_galley(ui, frac_origin, &fg, &tail_stops, fg.size().x, fg.size().y);
    }

    if let Some((ug, as_pill, ref_base)) = unit_galley {
        let ux = rect.left() + num_w + unit_gap;
        if as_pill {
            let ink = galley_ink_rect(&ug);
            let ph = ink.height() + px(7.5);
            let pw = ink.width() + px(10.0);
            let py = main_origin.y + main_base - ph + px(0.5);
            let pill_rect = egui::Rect::from_min_size(egui::pos2(ux, py), Vec2::new(pw, ph));
            let p = ui.painter();
            p.rect_filled(
                pill_rect,
                CornerRadius::same(px(4.0) as u8),
                Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 44),
            );
            p.rect_stroke(
                pill_rect,
                CornerRadius::same(px(4.0) as u8),
                Stroke::new(px(1.0), accent.gamma_multiply(0.75)),
                egui::StrokeKind::Inside,
            );
            let txt_pos = egui::emath::GuiRounding::round_to_pixels(
                pill_rect.center() - ink.center().to_vec2(),
                ui.pixels_per_point(),
            );
            p.galley(txt_pos, ug, Color32::WHITE);
        } else {
            let uy = main_origin.y + (main_base - ref_base);
            let pos = egui::emath::GuiRounding::round_to_pixels(egui::pos2(ux, uy), ui.pixels_per_point());
            let p = ui.painter();
            p.galley_with_override_text_color(
                pos + Vec2::new(px(1.1), px(1.6)),
                ug.clone(),
                Color32::from_black_alpha(205),
            );
            p.galley(pos, ug, Color32::WHITE);
        }
    }

    response
}

/// Draw a sleek micro status pill (e.g. `LIVE`, `SS`, `PLAY`, `NM`) with visually centered text
/// and an optional glowing indicator dot.
fn status_pill(ui: &mut Ui, text: &str, color: Color32, with_dot: bool) -> egui::Response {
    let font = FontId::new(theme::small() * 0.84, FontFamily::Name("bold".into()));
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.to_string(), font, color.lerp_to_gamma(Color32::WHITE, 0.35)));
    let ink = galley_ink_rect(&galley);
    let pad_x = px(5.0);
    let pad_y = px(3.2);
    let dot_d = if with_dot { px(4.6) } else { 0.0 };
    let dot_gap = if with_dot { px(4.0) } else { 0.0 };
    let content_w = dot_d + dot_gap + ink.width();
    let size = Vec2::new(content_w + pad_x * 2.0, (ink.height() + pad_y * 2.0).max(px(14.0)));
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text.to_string()));
    let p = ui.painter();
    p.rect_filled(
        rect,
        CornerRadius::same((size.y * 0.5) as u8),
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 38),
    );
    p.rect_stroke(
        rect,
        CornerRadius::same((size.y * 0.5) as u8),
        Stroke::new(px(1.0), color.gamma_multiply(0.7)),
        egui::StrokeKind::Inside,
    );
    let mut x = rect.center().x - content_w / 2.0;
    if with_dot {
        let c = egui::pos2(x + dot_d / 2.0, rect.center().y);
        p.circle_filled(c, px(3.8), color.gamma_multiply(0.32));
        p.circle_filled(c, px(2.2), color.lerp_to_gamma(Color32::WHITE, 0.25));
        x += dot_d + dot_gap;
    }
    let text_center = egui::pos2(x + ink.width() / 2.0, rect.center().y);
    let txt_pos = egui::emath::GuiRounding::round_to_pixels(
        text_center - ink.center().to_vec2(),
        ui.pixels_per_point(),
    );
    p.galley(txt_pos, galley, Color32::WHITE);
    resp
}

/// Format the Reform ISOR estimate as clean, readable text (never relying on an icon).
pub fn reform_isor_text(r: &ms_dan::DanReport) -> Option<(String, String)> {
    let e = r.reform_isor.as_ref()?;
    let text = format!("{} ({})", e.label, e.sublevel);
    let corr = if e.corrections.is_empty() {
        String::new()
    } else {
        format!("\nCorrections: {}", e.corrections.join(", "))
    };
    let tip = format!(
        "Reform (ISOR): {} · {}\nDP {:.2} · {} ruler{corr}",
        e.label, e.sublevel, e.dp, e.ruler_used
    );
    Some((text, tip))
}

/// Return the LN dan text ONLY when the map is routed as an LN map (i.e. NOT reference `(ref)`).
/// Uses the concise ASCII stage name (`LN Yuugure`, `LN 8th Dan`) so it fits cleanly on one line
/// in embedded bold Nunito, while preserving the full stage label in the hover tooltip.
pub fn ln_dan_if_not_reference(r: &ms_dan::DanReport) -> Option<(String, String)> {
    if r.ln_route != "ln" {
        return None;
    }
    let e = r.ln_course.as_ref()?;
    let display = if e.label.is_ascii() { e.label.as_str() } else { e.stage_key.as_str() };
    let text = format!("LN {display}");
    let tip = format!(
        "LN Course: {} ({}, DP {:.2})",
        e.label, e.ln_family_label, e.dp
    );
    Some((text, tip))
}

/// Estimate the Reform dan performed on a 4K play given its accuracy (`0..=100%`),
/// anchored at the 96% pass threshold via `ms_dan::reform_for_acc`.
pub fn play_dan_for_acc(a: &Analysis, acc_pct: f64) -> Option<(String, String)> {
    let r = a.dan_report.as_ref()?;
    let base = r.reform_isor.as_ref().or(r.reform_legacy.as_ref())?;
    let (label, _short, eff_dp) = ms_dan::reform_for_acc(base.dp, (acc_pct / 100.0).clamp(0.0, 1.0));
    let tip = format!(
        "Estimated play dan at {acc_pct:.2}%: {label} (DP {eff_dp:.2})\nMap base: {} · {} (DP {:.2})",
        base.label, base.sublevel, base.dp
    );
    Some((format!("≈ {label}"), tip))
}

fn msd_tooltip(m: &ms_dan::MsdScores) -> String {
    format!(
        "MinaCalc MSD: {:.2}\n\
         Stream {:.2} · JS {:.2} · HS {:.2}\n\
         Stamina {:.2} · Jack {:.2} · CJ {:.2} · Tech {:.2}",
        m.overall, m.stream, m.jumpstream, m.handstream, m.stamina, m.jackspeed, m.chordjack, m.technical
    )
}

fn pp_tooltip(snap: &LivePpSnapshot) -> String {
    let rules = if snap.lazer { "osu!lazer" } else { "osu!stable" };
    let mut lines = vec![format!(
        "PP ({rules}, {:.2}★ @ {:.2}×)\nSS 100%: {:.1}pp · 98%: {:.1}pp · 95%: {:.1}pp",
        snap.stars, snap.rate, snap.ss_pp, snap.pp_98, snap.pp_95
    )];
    if let Some(lp) = &snap.hits {
        if let Some(live_pp) = snap.live_pp {
            let phase = if snap.in_play { "Live" } else { "Result" };
            let acc = snap.live_acc.map_or(String::new(), |a| format!(" ({a:.2}%)"));
            let proj = snap.if_fc_pp.map_or(String::new(), |p| {
                let lbl = if snap.is_mania { "Projected" } else { "If FC" };
                format!(" · {lbl}: {p:.1}pp")
            });
            lines.push(format!("{phase}: {live_pp:.1}pp{acc}{proj}"));
        }
        if snap.is_mania {
            let ma = format_ma_ratio(lp.geki, lp.n300);
            lines.push(format!("Hits: {} · MA {ma}", format_judgements_text(lp, true)));
        } else {
            lines.push(format!(
                "Hits: {} · {}x max combo",
                format_judgements_text(lp, false),
                lp.max_combo
            ));
        }
        if let Some(ur) = lp.ur {
            let mean = lp.mean_ms.map_or(String::new(), |m| format!(" · mean {m:+.1}ms"));
            lines.push(format!("UR {ur:.1}{mean}"));
        }
    }
    lines.join("\n")
}

/// Format osu!mania MA ratio (`300g / 300`).
pub fn format_ma_ratio(geki: u32, n300: u32) -> String {
    if n300 > 0 {
        let r = f64::from(geki) / f64::from(n300);
        if r >= 100.0 {
            format!("{r:.0}:1")
        } else {
            format!("{r:.1}:1")
        }
    } else if geki > 0 {
        "∞".to_string()
    } else {
        "—".to_string()
    }
}

/// Format live Unstable Rate (`UR 74.2` or `UR —` before 2 timed hits arrive).
pub fn format_live_ur(lp: &crate::watcher::LivePlay) -> String {
    match lp.ur {
        Some(u) if u.is_finite() => format!("UR {u:.1}"),
        _ => "UR —".to_string(),
    }
}

/// Format live judgement counts as a plain string (`300g/300/200/100/50/miss` or `300/100/50/miss`).
pub fn format_judgements_text(lp: &crate::watcher::LivePlay, is_mania: bool) -> String {
    if is_mania {
        format!("{} / {} / {} / {} / {} / {}", lp.geki, lp.n300, lp.katu, lp.n100, lp.n50, lp.misses)
    } else {
        format!("{} / {} / {} / {}", lp.n300, lp.n100, lp.n50, lp.misses)
    }
}

fn build_judgements_job(lp: &crate::watcher::LivePlay, is_mania: bool, sz: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let num_fmt = |color: Color32| TextFormat {
        font_id: FontId::new(sz, FontFamily::Name("bold".into())),
        color,
        ..TextFormat::default()
    };
    let sep_fmt = TextFormat {
        font_id: FontId::new(sz * 0.9, FontFamily::Proportional),
        color: DIM.gamma_multiply(0.55),
        ..TextFormat::default()
    };
    let miss_col = if lp.misses > 0 {
        Color32::from_rgb(0xf8, 0x71, 0x71)
    } else {
        Color32::from_rgb(0xf8, 0x71, 0x71).gamma_multiply(0.55)
    };
    let items: Vec<(u32, Color32)> = if is_mania {
        vec![
            (lp.geki, Color32::from_rgb(0x9b, 0xe8, 0xff)),
            (lp.n300, Color32::from_rgb(0xf6, 0xc4, 0x53)),
            (lp.katu, Color32::from_rgb(0x4a, 0xde, 0x80)),
            (lp.n100, Color32::from_rgb(0x60, 0xa5, 0xfa)),
            (lp.n50, Color32::from_rgb(0xc0, 0x84, 0xfc)),
            (lp.misses, miss_col),
        ]
    } else {
        vec![
            (lp.n300, Color32::from_rgb(0x60, 0xa5, 0xfa)),
            (lp.n100, Color32::from_rgb(0x4a, 0xde, 0x80)),
            (lp.n50, Color32::from_rgb(0xfb, 0xbf, 0x24)),
            (lp.misses, miss_col),
        ]
    };
    for (i, (val, col)) in items.into_iter().enumerate() {
        if i > 0 {
            job.append(" / ", 0.0, sep_fmt.clone());
        }
        job.append(&val.to_string(), 0.0, num_fmt(col));
    }
    job
}

fn build_kv_job(key: &str, val: &str, val_color: Color32, sz: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    if !key.is_empty() {
        job.append(
            key,
            0.0,
            TextFormat {
                font_id: FontId::new(sz * 0.9, FontFamily::Proportional),
                color: DIM,
                ..TextFormat::default()
            },
        );
    }
    job.append(
        val,
        0.0,
        TextFormat {
            font_id: FontId::new(sz, FontFamily::Name("bold".into())),
            color: val_color,
            ..TextFormat::default()
        },
    );
    job
}

/// Compact live telemetry bar shown during gameplay (and held on the results screen):
/// colour-coded judgements + live UR + MA ratio (mania) / max combo (standard).
fn render_live_strip(ui: &mut Ui, lp: &crate::watcher::LivePlay, is_mania: bool, rate: f64) -> egui::Response {
    let sz = theme::small() * 0.94;
    let judg_job = build_judgements_job(lp, is_mania, sz);
    let judg_tip = if is_mania {
        format!(
            "MAX (300g): {} · 300: {} · 200: {} · 100: {} · 50: {} · Miss: {}",
            lp.geki, lp.n300, lp.katu, lp.n100, lp.n50, lp.misses
        )
    } else {
        format!("300: {} · 100: {} · 50: {} · Miss: {}", lp.n300, lp.n100, lp.n50, lp.misses)
    };

    let ur_val = match lp.ur {
        Some(u) if u.is_finite() => format!("{u:.1}"),
        _ => "—".to_string(),
    };
    let ur_col = if lp.ur.is_some_and(f64::is_finite) { TEXT } else { DIM };
    let ur_job = build_kv_job("UR ", &ur_val, ur_col, sz);
    let ur_tip = match lp.ur {
        Some(u) if u.is_finite() => {
            let mut t = format!("Unstable Rate: {u:.2}");
            if let Some(raw) = lp.raw_ur.filter(|r| (r - u).abs() > 0.05) {
                t.push_str(&format!(" (raw {raw:.2} @ {rate:.2}×)"));
            }
            if let Some(m) = lp.mean_ms.filter(|m| m.is_finite()) {
                let side = if m < -0.5 { "early" } else if m > 0.5 { "late" } else { "centered" };
                t.push_str(&format!("\nMean offset: {m:+.2} ms ({side})"));
            }
            t
        }
        _ => "Unstable Rate (waiting for timed hits…)".to_string(),
    };

    let (ratio_job, ratio_tip) = if is_mania {
        let ma = format_ma_ratio(lp.geki, lp.n300);
        let ma_col = if lp.geki == 0 && lp.n300 == 0 {
            DIM
        } else if lp.n300 == 0 || f64::from(lp.geki) / f64::from(lp.n300) >= 3.0 {
            Color32::from_rgb(0x9b, 0xe8, 0xff)
        } else {
            TEXT
        };
        let rest = lp.katu + lp.n100 + lp.n50 + lp.misses;
        let pa = if rest > 0 {
            format!("{:.1}:1", f64::from(lp.geki + lp.n300) / f64::from(rest))
        } else if lp.geki + lp.n300 > 0 {
            "∞".to_string()
        } else {
            "—".to_string()
        };
        let exact = if lp.n300 > 0 {
            format!("{:.2}:1 ({} / {})", f64::from(lp.geki) / f64::from(lp.n300), lp.geki, lp.n300)
        } else {
            ma.clone()
        };
        (
            build_kv_job("MA ", &ma, ma_col, sz),
            format!("MA ratio (300g / 300): {exact}\nPA ratio (300g+300 / 200-Miss): {pa}"),
        )
    } else {
        (
            build_kv_job("", &format!("{}x", lp.max_combo), TEXT, sz),
            format!("Max combo: {}x", lp.max_combo),
        )
    };

    let frame = egui::Frame::new()
        .fill(Color32::from_black_alpha(78))
        .stroke(Stroke::new(px(1.0), theme::BORDER.gamma_multiply(0.45)))
        .corner_radius(px(5.0))
        .inner_margin(egui::Margin::symmetric(px(6.5) as i8, px(3.0) as i8));

    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        let judg_w = ui.fonts_mut(|f| f.layout_job(judg_job.clone())).size().x;
        let ur_w = ui.fonts_mut(|f| f.layout_job(ur_job.clone())).size().x;
        let ratio_w = ui.fonts_mut(|f| f.layout_job(ratio_job.clone())).size().x;
        let gap = px(7.0);
        let fits_one_row = judg_w + gap + ur_w + gap + ratio_w <= ui.available_width() + 0.5;

        if fits_one_row {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.add(egui::Label::new(judg_job).selectable(false)).on_hover_text(&judg_tip);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.add(egui::Label::new(ratio_job).selectable(false)).on_hover_text(&ratio_tip);
                    ui.add(egui::Label::new(ur_job).selectable(false)).on_hover_text(&ur_tip);
                });
            });
        } else {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = px(1.5);
                ui.add(egui::Label::new(judg_job).truncate().selectable(false)).on_hover_text(&judg_tip);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.add(egui::Label::new(ur_job).selectable(false)).on_hover_text(&ur_tip);
                    ui.add(egui::Label::new(ratio_job).selectable(false)).on_hover_text(&ratio_tip);
                });
            });
        }
    }).response
}

/// Render the live/result telemetry strip with smooth height expansion/collapse, clipping, and fade.
fn render_animated_live_strip(
    ui: &mut Ui,
    anim: &mut MiniAnim,
    live_strip: Option<(&crate::watcher::LivePlay, bool, f64)>,
) {
    let ease = anim.strip_ease();
    if ease <= 0.001 {
        return;
    }
    let payload = live_strip
        .map(|(lp, m, r)| (lp.clone(), m, r))
        .or_else(|| anim.last_strip.clone());
    let Some((lp, is_mania, rate)) = payload else {
        return;
    };
    let s = theme::scale().max(0.01);
    if ease >= 0.999 {
        ui.add_space(px(1.0));
        let r = render_live_strip(ui, &lp, is_mania, rate);
        let h_unscaled = r.rect.height() / s;
        if h_unscaled > 12.0 {
            anim.strip_h_unscaled = h_unscaled.clamp(18.0, 96.0);
        }
        return;
    }
    ui.add_space(px(1.0) * ease);
    let full_h = (anim.strip_h_unscaled * s).max(px(22.0));
    let vis_h = (full_h * ease).max(1.0);
    let (clip_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), vis_h), Sense::hover());
    let slide_y = -px(5.0) * (1.0 - ease);
    let child_rect = egui::Rect::from_min_size(
        egui::pos2(clip_rect.left(), clip_rect.top() + slide_y),
        Vec2::new(clip_rect.width(), full_h.max(px(64.0))),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(child_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(clip_rect.intersect(ui.clip_rect()));
    child.multiply_opacity(ease);
    let r = render_live_strip(&mut child, &lp, is_mania, rate);
    let h_unscaled = r.rect.height() / s;
    if h_unscaled > 12.0 {
        anim.strip_h_unscaled = h_unscaled.clamp(18.0, 96.0);
    }
}

/// osu!lazer mod category colour (`OsuColour.ForModType`) for an uppercase mod acronym.
pub fn mod_category_color(acronym: &str) -> Color32 {
    match acronym {
        // Difficulty Reduction (lime green)
        "EZ" | "NF" | "HT" | "DC" | "NR" => Color32::from_rgb(0xb2, 0xff, 0x66),
        // Difficulty Increase (coral red)
        "HR" | "SD" | "PF" | "DT" | "NC" | "HD" | "FL" | "FI" | "CO" | "AC" | "BL" | "ST" | "TC" => {
            Color32::from_rgb(0xff, 0x66, 0x66)
        }
        // Conversion (electric violet)
        "RD" | "MR" | "DA" | "CL" | "TP" | "AL" | "SG" | "DS" | "IN" | "CS" | "HO"
        | "1K" | "2K" | "3K" | "4K" | "5K" | "6K" | "7K" | "8K" | "9K" | "10K" => {
            Color32::from_rgb(0xa3, 0x7f, 0xff)
        }
        // Automation (sky blue)
        "AT" | "CN" | "RX" | "AP" | "SO" => Color32::from_rgb(0x66, 0xcc, 0xff),
        // Fun (vibrant magenta-pink)
        "WU" | "WD" | "MU" | "AS" | "TR" | "WG" | "SI" | "GR" | "DF" | "BR" | "AD" | "DP" | "BM" | "MG" | "RP" | "SY" | "FR" | "BU" | "SW" | "FF" => {
            Color32::from_rgb(0xff, 0x66, 0xaa)
        }
        // System (warm gold)
        "SV2" | "V2" | "TD" => Color32::from_rgb(0xf6, 0xc4, 0x53),
        // No Mod / unknown
        _ => DIM,
    }
}

/// Active selected mods as `(acronym, display_label)` pairs, always including the speed rate
/// on speed mods (`DT 1.50x`, `DT 1.20x`, `HT 0.75x`, `HT 0.90x`, `NC`, `DC`), and appending
/// a preview-rate badge (`1.15x*`) when rate preview is active.
pub fn active_mods_list(
    mods: Option<&[serde_json::Value]>,
    fallback: &str,
    rate: f64,
    preview_rate: Option<f64>,
) -> Vec<(String, String)> {
    let format_mod = |acronym: String, speed: Option<f64>| -> (String, String) {
        let label = match acronym.as_str() {
            "DT" | "NC" => {
                let r = speed.filter(|r| r.is_finite() && *r > 0.05).unwrap_or(1.5);
                format!("{acronym} {r:.2}x")
            }
            "HT" | "DC" => {
                let r = speed.filter(|r| r.is_finite() && *r > 0.05).unwrap_or(0.75);
                format!("{acronym} {r:.2}x")
            }
            _ => acronym.clone(),
        };
        (acronym, label)
    };

    let mut out: Vec<(String, String)> = mods
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let ac = m
                .get("acronym")
                .or(Some(m))
                .and_then(serde_json::Value::as_str)?
                .trim()
                .to_ascii_uppercase();
            if ac.is_empty() {
                return None;
            }
            let speed = m
                .get("settings")
                .and_then(|s| s.get("speed_change"))
                .and_then(serde_json::Value::as_f64);
            Some(format_mod(ac, speed))
        })
        .collect();

    if out.is_empty() {
        out = fallback
            .split(|c| c == '+' || c == ',' || c == ' ')
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            .map(|ac| format_mod(ac, None))
            .collect();
    }

    if out.is_empty() {
        out.push(("NM".to_string(), "NM".to_string()));
    }

    let has_speed_mod = out
        .iter()
        .any(|(ac, _)| matches!(ac.as_str(), "DT" | "NC" | "HT" | "DC"));

    if let Some(pr) = preview_rate {
        out.push(("PREVIEW".to_string(), format!("{pr:.2}x*")));
    } else if !has_speed_mod && (rate - 1.0).abs() > 0.004 {
        out.push(("RATE".to_string(), format!("{rate:.2}x")));
    }

    out
}

/// Split a floating-point value formatted to 2 decimals into `(integer_part, ".dd")`.
fn split_two_decimals(v: f64) -> (String, String) {
    let full = format!("{v:.2}");
    match full.split_once('.') {
        Some((a, b)) => (a.to_string(), format!(".{b}")),
        None => (full, String::new()),
    }
}

impl App {
    /// Scale the Mini HUD proportionally to its window size, flooring to 2.5% steps against
    /// the measured unscaled content height so text never clips past the window bounds.
    pub fn mini_scale(&self, window: Vec2) -> f32 {
        let (w, h) = crate::settings::MINI;
        let need_h = h.max(self.mini_need_h);
        let ratio = (window.x / w).min(window.y / need_h);
        ((ratio / 0.025).floor() * 0.025).clamp(0.45, 2.5)
    }

    /// Remember the user's Mini HUD size and position.
    pub fn track_mini(&mut self, ctx: &egui::Context) {
        let (size, outer, fullscreen, maximized, minimized) = ctx.input(|i| {
            let v = i.viewport();
            (i.viewport_rect().size(), v.outer_rect, v.fullscreen, v.maximized, v.minimized)
        });
        if fullscreen == Some(true) || maximized == Some(true) || minimized == Some(true) {
            return;
        }
        let (size, at) = ((size.x, size.y), outer.map(|o| (o.left(), o.top())));
        if size.0 > 1. && size != self.s.mini_win {
            self.s.mini_win = size;
            self.request_save();
        }
        if at.is_some() && at != self.s.mini_pos {
            self.s.mini_pos = at;
            self.request_save();
        }
    }

    /// Context menu shared across the Mini HUD window.
    fn mini_context_menu(&mut self, ui: &mut Ui, copy_target: Option<String>) {
        if let Some(txt) = copy_target {
            if ui.button("Copy “Artist - Title [Version]”").clicked() {
                self.copy(txt);
                ui.close();
            }
            ui.separator();
        }
        let mut above = self.s.keep_above;
        if ui.checkbox(&mut above, "Always on top").changed() {
            self.s.keep_above = above;
            self.request_save();
            let lvl = crate::windows::level(above);
            ui.ctx().send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::WindowLevel(lvl));
            ui.ctx().send_viewport_cmd_to(crate::windows::playlist_id(), egui::ViewportCommand::WindowLevel(lvl));
            ui.ctx().send_viewport_cmd_to(crate::windows::mini_id(), egui::ViewportCommand::WindowLevel(lvl));
        }
        if ui.checkbox(&mut self.s.black_bg, "Black background (OBS)").changed() {
            self.request_save();
        }
        ui.separator();
        if ui.button("Close Mini HUD").clicked() {
            self.s.mini_open = false;
            self.request_save();
            ui.close();
        }
    }

    fn mini_length(&self, a: &Analysis) -> Option<(String, String)> {
        let (t0, t1) = a.span?;
        let total = (t1 - t0).max(0.0) / 1000.0 / a.rate;
        if let Some(live) = self.live {
            let left = (t1 - live.max(t0)).max(0.0) / 1000.0 / a.rate;
            Some((
                format!("{} / {}", fmt::clock(left), fmt::clock(total)),
                format!("Time remaining / Total length ({}) at {:.2}×", fmt::clock(total), a.rate),
            ))
        } else {
            Some((
                fmt::clock(total),
                format!("Map length (first to last note) at {:.2}×", a.rate),
            ))
        }
    }

    fn mini_pp_block(&self, ui: &mut Ui, snap: Option<&LivePpSnapshot>, analysis: Option<&Analysis>) {
        // Right-aligned column; big numbers come from `stylized_hero` (always left-to-right "230 pp"),
        // and eyebrow rows place their right-most element first under `right_to_left`.
        ui.with_layout(Layout::top_down(Align::Max), |ui| {
            ui.spacing_mut().item_spacing.y = px(1.0);
            let Some(snap) = snap else {
                ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), px(16.0)), Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new("MAP PP").size(theme::small() * 0.88).color(DIM));
                });
                stylized_hero(
                    ui,
                    "…",
                    None,
                    Some(("pp", false)),
                    theme::body() * 2.50,
                    &[DIM],
                    "… pp".to_string(),
                );
                ui.add(egui::Label::new(RichText::new("reading PP…").size(theme::small()).color(DIM)).truncate());
                return;
            };
            let tip = pp_tooltip(snap);
            let pp_ease = self.mini_anim.pp_ease();
            let stops = self.mini_anim.current_stops();
            if let Some(live_pp) = snap.live_pp {
                let (badge, pill_col, with_dot) = if snap.in_play {
                    ("LIVE", PURPLE, true)
                } else {
                    ("PLAY", CONVERT, false)
                };
                // Visually reads: "97.82%  [● LIVE]" flush against the right edge
                ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), px(16.0)), Layout::right_to_left(Align::Center), |ui| {
                    ui.multiply_opacity(pp_ease);
                    ui.spacing_mut().item_spacing.x = px(5.0);
                    status_pill(ui, badge, pill_col, with_dot).on_hover_text(&tip);
                    if let Some(acc) = snap.live_acc {
                        ui.label(RichText::new(format!("{acc:.2}%")).size(theme::small()).color(TEXT.gamma_multiply(0.9)))
                            .on_hover_text(&tip);
                    }
                });

                // Big stylized live PP readout ("384 pp"), same hero size as MSD so baselines align
                let shown_pp = self.mini_anim.disp_pp.unwrap_or(live_pp);
                let pp_int = format!("{shown_pp:.0}");
                stylized_hero(
                    ui,
                    &pp_int,
                    None,
                    Some(("pp", false)),
                    theme::body() * 2.50,
                    &stops,
                    format!("{pp_int} pp"),
                )
                .on_hover_text(&tip);

                let misses = snap.hits.as_ref().map_or(0, |h| h.misses);
                let play_dan = if !snap.in_play {
                    analysis.zip(snap.live_acc).and_then(|(a, acc)| play_dan_for_acc(a, acc))
                } else {
                    None
                };
                ui.scope(|ui| {
                    ui.multiply_opacity(pp_ease);
                    if let Some((dan_txt, dan_tip)) = play_dan {
                        ui.add(
                            egui::Label::new(
                                RichText::new(dan_txt)
                                    .font(FontId::new(theme::small(), FontFamily::Name("bold".into())))
                                    .color(CONVERT),
                            )
                            .truncate(),
                        )
                        .on_hover_text(format!("{dan_tip}\n\n{tip}"));
                    } else {
                        let sub = match (snap.in_play, snap.if_fc_pp) {
                            (true, Some(proj)) if misses > 0 => format!("→ {proj:.0}pp · {misses}x"),
                            (true, Some(proj)) => format!("→ {proj:.0}pp · FC"),
                            _ => format!("SS {:.0}pp", snap.ss_pp),
                        };
                        ui.add(egui::Label::new(RichText::new(sub).size(theme::small()).color(DIM)).truncate())
                            .on_hover_text(&tip);
                    }
                });
            } else {
                // Visually reads: "[SS]  MAP PP" flush against the right edge
                ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), px(16.0)), Layout::right_to_left(Align::Center), |ui| {
                    ui.multiply_opacity(pp_ease);
                    ui.spacing_mut().item_spacing.x = px(5.0);
                    ui.label(RichText::new("MAP PP").size(theme::small() * 0.88).color(DIM)).on_hover_text(&tip);
                    status_pill(ui, "SS", ACCENT, false).on_hover_text(&tip);
                });

                let shown_pp = self.mini_anim.disp_pp.unwrap_or(snap.ss_pp);
                let pp_int = format!("{shown_pp:.0}");
                stylized_hero(
                    ui,
                    &pp_int,
                    None,
                    Some(("pp", false)),
                    theme::body() * 2.50,
                    &stops,
                    format!("{pp_int} pp"),
                )
                .on_hover_text(&tip);

                ui.scope(|ui| {
                    ui.multiply_opacity(pp_ease);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("98% {:.0} · 95% {:.0}", snap.pp_98, snap.pp_95))
                                .size(theme::small())
                                .color(DIM),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&tip);
                });
            }
        });
    }

    fn render_mod_eyebrow(&self, ui: &mut Ui, fallback_mods: &str, rate: f64) {
        ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), px(16.0)), Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = px(3.5);
            let mods = active_mods_list(self.obs.mods.as_deref(), fallback_mods, rate, self.preview_rate);
            let max_x = ui.max_rect().right();
            let font = FontId::new(theme::small() * 0.84, FontFamily::Name("bold".into()));
            for (idx, (ac, label)) in mods.iter().enumerate() {
                let g = ui.fonts_mut(|f| f.layout_no_wrap(label.clone(), font.clone(), Color32::WHITE));
                let need = galley_ink_rect(&g).width() + px(10.0);
                if idx > 0 && ui.cursor().left() + need > max_x {
                    let rem = mods.len() - idx;
                    ui.label(RichText::new(format!("+{rem}")).size(theme::small() * 0.84).color(DIM));
                    break;
                }
                let col = match ac.as_str() {
                    "PREVIEW" | "RATE" => ACCENT,
                    other => mod_category_color(other),
                };
                status_pill(ui, label, col, false);
            }
        });
    }

    fn mini_msd_block(&self, ui: &mut Ui, a: &Analysis, active_pp: Option<&LivePpSnapshot>) {
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = px(1.0);
            if let Some(msd) = a.dan_report.as_ref().and_then(|r| r.msd.as_ref()) {
                let val = msd.overall;
                let cols = msd_colours(val);
                let tip = msd_tooltip(msd);
                let dom = msd.dominant_skill();
                let dom_label = match dom {
                    "jumpstream" => "Jumpstream",
                    "handstream" => "Handstream",
                    "jackspeed" => "Jackspeed",
                    "chordjack" => "Chordjack",
                    "technical" => "Tech",
                    "stamina" => "Stamina",
                    _ => "Stream",
                };
                self.render_mod_eyebrow(ui, &a.mods, a.rate);

                let (int_part, frac_part) = split_two_decimals(val);
                stylized_hero(
                    ui,
                    &int_part,
                    Some(&frac_part),
                    Some(("MSD", true)),
                    theme::body() * 2.50,
                    &cols,
                    format!("{val:.2} MSD"),
                )
                .on_hover_text(&tip);

                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{dom_label} {:.1}", msd.get(dom)))
                            .size(theme::small())
                            .color(DIM),
                    )
                    .truncate(),
                )
                .on_hover_text(&tip);
            } else if a.std_report.is_some() || a.keys != 4 {
                let sr = active_pp.map(|s| s.stars).or(a.osu_stars).unwrap_or(a.overall);
                self.render_mod_eyebrow(ui, &a.mods, a.rate);
                let (int_part, frac_part) = split_two_decimals(sr);
                let cols = sr_colours(sr);
                stylized_hero(
                    ui,
                    &int_part,
                    Some(&frac_part),
                    Some(("★", false)),
                    theme::body() * 2.50,
                    &cols,
                    format!("{sr:.2}★"),
                )
                .on_hover_text(if a.std_report.is_some() {
                    "osu!standard star rating (color scales with difficulty)."
                } else {
                    "osu! star rating (MinaCalc MSD applies to 4K mania)."
                });
                let sub = match &a.std_report {
                    Some(rep) if !rep.primary_skill.is_empty() => rep.primary_skill.clone(),
                    Some(_) => "osu!std".to_string(),
                    None => format!("{}K", a.keys),
                };
                ui.add(egui::Label::new(RichText::new(sub).size(theme::small()).color(DIM)).truncate());
            } else {
                self.render_mod_eyebrow(ui, &a.mods, a.rate);
                stylized_hero(
                    ui,
                    "—",
                    None,
                    Some(("MSD", true)),
                    theme::body() * 2.50,
                    &[DIM],
                    "— MSD".to_string(),
                )
                .on_hover_text("MinaCalc MSD unavailable (place msd.exe in tools/bin/).");
                if let Some(sr) = a.osu_stars {
                    theme::dim_small(ui, format!("{sr:.2}★"));
                }
            }
        });
    }

    /// Render the compact Mini HUD window contents.
    pub fn mini_ui(&mut self, ui: &mut Ui) {
        let analysis = self.analysis().cloned();
        let bg = self.backdrop.current_texture().cloned();
        let copy_txt = analysis.as_ref().map(|a| crate::mainview::search_text(a));
        let active_pp = self.live_pp.as_ref().filter(|s| self.obs.path.as_ref() == Some(&s.path)).cloned();

        // Advance Mini HUD transition animation (song select <-> live play <-> result screen)
        let (_, eff_rate_now, _) = self.effective();
        let live_strip_now: Option<(crate::watcher::LivePlay, bool, f64)> = if self.preview_rate.is_some() {
            None
        } else {
            active_pp
                .as_ref()
                .and_then(|s| s.hits.as_ref())
                .or(self.live_play.as_ref())
                .map(|lp| {
                    let is_mania = active_pp
                        .as_ref()
                        .map_or(analysis.as_ref().is_none_or(|a| a.std_report.is_none()), |s| s.is_mania);
                    let rate = active_pp
                        .as_ref()
                        .map_or(analysis.as_ref().map_or(eff_rate_now, |a| a.rate), |s| s.rate);
                    (lp.clone(), is_mania, rate)
                })
        };
        let strip_ref = live_strip_now.as_ref().map(|(lp, m, r)| (lp, *m, *r));
        self.mini_anim
            .step(Instant::now(), active_pp.as_ref(), strip_ref, self.obs.path.as_ref());
        let animating = self.mini_anim.is_animating(live_strip_now.is_some(), active_pp.as_ref());

        // Darken the card slightly more so big numbers and right-side text pop over bright map backgrounds.
        let mini_card_frame = egui::Frame::new()
            .fill(Color32::from_rgba_premultiplied(0x16, 0x05, 0x05, 232))
            .stroke(Stroke::new(1.0, theme::BORDER.gamma_multiply(0.75)))
            .corner_radius(px(f32::from(theme::RADIUS) + 3.0))
            .inner_margin(egui::Margin::symmetric(px(10.0) as i8, px(7.0) as i8));

        ui.spacing_mut().item_spacing.y = px(3.0);
        let resp = theme::card_with_bg(ui, mini_card_frame, bg.as_ref(), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = px(3.5);

            if let Some(a) = &analysis {
                // 1. Header: Title + Difficulty Name (full card width)
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = px(0.5);
                    let title = if a.title.is_empty() { "?" } else { a.title.as_str() };
                    let t_lbl = ui.add(
                        egui::Label::new(
                            RichText::new(title)
                                .font(FontId::new(theme::body() * 1.1, FontFamily::Name("bold".into())))
                                .color(TEXT),
                        )
                        .truncate()
                        .sense(Sense::click()),
                    );
                    let d_lbl = ui.add(
                        egui::Label::new(
                            RichText::new(format!("[{}]", a.version))
                                .size(theme::small())
                                .color(DIM),
                        )
                        .truncate()
                        .sense(Sense::click()),
                    );
                    let full_tip = format!("{} - {} [{}]\nClick to copy", a.artist, title, a.version);
                    for r in [t_lbl, d_lbl] {
                        let r = r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&full_tip);
                        if r.clicked() {
                            self.copy(crate::mainview::search_text(a));
                        }
                    }
                });

                // 2. Hero row: Stylized big MSD (left) + Stylized live PP reader (right), top-aligned on the same row
                ui.add_space(px(1.0));
                let full_w = ui.available_width();
                ui.allocate_ui_with_layout(Vec2::new(full_w, 0.0), Layout::left_to_right(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.x = px(6.0);
                    let left_w = (full_w * 0.54).max(px(96.0));
                    ui.allocate_ui(Vec2::new(left_w, 0.0), |ui| {
                        self.mini_msd_block(ui, a, active_pp.as_ref());
                    });
                    let right_w = ui.available_width().max(px(72.0));
                    ui.allocate_ui(Vec2::new(right_w, 0.0), |ui| {
                        self.mini_pp_block(ui, active_pp.as_ref(), Some(a));
                    });
                });

                // 3. Live gameplay telemetry bar (judgements, UR, ratio) with smooth expand/collapse animation
                render_animated_live_strip(ui, &mut self.mini_anim, strip_ref);

                // 4. Divider + Bottom info strip: Reform ISOR dan (text) · Length · LN % · LN dan (only if NOT reference)
                ui.add_space(px(1.0));
                let sep_rect = ui.allocate_exact_size(Vec2::new(ui.available_width(), px(1.0)), Sense::hover()).0;
                ui.painter().rect_filled(sep_rect, 0.0, theme::BORDER.gamma_multiply(0.6));
                ui.add_space(px(1.5));

                let reform_tint = Color32::from_rgb(0x7c, 0xb8, 0xff);
                let mut items: Vec<(String, FontId, Color32, String)> = Vec::new();
                if let Some(r) = &a.dan_report {
                    if let Some((text, tip)) = reform_isor_text(r) {
                        items.push((text, FontId::new(theme::body() * 0.94, FontFamily::Name("bold".into())), reform_tint, tip));
                    }
                } else if let Some(d7) = &a.dan_7k {
                    items.push((
                        format!("{} ({})", d7.label, d7.sublevel),
                        FontId::new(theme::body() * 0.94, FontFamily::Name("bold".into())),
                        PURPLE,
                        format!("7K Dan Estimate: {} · {} (Tier {:.2})", d7.label, d7.sublevel, d7.dp),
                    ));
                }
                if let Some((len_txt, len_tip)) = self.mini_length(a) {
                    items.push((len_txt, FontId::proportional(theme::body() * 0.92), TEXT, len_tip));
                }
                if a.std_report.is_none() {
                    let ln_pct = 100.0 * a.ln_notes / a.notes.max(1) as f64;
                    items.push((
                        format!("LN {ln_pct:.0}%"),
                        FontId::proportional(theme::body() * 0.92),
                        DIM,
                        format!("{:.0} long notes of {} total notes", a.ln_notes, a.notes),
                    ));
                    if let Some(r) = &a.dan_report {
                        if let Some((ln_txt, ln_tip)) = ln_dan_if_not_reference(r) {
                            items.push((ln_txt, FontId::new(theme::body() * 0.94, FontFamily::Name("bold".into())), CONVERT, ln_tip));
                        }
                    }
                }

                // Pack items into clean atomic rows so individual badges never split mid-label
                // and separators never dangle at the end of a wrapped line.
                let sep_font = FontId::proportional(theme::small());
                let sep_col = DIM.gamma_multiply(0.75);
                let sep_w = ui.fonts_mut(|f| f.layout_no_wrap(" · ".to_string(), sep_font.clone(), sep_col)).size().x;
                let max_w = ui.available_width();
                let mut rows: Vec<Vec<usize>> = Vec::new();
                let mut cur_w = 0.0_f32;
                for (i, (text, font, col, _)) in items.iter().enumerate() {
                    let w = ui.fonts_mut(|f| f.layout_no_wrap(text.clone(), font.clone(), *col)).size().x;
                    if let Some(row) = rows.last_mut().filter(|_| cur_w + sep_w + w <= max_w + 0.5) {
                        row.push(i);
                        cur_w += sep_w + w;
                    } else {
                        rows.push(vec![i]);
                        cur_w = w;
                    }
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = px(1.5);
                    for row in rows {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            for (pos, idx) in row.into_iter().enumerate() {
                                if pos > 0 {
                                    ui.add(egui::Label::new(RichText::new(" · ").font(sep_font.clone()).color(sep_col)).extend());
                                }
                                let (text, font, col, tip) = &items[idx];
                                ui.add(egui::Label::new(RichText::new(text).font(font.clone()).color(*col)).extend())
                                    .on_hover_text(tip);
                            }
                        });
                    }
                });
            } else if let Some(p) = &self.pending {
                // Mirror the exact vertical structure of the loaded state so the card height never jumps.
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = px(0.5);
                    let title = if p.title.is_empty() { "?" } else { p.title.as_str() };
                    ui.add(
                        egui::Label::new(
                            RichText::new(title)
                                .font(FontId::new(theme::body() * 1.1, FontFamily::Name("bold".into())))
                                .color(TEXT),
                        )
                        .truncate(),
                    );
                    ui.add(egui::Label::new(RichText::new(format!("[{}]", p.version)).size(theme::small()).color(DIM)).truncate());
                });

                ui.add_space(px(1.0));
                let (_, eff_rate, _) = self.effective();
                let full_w = ui.available_width();
                ui.allocate_ui_with_layout(Vec2::new(full_w, 0.0), Layout::left_to_right(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.x = px(6.0);
                    let left_w = (full_w * 0.54).max(px(96.0));
                    ui.allocate_ui(Vec2::new(left_w, 0.0), |ui| {
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = px(1.0);
                            self.render_mod_eyebrow(ui, "", eff_rate);
                            stylized_hero(
                                ui,
                                "…",
                                None,
                                Some(("MSD", true)),
                                theme::body() * 2.50,
                                &[DIM],
                                "… MSD".to_string(),
                            );
                            ui.add(egui::Label::new(RichText::new("Calculating…").size(theme::small()).color(DIM)).truncate());
                        });
                    });
                    let right_w = ui.available_width().max(px(72.0));
                    ui.allocate_ui(Vec2::new(right_w, 0.0), |ui| {
                        self.mini_pp_block(ui, active_pp.as_ref(), None);
                    });
                });

                render_animated_live_strip(ui, &mut self.mini_anim, strip_ref);

                ui.add_space(px(1.0));
                let sep_rect = ui.allocate_exact_size(Vec2::new(ui.available_width(), px(1.0)), Sense::hover()).0;
                ui.painter().rect_filled(sep_rect, 0.0, theme::BORDER.gamma_multiply(0.6));
                ui.add_space(px(1.5));

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(px(0.0), px(1.5));
                    ui.label(
                        RichText::new("Calculating dan & stats…")
                            .size(theme::body() * 0.94)
                            .color(DIM),
                    );
                });
            } else {
                ui.label(
                    RichText::new("OsuLens · Mini HUD")
                        .font(FontId::new(theme::body() * 1.05, FontFamily::Name("bold".into())))
                        .color(TEXT),
                );
                ui.add_space(px(6.0));
                ui.horizontal(|ui| {
                    ui.label(RichText::new("–").font(FontId::new(theme::body() * 2.2, FontFamily::Name("bold".into()))).color(theme::BORDER));
                    theme::dim(ui, "Select a map in osu!");
                });
            }
        });
        resp.response.context_menu(|ui| self.mini_context_menu(ui, copy_txt));

        // Measure the true unscaled height (card + outer CentralPanel margins) so `mini_scale`
        // automatically scales content down if needed and text never clips out of the window.
        // While animating, track height smoothly in both directions and keep repainting the Mini
        // HUD viewport; once settled, only shrink when the layout signature changes to avoid oscillation.
        let s = theme::scale();
        let mut need_repaint = animating;
        if s > 0.0 {
            use std::hash::{Hash, Hasher};
            let win = ui.ctx().input(|i| i.content_rect().size());
            let has_live_strip = live_strip_now.is_some() || self.mini_anim.strip_t > 0.0;
            let mut h = std::collections::hash_map::DefaultHasher::new();
            self.obs.path.hash(&mut h);
            analysis.is_some().hash(&mut h);
            self.pending.is_some().hash(&mut h);
            has_live_strip.hash(&mut h);
            self.live.is_some().hash(&mut h);
            (win.x.round() as i32, win.y.round() as i32).hash(&mut h);
            let layout_key = h.finish();
            let layout_changed = layout_key != self.mini_layout_key;
            if layout_changed {
                self.mini_layout_key = layout_key;
            }
            let measured = resp.response.rect.height() / s + 18.0;
            let update_h = if animating {
                measured > 10.0 && (measured - self.mini_need_h).abs() > 0.5
            } else {
                measured > 10.0
                    && (measured > self.mini_need_h + 1.5
                        || (layout_changed && (measured - self.mini_need_h).abs() > 1.5))
            };
            if update_h {
                self.mini_need_h = measured;
                need_repaint = true;
            }
        }
        if need_repaint {
            ui.ctx().request_repaint_of(ui.ctx().viewport_id());
        }
    }
}

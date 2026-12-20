//! Embedded dan badge images from Dan-Overlay / mania-tracker.com:
//! - Reform Alpha–Kappa (`assets/dans/reform/11-alpha.png` .. `20-kappa.png`)
//! - Dan Celestial (`assets/dans/celestial/*.png`)
//! - Dan Signicial (`assets/dans/signicial/*.png`)
//!
//! Decoded lazily on first use into `egui::TextureHandle` and cached in `ctx.data`,
//! matching `theme::mod_sprites`.

use eframe::egui::{self, Color32, TextureHandle, TextureOptions, Ui, Vec2};
use std::collections::HashMap;
use std::sync::Arc;

fn asset_bytes(key: &str) -> Option<&'static [u8]> {
    Some(match key {
        // Reform Alpha–Kappa
        "reform:Alpha" => include_bytes!("../assets/dans/reform/11-alpha.png"),
        "reform:Beta" => include_bytes!("../assets/dans/reform/12-beta.png"),
        "reform:Gamma" => include_bytes!("../assets/dans/reform/13-gamma.png"),
        "reform:Delta" => include_bytes!("../assets/dans/reform/14-delta.png"),
        "reform:Epsilon" => include_bytes!("../assets/dans/reform/15-epsilon.png"),
        "reform:Zeta" => include_bytes!("../assets/dans/reform/16-zeta.png"),
        "reform:Eta" => include_bytes!("../assets/dans/reform/17-eta.png"),
        "reform:Theta" => include_bytes!("../assets/dans/reform/18-theta.png"),
        "reform:Iota" => include_bytes!("../assets/dans/reform/19-iota.png"),
        "reform:Kappa" => include_bytes!("../assets/dans/reform/20-kappa.png"),

        // Dan Celestial (7 tiers)
        "celestial:Beginner" => include_bytes!("../assets/dans/celestial/Beginner.png"),
        "celestial:Intermediate" => include_bytes!("../assets/dans/celestial/Intermediate.png"),
        "celestial:Expert" => include_bytes!("../assets/dans/celestial/Expert.png"),
        "celestial:Mastery" => include_bytes!("../assets/dans/celestial/Mastery.png"),
        "celestial:Ascension" => include_bytes!("../assets/dans/celestial/Ascension.png"),
        "celestial:Transcendence" => include_bytes!("../assets/dans/celestial/Transcendence.png"),
        "celestial:Singularity" => include_bytes!("../assets/dans/celestial/Singularity.png"),

        // Dan Signicial (18 stages)
        "signicial:I" => include_bytes!("../assets/dans/signicial/Stage1icon.png"),
        "signicial:II" => include_bytes!("../assets/dans/signicial/Stage2icon.png"),
        "signicial:III" => include_bytes!("../assets/dans/signicial/Stage3icon.png"),
        "signicial:IV" => include_bytes!("../assets/dans/signicial/Stage4icon.png"),
        "signicial:V" => include_bytes!("../assets/dans/signicial/Stage5icon.png"),
        "signicial:VI" => include_bytes!("../assets/dans/signicial/Stage6icon.png"),
        "signicial:VII" => include_bytes!("../assets/dans/signicial/Stage7icon.png"),
        "signicial:VIII" => include_bytes!("../assets/dans/signicial/Stage8icon.png"),
        "signicial:IX" => include_bytes!("../assets/dans/signicial/Stage9icon.png"),
        "signicial:X" => include_bytes!("../assets/dans/signicial/Stage10icon.png"),
        "signicial:XI" => include_bytes!("../assets/dans/signicial/Stage11icon.png"),
        "signicial:XII" => include_bytes!("../assets/dans/signicial/Stage12icon.png"),
        "signicial:XIII" => include_bytes!("../assets/dans/signicial/Stage13icon.png"),
        "signicial:XIV" => include_bytes!("../assets/dans/signicial/Stage14icon.png"),
        "signicial:LastStage" => include_bytes!("../assets/dans/signicial/Stage15icon.png"),
        "signicial:ExtraStageI" => include_bytes!("../assets/dans/signicial/EX1icon.png"),
        "signicial:ExtraStageII" => include_bytes!("../assets/dans/signicial/EtaIcon.png"),
        "signicial:ExtraStageIII" => include_bytes!("../assets/dans/signicial/ThetaIcon.png"),

        _ => return None,
    })
}

fn load_texture(ctx: &egui::Context, key: &str) -> Option<TextureHandle> {
    let bytes = asset_bytes(key)?;
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(ctx.load_texture(
        format!("dan-icon-{key}"),
        egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()),
        TextureOptions::LINEAR,
    ))
}

fn texture_for(ctx: &egui::Context, key: &str) -> Option<TextureHandle> {
    let id = egui::Id::unique("dan-icons-cache");
    if let Some(map) = ctx.data(|d| d.get_temp::<Arc<std::sync::Mutex<HashMap<String, Option<TextureHandle>>>>>(id)) {
        let mut guard = map.lock().unwrap();
        if let Some(hit) = guard.get(key) {
            return hit.clone();
        }
        let tex = load_texture(ctx, key);
        guard.insert(key.to_string(), tex.clone());
        return tex;
    }
    let tex = load_texture(ctx, key);
    let mut initial = HashMap::new();
    initial.insert(key.to_string(), tex.clone());
    ctx.data_mut(|d| d.insert_temp(id, Arc::new(std::sync::Mutex::new(initial))));
    tex
}

/// Draw a dan badge image (preserving aspect ratio inside `slot_size`), or a compact
/// tinted pill / Shoegazer vector emblem when that tier has no bundled PNG.
pub fn badge(ui: &mut Ui, icon_key: Option<&str>, fallback: &str, tint: Color32, height: f32) -> egui::Response {
    badge_with_mark(ui, icon_key, fallback, "", tint, height)
}

/// Draw a dan badge with an optional superscript tier modifier (`--`, `-`, `+`, `++`)
/// styled like mania-tracker.com (`9++`, `9+`, `9`, `9-`, `9--`).
pub fn badge_with_mark(
    ui: &mut Ui,
    icon_key: Option<&str>,
    fallback: &str,
    mark: &str,
    tint: Color32,
    height: f32,
) -> egui::Response {
    let icon_w = height * 1.35;
    let mark_w = if mark.is_empty() { 0. } else { height * 0.72 };
    let total_w = icon_w + mark_w;
    let (full_rect, resp) = ui.allocate_exact_size(Vec2::new(total_w, height), egui::Sense::hover());
    let slot = egui::Rect::from_min_size(full_rect.min, Vec2::new(icon_w, height));

    if let Some(tex) = icon_key.and_then(|k| texture_for(ui.ctx(), k)) {
        let raw = tex.size_vec2();
        let aspect = if raw.y > 0. { raw.x / raw.y } else { 1. };
        let draw = Vec2::new((height * aspect).min(icon_w), height);
        let img_rect = egui::Rect::from_center_size(slot.center(), draw);
        ui.painter().image(
            tex.id(),
            img_rect,
            egui::Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(1., 1.)),
            Color32::WHITE,
        );
    } else if let Some(stage) = icon_key.and_then(|k| k.strip_prefix("reform:")) {
        draw_reform_placeholder(ui, slot, stage);
    } else if let Some(stage) = icon_key.and_then(|k| k.strip_prefix("shoegazer:")) {
        draw_shoegazer_placeholder(ui, slot, stage, tint);
    } else if let Some(stage) = icon_key.and_then(|k| k.strip_prefix("ln:")) {
        draw_ln_placeholder(ui, slot, stage, tint);
    } else {
        let pill = egui::Rect::from_center_size(slot.center(), Vec2::new(icon_w, (height - 1.).max(10.)));
        ui.painter().rect_filled(pill, 3., tint.gamma_multiply(0.28));
        ui.painter().rect_stroke(pill, 3., egui::Stroke::new(1., tint.gamma_multiply(0.65)), egui::StrokeKind::Inside);
        ui.painter().text(
            pill.center(),
            egui::Align2::CENTER_CENTER,
            fallback,
            egui::FontId::proportional((height * 0.58).max(8.)),
            Color32::WHITE,
        );
    }

    if !mark.is_empty() {
        let color = if mark.contains('+') {
            Color32::from_rgb(0xff, 0xe3, 0x99) // bright warm gold for + / ++
        } else {
            Color32::from_rgb(0xc9, 0xd6, 0xdf) // cool silver-ivory for - / --
        };
        let font = egui::FontId::new((height * 0.56).max(8.), egui::FontFamily::Name("bold".into()));
        let anchor = egui::pos2(slot.right() + 1., slot.top() + height * 0.04);
        // Subtle dark drop shadow so the mark pops clearly over any card/background
        ui.painter().text(
            egui::pos2(anchor.x + 1., anchor.y + 1.),
            egui::Align2::LEFT_TOP,
            mark,
            font.clone(),
            Color32::from_black_alpha(190),
        );
        ui.painter().text(anchor, egui::Align2::LEFT_TOP, mark, font, color);
    }

    resp
}

fn parse_tier_num(stage: &str) -> u8 {
    let digits: String = stage.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().unwrap_or(1).clamp(1, 10)
}

/// Custom progressive placeholder badges for Reform 1st–10th (leading visually into Alpha–Kappa PNGs).
fn draw_reform_placeholder(ui: &mut Ui, rect: egui::Rect, stage: &str) {
    let n = parse_tier_num(stage);
    let c = rect.center();
    let h = rect.height();
    let p = ui.painter();
    let (bg, rim, text_col, glow, stroke_w) = match n {
        1..=3 => (
            Color32::from_rgb(0x23, 0x26, 0x2e),
            Color32::from_rgb(0x78, 0x82, 0x94),
            Color32::from_rgb(0xd4, 0xda, 0xe6),
            None,
            1.0,
        ),
        4..=6 => (
            Color32::from_rgb(0x1b, 0x2c, 0x3b),
            Color32::from_rgb(0x5f, 0xa8, 0xd3),
            Color32::from_rgb(0xe8, 0xf4, 0xfc),
            Some(Color32::from_rgba_unmultiplied(0x5f, 0xa8, 0xd3, 35)),
            1.2,
        ),
        7..=8 => (
            Color32::from_rgb(0x1f, 0x25, 0x47),
            Color32::from_rgb(0x7f, 0x9c, 0xff),
            Color32::WHITE,
            Some(Color32::from_rgba_unmultiplied(0x7f, 0x9c, 0xff, 55)),
            1.35,
        ),
        _ => (
            Color32::from_rgb(0x2a, 0x21, 0x40),
            Color32::from_rgb(0xd4, 0xb4, 0x6a),
            Color32::from_rgb(0xff, 0xf3, 0xc4),
            Some(Color32::from_rgba_unmultiplied(0xd4, 0xb4, 0x6a, 65)),
            1.5,
        ),
    };
    let box_rect = egui::Rect::from_center_size(c, Vec2::new(h * 1.18, (h - 2.).max(12.)));
    if let Some(g) = glow {
        p.rect_filled(box_rect.expand(1.5), 5., g);
    }
    p.rect_filled(box_rect, 4., bg);
    p.rect_stroke(box_rect, 4., egui::Stroke::new(stroke_w, rim), egui::StrokeKind::Inside);
    if n >= 7 {
        p.rect_stroke(box_rect.shrink(2.), 2.5, egui::Stroke::new(0.8, rim.gamma_multiply(0.45)), egui::StrokeKind::Inside);
    }
    if n >= 9 {
        // Pre-Alpha corner accent pips
        let off = 2.5;
        for pt in [
            egui::pos2(box_rect.left() + off, box_rect.top() + off),
            egui::pos2(box_rect.right() - off, box_rect.top() + off),
        ] {
            p.circle_filled(pt, 1.3, rim);
        }
    }
    p.text(
        c,
        egui::Align2::CENTER_CENTER,
        n.to_string(),
        egui::FontId::new((h * 0.56).max(8.), egui::FontFamily::Name("bold".into())),
        text_col,
    );
}

/// Custom vector placeholder emblems for Dan Shoegazer tiers (no bundled PNGs in Dan-Overlay).
fn draw_shoegazer_placeholder(ui: &mut Ui, rect: egui::Rect, stage: &str, tint: Color32) {
    let c = rect.center();
    let r = (rect.height() * 0.44).max(5.);
    let p = ui.painter();
    match stage {
        "Luminal" => {
            // Glowing 4-point starburst emblem (4 triangles around center)
            let outer = r * 1.08;
            let inner = r * 0.34;
            p.circle_filled(c, r * 0.88, tint.gamma_multiply(0.18));
            let ring: Vec<egui::Pos2> = (0..8)
                .map(|i| {
                    let a = i as f32 * std::f32::consts::FRAC_PI_4 - std::f32::consts::FRAC_PI_2;
                    let d = if i % 2 == 0 { outer } else { inner };
                    egui::pos2(c.x + a.cos() * d, c.y + a.sin() * d)
                })
                .collect();
            let fill = tint.gamma_multiply(0.92);
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(c, Color32::WHITE);
            for &pt in &ring {
                mesh.colored_vertex(pt, fill);
            }
            for i in 0..8u32 {
                mesh.add_triangle(0, 1 + i, 1 + (i + 1) % 8);
            }
            p.add(egui::Shape::mesh(mesh));
        }
        "Tachyon" => {
            // Sleek velocity ring + inner diamond emblem
            p.circle_filled(c, r * 0.92, Color32::from_rgb(0x16, 0x3b, 0x45));
            p.circle_stroke(c, r * 0.92, egui::Stroke::new(1.4, tint));
            let d = r * 0.56;
            let pts = vec![
                egui::pos2(c.x, c.y - d),
                egui::pos2(c.x + d, c.y),
                egui::pos2(c.x, c.y + d),
                egui::pos2(c.x - d, c.y),
            ];
            p.add(egui::Shape::convex_polygon(pts, Color32::from_rgb(0x7c, 0xf2, 0xff), egui::Stroke::NONE));
        }
        _ => {
            // Progressive hexagonal badge for 1st–10th (calm slate-teal -> luminous cyan-teal)
            let n = parse_tier_num(stage);
            let (bg, rim, text_col, halo, stroke_w) = match n {
                1..=3 => (
                    Color32::from_rgb(0x1f, 0x2a, 0x2c),
                    Color32::from_rgb(0x63, 0x87, 0x8a),
                    Color32::from_rgb(0xd4, 0xe4, 0xe6),
                    false,
                    1.0,
                ),
                4..=6 => (
                    Color32::from_rgb(0x17, 0x32, 0x36),
                    Color32::from_rgb(0x4b, 0xb0, 0xb0),
                    Color32::from_rgb(0xe8, 0xfc, 0xfc),
                    false,
                    1.2,
                ),
                7..=8 => (
                    Color32::from_rgb(0x12, 0x38, 0x3e),
                    Color32::from_rgb(0x4f, 0xd1, 0xc5),
                    Color32::WHITE,
                    true,
                    1.35,
                ),
                _ => (
                    Color32::from_rgb(0x12, 0x40, 0x4a),
                    Color32::from_rgb(0x7c, 0xf2, 0xff),
                    Color32::WHITE,
                    true,
                    1.5,
                ),
            };
            if halo {
                p.circle_filled(c, r * 1.12, rim.gamma_multiply(0.16));
            }
            let pts: Vec<egui::Pos2> = (0..6)
                .map(|i| {
                    let a = i as f32 * std::f32::consts::TAU / 6. - std::f32::consts::FRAC_PI_2;
                    egui::pos2(c.x + a.cos() * r * 1.04, c.y + a.sin() * r)
                })
                .collect();
            p.add(egui::Shape::convex_polygon(pts, bg, egui::Stroke::new(stroke_w, rim)));
            if n >= 9 {
                p.circle_stroke(c, r * 0.72, egui::Stroke::new(0.8, rim.gamma_multiply(0.5)));
            }
            p.text(
                c,
                egui::Align2::CENTER_CENTER,
                n.to_string(),
                egui::FontId::new((rect.height() * 0.52).max(8.), egui::FontFamily::Name("bold".into())),
                text_col,
            );
        }
    }
}

/// Custom vector placeholder emblems for LN Course stages (no bundled PNGs in Dan-Overlay).
fn draw_ln_placeholder(ui: &mut Ui, rect: egui::Rect, stage: &str, _tint: Color32) {
    let c = rect.center();
    let r = (rect.height() * 0.44).max(5.);
    let p = ui.painter();
    match stage {
        "Yoake" | "Yuugure" | "Yoru" | "Yami" | "Yume" | "Yokaze" => {
            // Distinct night/twilight circular emblem per LN Course extra stage
            let (bg, accent, glyph) = match stage {
                "Yoake" => (Color32::from_rgb(0x4a, 0x26, 0x1a), Color32::from_rgb(0xff, 0xb8, 0x6c), "明"),
                "Yuugure" => (Color32::from_rgb(0x47, 0x1e, 0x2a), Color32::from_rgb(0xff, 0x85, 0x52), "暮"),
                "Yoru" => (Color32::from_rgb(0x16, 0x21, 0x3e), Color32::from_rgb(0x7c, 0xa8, 0xff), "夜"),
                "Yami" => (Color32::from_rgb(0x1c, 0x14, 0x29), Color32::from_rgb(0xb4, 0x8e, 0xad), "闇"),
                "Yume" => (Color32::from_rgb(0x2d, 0x1b, 0x3d), Color32::from_rgb(0xe8, 0x99, 0xdc), "夢"),
                _ => (Color32::from_rgb(0x12, 0x2c, 0x34), Color32::from_rgb(0x64, 0xdf, 0xdf), "風"),
            };
            p.circle_filled(c, r * 0.96, bg);
            p.circle_stroke(c, r * 0.96, egui::Stroke::new(1.3, accent.gamma_multiply(0.9)));
            p.text(
                c,
                egui::Align2::CENTER_CENTER,
                glyph,
                egui::FontId::proportional((rect.height() * 0.56).max(8.)),
                accent,
            );
        }
        _ => {
            // Progressive diamond emblem for LN Course 1st–10th (calm bronze-slate -> dawn gold into Yoake)
            let n = parse_tier_num(stage);
            let (bg, rim, text_col, halo, stroke_w) = match n {
                1..=3 => (
                    Color32::from_rgb(0x2a, 0x24, 0x22),
                    Color32::from_rgb(0x96, 0x84, 0x76),
                    Color32::from_rgb(0xe0, 0xd5, 0xcc),
                    false,
                    1.0,
                ),
                4..=6 => (
                    Color32::from_rgb(0x36, 0x28, 0x1c),
                    Color32::from_rgb(0xd4, 0xa3, 0x62),
                    Color32::from_rgb(0xfc, 0xee, 0xd8),
                    false,
                    1.2,
                ),
                7..=8 => (
                    Color32::from_rgb(0x40, 0x29, 0x1b),
                    Color32::from_rgb(0xf6, 0xc4, 0x53),
                    Color32::WHITE,
                    true,
                    1.35,
                ),
                _ => (
                    Color32::from_rgb(0x4a, 0x26, 0x1a),
                    Color32::from_rgb(0xff, 0xb8, 0x6c),
                    Color32::from_rgb(0xff, 0xf3, 0xd6),
                    true,
                    1.5,
                ),
            };
            if halo {
                p.circle_filled(c, r * 1.08, rim.gamma_multiply(0.18));
            }
            let pts = vec![
                egui::pos2(c.x, c.y - r * 0.98),
                egui::pos2(c.x + r * 1.04, c.y),
                egui::pos2(c.x, c.y + r * 0.98),
                egui::pos2(c.x - r * 1.04, c.y),
            ];
            p.add(egui::Shape::convex_polygon(pts, bg, egui::Stroke::new(stroke_w, rim)));
            if n >= 9 {
                // Dawn accent pips echoing Yoake
                p.circle_filled(egui::pos2(c.x, c.y - r * 0.98), 1.4, rim);
                p.circle_filled(egui::pos2(c.x, c.y + r * 0.98), 1.4, rim);
            }
            p.text(
                c,
                egui::Align2::CENTER_CENTER,
                n.to_string(),
                egui::FontId::new((rect.height() * 0.48).max(8.), egui::FontFamily::Name("bold".into())),
                text_col,
            );
        }
    }
}

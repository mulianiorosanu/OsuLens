//! osu!standard main view: clean, dark-glass cards matching OsuLens's visual style.
use crate::app::App;
use crate::fmt;
use crate::theme::{self, px, ACCENT, DIM, TEXT};
use crate::viewer::Analysis;
use eframe::egui::{
    self, Align, Color32, FontId, Layout, RichText, Sense, Shape, Stroke, Ui, Vec2,
};
use ms_std::StdReport;
use std::sync::Arc;

const AIM_COLOR: Color32 = Color32::from_rgb(0xf4, 0x72, 0xb6); // pink
const SPEED_COLOR: Color32 = Color32::from_rgb(0x38, 0xbd, 0xf8); // cyan
const FL_COLOR: Color32 = Color32::from_rgb(0xfb, 0xbf, 0x24); // amber
const CARD_GAP: f32 = 5.;

impl App {
    pub fn std_main_ui(&mut self, ui: &mut Ui, a: &Arc<Analysis>, rep: &Arc<StdReport>, foot: f32) {
        ui.spacing_mut().item_spacing.y = px(CARD_GAP);

        // Title card with background art scrim (reuses the mania title card).
        self.std_title_card(ui, a, rep);

        // Hero rating + effective stats + strain timeline card.
        let hero = theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = px(4.);
            self.std_head(ui, rep);
            self.std_stats_row(ui, rep);

            if !self.s.display.std.compact && self.s.display.timeline && !rep.timeline.is_empty() {
                let reserved = foot
                    + if self.s.display.std.show_breakdown { px(132.) + px(CARD_GAP) } else { 0. }
                    + if self.s.display.std.show_pp { px(96.) + px(CARD_GAP) } else { 0. }
                    + if self.std_result.as_ref().is_some_and(|r| r.path == a.path) { px(104.) + px(CARD_GAP) } else { 0. };
                let height = (ui.available_height() - reserved).clamp(px(48.), px(100.));
                self.std_timeline(ui, rep, height);
            }
        });
        let mut changed = false;
        hero.response.context_menu(|ui| {
            changed |= ui.checkbox(&mut self.s.display.std.compact, "Compact mode (OBS)").changed();
            ui.separator();
            changed |= ui.checkbox(&mut self.s.display.timeline, "Strain timeline").changed();
            changed |= ui.checkbox(&mut self.s.display.std.show_breakdown, "Difficulty Breakdown").changed();
            changed |= ui.checkbox(&mut self.s.display.std.show_pp, "FC PP Milestones").changed();
        });
        if changed {
            self.request_save();
        }

        let start_y = ui.cursor().top();
        if !self.s.display.std.compact {
            // Difficulty breakdown & skillset chips card.
            if self.s.display.std.show_breakdown {
                self.std_breakdown_card(ui, rep);
            }

            // PP milestones card.
            if self.s.display.std.show_pp {
                self.std_pp_card(ui, rep);
            }
        }

        // Post-play result card (when a standard play on this map has finished).
        if let Some(res) = self.std_result.clone().filter(|r| r.path == a.path) {
            self.std_result_card(ui, &res);
        }
        let s = theme::scale();
        if s > 0. {
            let measured = (ui.cursor().top() - start_y) / s;
            if measured >= 0. && (measured - self.std_extra_h).abs() > 4. {
                self.std_extra_h = measured;
                ui.ctx().request_repaint();
            }
        }
    }

    fn std_title_card(&mut self, ui: &mut Ui, a: &Arc<Analysis>, rep: &StdReport) {
        let d = self.s.display.clone();
        if !(d.title || d.version || d.info) {
            return;
        }
        let bg = self.backdrop.current_texture().cloned();
        theme::card_with_bg(ui, theme::card_frame(theme::CARD), bg.as_ref(), |ui| {
            ui.spacing_mut().item_spacing.y = px(3.);
            ui.set_width(ui.available_width());
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                // Mode badge + optional preview indicator + mod pills.
                let badge = RichText::new("osu!").color(Color32::from_rgb(0x11, 0x13, 0x18)).strong().size(theme::small());
                egui::Frame::new()
                    .fill(AIM_COLOR)
                    .corner_radius(px(4.))
                    .inner_margin(egui::Margin::symmetric(px(5.) as i8, px(1.) as i8))
                    .show(ui, |ui| ui.label(badge));
                if let Some(pr) = self.preview_rate {
                    let preview_btn = ui
                        .add(
                            egui::Button::new(
                                RichText::new(format!("PREVIEW {pr:.2}x"))
                                    .color(Color32::from_rgb(0x11, 0x13, 0x18))
                                    .strong()
                                    .size(theme::small() * 0.9),
                            )
                            .fill(FL_COLOR)
                            .corner_radius(px(4.)),
                        )
                        .on_hover_text("Scouting a preview rate (click to return to live osu! rate)");
                    if preview_btn.clicked() {
                        self.preview_rate = None;
                        self.refresh();
                    }
                }
                self.mod_pills(ui);
                let pills = ui.min_rect().bottom();
                let full = ui.available_width();
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    if d.title {
                        let job = theme::title_job(if a.title.is_empty() { "?" } else { &a.title }, &a.artist, ui.available_width());
                        let r = ui.add(egui::Label::new(job).sense(Sense::click()));
                        if r.on_hover_text("Click: copy “Artist - Title [Version]”").clicked() {
                            self.copy(crate::mainview::search_text(a));
                        }
                    }
                    if d.version {
                        let width = if ui.cursor().top() + theme::body() * 0.25 >= pills { full } else { ui.available_width() };
                        let label = egui::Label::new(RichText::new(format!("[{}]  {}", a.version, a.creator)).color(DIM)).truncate().sense(Sense::click());
                        let r = ui.allocate_ui(Vec2::new(width, 0.), |ui| ui.add(label)).inner;
                        if r.on_hover_text("Click: copy “Artist - Title [Version]”").clicked() {
                            self.copy(crate::mainview::search_text(a));
                        }
                    }
                });
            });
            if d.info {
                let len = fmt::clock(rep.drain_secs);
                let bpm = if (rep.bpm.max - rep.bpm.min).abs() > 2.0 {
                    format!("{:.0} BPM ({:.0}–{:.0})", rep.bpm.main, rep.bpm.min, rep.bpm.max)
                } else {
                    format!("{:.0} BPM", rep.bpm.main)
                };
                let rate_txt = if (rep.rate - 1.0).abs() > 1e-3 {
                    format!(" · {:.2}x", rep.rate)
                } else {
                    String::new()
                };
                let text = format!("{bpm} · {len} · {} obj ({}C / {}S / {}Sp) · {}x max combo{rate_txt}", rep.n_objects, rep.n_circles, rep.n_sliders, rep.n_spinners, rep.max_combo);
                theme::dim_small(ui, &text);
            }
        });
    }

    fn std_head(&self, ui: &mut Ui, rep: &StdReport) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = px(8.);
            // Big star rating.
            let sr = format!("{:.2}★", rep.stars);
            let sr_color = star_color(rep.stars);
            ui.label(RichText::new(sr).font(FontId::proportional(theme::px(24.))).strong().color(sr_color));

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = px(1.);
                ui.label(RichText::new(&rep.primary_skill).strong().color(TEXT).size(theme::body()));
                if !rep.summary_tags.is_empty() {
                    ui.label(RichText::new(rep.summary_tags.join(" · ")).color(DIM).size(theme::small()));
                }
            });

            if let Some(pp100) = rep.pp_milestones.last() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!("{:.0} pp", pp100.total)).font(FontId::proportional(theme::px(18.))).strong().color(ACCENT))
                        .on_hover_text("100% FC PP (rosu-pp, lazer rules)");
                    ui.label(RichText::new("SS").color(DIM).size(theme::small()));
                });
            }
        });
    }

    fn std_stats_row(&mut self, ui: &mut Ui, rep: &StdReport) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = px(10.);
            for (k, v) in [
                ("AR", format!("{:.1}", rep.ar)),
                ("CS", format!("{:.1}", rep.cs)),
                ("OD", format!("{:.1}", rep.od)),
                ("HP", format!("{:.1}", rep.hp)),
                ("BPM", format!("{:.0}", rep.bpm.main)),
            ] {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = px(2.);
                    ui.label(RichText::new(k).color(DIM).size(theme::small()));
                    ui.label(RichText::new(v).color(TEXT).strong().size(theme::small()));
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = px(3.);
                let mut next: Option<Option<f64>> = None;
                for &(label, rate) in &[("DT", 1.50), ("1.25x", 1.25), ("NM", 1.00), ("HT", 0.75)] {
                    let active = self.preview_rate.is_some_and(|p| (p - rate).abs() < 1e-3);
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(label)
                                    .size(theme::small() * 0.85)
                                    .color(if active { Color32::from_rgb(0x11, 0x13, 0x18) } else { DIM }),
                            )
                            .fill(if active { ACCENT } else { Color32::from_white_alpha(14) })
                            .corner_radius(px(3.))
                            .min_size(Vec2::new(px(22.), px(16.))),
                        )
                        .on_hover_text(format!("Preview stats & PP at {rate:.2}x (click again to return to Live)"))
                        .clicked()
                    {
                        next = Some(if active { None } else { Some(rate) });
                    }
                }
                if self.preview_rate.is_some() {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Live").size(theme::small() * 0.85).color(ACCENT))
                                .fill(Color32::TRANSPARENT)
                                .corner_radius(px(3.))
                                .min_size(Vec2::new(px(22.), px(16.))),
                        )
                        .on_hover_text("Return to live osu! rate")
                        .clicked()
                    {
                        next = Some(None);
                    }
                }
                if let Some(val) = next {
                    self.preview_rate = val;
                    self.refresh();
                }
            });
        });
    }

    fn std_timeline(&mut self, ui: &mut Ui, rep: &StdReport, height: f32) {
        let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
        let p = ui.painter_at(rect.expand(px(2.)));
        p.rect_filled(rect, px(4.), Color32::from_black_alpha(60));

        let pts = &rep.timeline;
        let top = (pts.iter().copied().fold(0.0f64, f64::max) * 1.05).max(1e-9);
        let n = pts.len().saturating_sub(1).max(1) as f32;

        // Highlight the hardest 10-second crux window (real time at current rate).
        let crux_range = crate::mainview::crux_window(pts, rep.span, rep.rate, rect);
        if let Some((x0, x1, _, _)) = crux_range {
            let band = egui::Rect::from_min_max(egui::pos2(x0, rect.top()), egui::pos2(x1, rect.bottom()));
            p.rect_filled(band, 0.0, Color32::from_rgb(0xf6, 0xc4, 0x53).gamma_multiply(0.10));
            p.hline(
                x0..=x1,
                rect.top(),
                Stroke::new(px(1.5), Color32::from_rgb(0xf6, 0xc4, 0x53).gamma_multiply(0.55)),
            );
        }

        let draw_curve = |curve: &[f32], color: Color32, width: f32| {
            if curve.len() < 2 {
                return;
            }
            let last = (curve.len() - 1) as f32;
            let c_pts: Vec<egui::Pos2> = curve
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    let x = rect.left() + i as f32 * rect.width() / last;
                    let y = rect.bottom() - rect.height() * v.clamp(0.0, 1.0);
                    egui::pos2(x, y)
                })
                .collect();
            p.add(Shape::line(c_pts, Stroke::new(px(width), color)));
        };

        if self.s.display.std.show_combined_curve && pts.len() >= 2 {
            let norm: Vec<f32> = pts.iter().map(|&v| (v / top).clamp(0.0, 1.0) as f32).collect();
            draw_curve(&norm, TEXT.gamma_multiply(0.55), 1.3);
        }
        if self.s.display.std.show_aim_curve {
            draw_curve(&rep.aim_curve, AIM_COLOR.gamma_multiply(0.9), 1.6);
        }
        if self.s.display.std.show_speed_curve {
            draw_curve(&rep.speed_curve, SPEED_COLOR.gamma_multiply(0.9), 1.6);
        }

        let mut layer_changed = false;
        response.context_menu(|ui| {
            layer_changed |= ui.checkbox(&mut self.s.display.std.show_aim_curve, "Aim strain curve").changed();
            layer_changed |= ui.checkbox(&mut self.s.display.std.show_speed_curve, "Speed strain curve").changed();
            layer_changed |= ui.checkbox(&mut self.s.display.std.show_combined_curve, "Combined strain curve").changed();
        });
        if layer_changed {
            self.request_save();
        }

        // Peak marker tick along the bottom edge.
        let peak_idx = (0..pts.len())
            .max_by(|&i, &j| pts[i].total_cmp(&pts[j]))
            .unwrap_or(0);
        let peak_x = rect.left() + peak_idx as f32 * rect.width() / n;
        p.vline(peak_x, (rect.bottom() - px(6.))..=rect.bottom(), Stroke::new(px(2.), ACCENT));

        // Live playback progress playhead, elapsed tint, and remaining time.
        if let (Some(live), Some((t0, t1))) = (self.live, rep.span) {
            let f = (((live - t0) / (t1 - t0).max(1.0)) as f32).clamp(0.0, 1.0);
            let x = rect.left() + rect.width() * f;
            let done_rect = egui::Rect::from_min_max(rect.min, egui::pos2(x, rect.bottom()));
            p.rect_filled(done_rect, px(4.), ACCENT.gamma_multiply(0.10));
            p.vline(x, rect.y_range(), Stroke::new(px(1.5), TEXT.gamma_multiply(0.85)));
            if !pts.is_empty() {
                let fi = f * n;
                let i0 = (fi.floor() as usize).min(pts.len() - 1);
                let i1 = (i0 + 1).min(pts.len() - 1);
                let frac_i = (fi - i0 as f32).clamp(0.0, 1.0) as f64;
                let v = pts[i0] + (pts[i1] - pts[i0]) * frac_i;
                let y = rect.bottom() - rect.height() * (v / top).clamp(0.0, 1.0) as f32;
                p.circle(egui::pos2(x, y), px(3.5), TEXT, Stroke::new(px(1.5), ACCENT));
            }
            let left_secs = (t1 - live.max(t0)).max(0.0) / 1000.0 / rep.rate;
            p.text(
                egui::pos2(rect.left() + px(4.), rect.top() + px(2.)),
                egui::Align2::LEFT_TOP,
                fmt::clock(left_secs),
                FontId::proportional(theme::small() * 0.9),
                TEXT.gamma_multiply(0.9),
            );
        }

        // Legend in top-right corner.
        let legend = format!("Aim {:.0}% · Speed {:.0}%", rep.aim_share * 100.0, (1.0 - rep.aim_share) * 100.0);
        p.text(
            egui::pos2(rect.right() - px(4.), rect.top() + px(2.)),
            egui::Align2::RIGHT_TOP,
            legend,
            FontId::proportional(theme::small() * 0.9),
            DIM,
        );

        let Some(hover) = response.hover_pos() else { return };
        p.vline(hover.x, rect.y_range(), Stroke::new(1.0, TEXT.gamma_multiply(0.5)));

        let frac = ((hover.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        let time_prefix = rep.span.map_or(String::new(), |(t0, t1)| {
            let ms = t0 + (t1 - t0) * frac as f64;
            format!("{} · ", fmt::clock(ms / 1000.0 / rep.rate))
        });

        let sample = |curve: &[f32]| -> Option<f32> {
            if curve.is_empty() {
                return None;
            }
            let i = (frac * (curve.len() - 1) as f32).round() as usize;
            Some(curve[i.min(curve.len() - 1)] * 100.0)
        };
        let mut lines = Vec::new();
        if (peak_x - hover.x).abs() <= px(4.) {
            let pct = (pts.get(peak_idx).copied().unwrap_or(0.0) / top * 100.0).clamp(0.0, 100.0);
            lines.push(format!("Peak · {time_prefix}strain {pct:.0}%"));
        } else {
            let ti = (frac * n).round() as usize;
            let pct = (pts.get(ti.min(pts.len().saturating_sub(1))).copied().unwrap_or(0.0) / top * 100.0).clamp(0.0, 100.0);
            let mut line = format!("{time_prefix}strain {pct:.0}%");
            if let Some(a_pct) = sample(&rep.aim_curve) {
                line.push_str(&format!(" · Aim {a_pct:.0}%"));
            }
            if let Some(s_pct) = sample(&rep.speed_curve) {
                line.push_str(&format!(" · Speed {s_pct:.0}%"));
            }
            lines.push(line);
        }
        if let Some((x0, x1, t_start, t_end)) = crux_range {
            if hover.x >= x0 && hover.x <= x1 {
                lines.push(format!(
                    "Hardest 10s crux: {}–{}",
                    fmt::clock(t_start / 1000.0 / rep.rate),
                    fmt::clock(t_end / 1000.0 / rep.rate)
                ));
            }
        }
        response.on_hover_text_at_pointer(lines.join("\n"));
    }

    fn std_breakdown_card(&mut self, ui: &mut Ui, rep: &StdReport) {
        let mut clicked_skill: Option<String> = None;
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = px(3.);
            ui.label(RichText::new("Difficulty Breakdown").strong().color(TEXT).size(theme::small()));

            let max_attr = rep.aim.max(rep.speed).max(rep.flashlight).max(0.1);
            std_bar(ui, "Aim", rep.aim, max_attr, AIM_COLOR);
            std_bar(ui, "Speed", rep.speed, max_attr, SPEED_COLOR);
            if rep.flashlight > 0.01 {
                std_bar(ui, "Flashlight", rep.flashlight, max_attr, FL_COLOR);
            }

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = px(10.);
                theme::dim_small(ui, &format!("Slider Factor: {:.3}", rep.slider_factor));
                theme::dim_small(ui, &format!("Speed Notes: {:.0}", rep.speed_note_count));
            });

            if !rep.skills.is_empty() {
                ui.add_space(px(2.));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(px(4.), px(3.));
                    for sk in &rep.skills {
                        let alpha = (0.35 + sk.score as f32 * 0.55).clamp(0.35, 0.9);
                        let resp = ui
                            .add(
                                egui::Button::new(RichText::new(&sk.label).color(TEXT).size(theme::small()))
                                    .fill(ACCENT.gamma_multiply(alpha * 0.25))
                                    .stroke(Stroke::new(1.0, ACCENT.gamma_multiply(alpha * 0.7)))
                                    .corner_radius(px(4.)),
                            )
                            .on_hover_text(format!("Open osu!standard Playlist filtered to \"{}\"", sk.label));
                        if resp.clicked() {
                            clicked_skill = Some(sk.label.clone());
                        }
                    }
                });
            }
        });
        if let Some(sk) = clicked_skill {
            self.std_playlist.skills.clear();
            self.std_playlist.skills.insert(sk);
            self.game_mode_filter = crate::app::GameModeFilter::Standard;
            self.s.recs_open = true;
            self.request_save();
        }
    }

    fn std_pp_card(&self, ui: &mut Ui, rep: &StdReport) {
        if rep.pp_milestones.is_empty() {
            return;
        }
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = px(3.);
            ui.label(RichText::new("FC PP Milestones").strong().color(TEXT).size(theme::small()));
            ui.horizontal(|ui| {
                let n = rep.pp_milestones.len() as f32;
                let col_w = (ui.available_width() - px(4.) * (n - 1.0)) / n.max(1.0);
                ui.spacing_mut().item_spacing.x = px(4.);
                for m in &rep.pp_milestones {
                    ui.allocate_ui(Vec2::new(col_w, px(36.)), |ui| {
                        ui.vertical_centered(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(RichText::new(format!("{:.0}%", m.acc)).color(DIM).size(theme::small() * 0.9));
                            ui.label(RichText::new(format!("{:.0}", m.total)).strong().color(TEXT).size(theme::body()));
                        })
                        .response
                        .on_hover_text(format!(
                            "{:.0}% FC\nTotal: {:.1} pp\nAim: {:.1} pp\nSpeed: {:.1} pp\nAcc: {:.1} pp",
                            m.acc, m.total, m.aim, m.speed, m.acc_pp
                        ));
                    });
                }
            });
            if !rep.mod_ss_pp.is_empty() {
                ui.add_space(px(3.));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = px(8.);
                    theme::dim_small(ui, "SS by mod:");
                    for mp in &rep.mod_ss_pp {
                        ui.label(
                            RichText::new(format!("{} {:.0}pp", mp.mods, mp.ss_pp))
                                .color(DIM)
                                .size(theme::small() * 0.9),
                        )
                        .on_hover_text(format!("{} 100% FC\n{:.2}★ · {:.1} pp", mp.mods, mp.stars, mp.ss_pp));
                    }
                });
            }
        });
    }

    fn std_result_card(&self, ui: &mut Ui, res: &crate::app::StdResult) {
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = px(3.);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Last Play").strong().color(TEXT).size(theme::small()));
                if !res.mods.is_empty() {
                    ui.label(RichText::new(&res.mods).color(DIM).size(theme::small()));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(ref p) = res.play_pp {
                        let fc_txt = if res.n_miss > 0 || res.combo < res.max_combo.saturating_sub(5) {
                            format!(" (FC {:.0})", p.fc_pp)
                        } else {
                            String::new()
                        };
                        ui.label(
                            RichText::new(format!("{:.0} pp{fc_txt}", p.pp))
                                .strong()
                                .color(ACCENT)
                                .size(theme::body()),
                        )
                        .on_hover_text(format!(
                            "Aim: {:.1} pp\nSpeed: {:.1} pp\nAcc: {:.1} pp\nFL: {:.1} pp\nFC Est: {:.1} pp",
                            p.pp_aim, p.pp_speed, p.pp_acc, p.pp_fl, p.fc_pp
                        ));
                    } else if let Some(ref err) = res.pp_error {
                        ui.label(RichText::new("PP unavailable").color(DIM).size(theme::small()))
                            .on_hover_text(err);
                    } else {
                        ui.label(RichText::new("Calculating PP…").color(DIM).size(theme::small()));
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = px(8.);
                if !res.rank.is_empty() {
                    let rc = match res.rank.as_str() {
                        "SS" | "X" | "SSH" | "XH" => Color32::from_rgb(0xfb, 0xbf, 0x24),
                        "S" | "SH" => Color32::from_rgb(0x60, 0xa5, 0xfa),
                        "A" => Color32::from_rgb(0x4a, 0xde, 0x80),
                        "B" => Color32::from_rgb(0x38, 0xbd, 0xf8),
                        _ => TEXT,
                    };
                    ui.label(RichText::new(&res.rank).strong().color(rc).size(theme::body()));
                }
                ui.label(RichText::new(format!("{:.2}%", res.accuracy)).strong().color(TEXT).size(theme::small()));
                let combo_txt = if res.max_combo > 0 {
                    format!("{}x / {}x", res.combo, res.max_combo)
                } else {
                    format!("{}x", res.combo)
                };
                ui.label(RichText::new(combo_txt).color(DIM).size(theme::small()));
                if let Some(ur) = res.ur {
                    let tip = res.mean_ms.map_or_else(String::new, |m| format!("Mean offset: {m:+.2} ms"));
                    ui.label(RichText::new(format!("UR {ur:.1}")).color(DIM).size(theme::small()))
                        .on_hover_text(tip);
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = px(8.);
                ui.label(RichText::new(format!("{}x300", res.n300)).color(Color32::from_rgb(0x60, 0xa5, 0xfa)).size(theme::small()));
                ui.label(RichText::new(format!("{}x100", res.n100)).color(Color32::from_rgb(0x4a, 0xde, 0x80)).size(theme::small()));
                ui.label(RichText::new(format!("{}x50", res.n50)).color(Color32::from_rgb(0xfb, 0xbf, 0x24)).size(theme::small()));
                ui.label(
                    RichText::new(format!("{} miss", res.n_miss))
                        .color(if res.n_miss == 0 { DIM } else { Color32::from_rgb(0xf8, 0x71, 0x71) })
                        .size(theme::small()),
                );
            });
            if let (Some(ur), Some(mean)) = (res.ur, res.mean_ms) {
                let sd = ur / 10.0;
                let range_ms = 60.0f64;
                let (bar_rect, bar_resp) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), px(10.)), Sense::hover());
                let p = ui.painter_at(bar_rect);
                let mid_x = bar_rect.center().x;
                let x_for = |ms: f64| -> f32 {
                    let t = ((ms / range_ms).clamp(-1.0, 1.0) + 1.0) * 0.5;
                    bar_rect.left() + bar_rect.width() * t as f32
                };
                p.rect_filled(bar_rect, px(3.), Color32::from_white_alpha(14));
                let left_half = egui::Rect::from_min_max(bar_rect.min, egui::pos2(mid_x, bar_rect.bottom()));
                let right_half = egui::Rect::from_min_max(egui::pos2(mid_x, bar_rect.top()), bar_rect.max);
                p.rect_filled(left_half, px(2.), Color32::from_rgb(0x60, 0xa5, 0xfa).gamma_multiply(0.10));
                p.rect_filled(right_half, px(2.), Color32::from_rgb(0xfb, 0xbf, 0x24).gamma_multiply(0.10));
                // ±1 SD spread band centered on mean offset.
                let band_x0 = x_for(mean - sd);
                let band_x1 = x_for(mean + sd);
                let band = egui::Rect::from_min_max(
                    egui::pos2(band_x0, bar_rect.top() + px(1.)),
                    egui::pos2(band_x1, bar_rect.bottom() - px(1.)),
                );
                p.rect_filled(band, px(2.), ACCENT.gamma_multiply(0.45));
                // 0 ms center tick and mean offset marker.
                p.vline(mid_x, bar_rect.y_range(), Stroke::new(1.0, TEXT.gamma_multiply(0.45)));
                p.vline(x_for(mean), bar_rect.y_range(), Stroke::new(px(2.), TEXT));
                let tip = self.last_timing.as_ref().map_or_else(
                    || format!("UR {ur:.1} · mean {mean:+.2} ms (±{sd:.1} ms)"),
                    |t| t.summary(),
                );
                bar_resp.on_hover_text(format!("{tip}\nBlue = early · Amber = late (±60 ms window)"));
            }
        });
    }
}

fn std_bar(ui: &mut Ui, label: &str, value: f64, max_val: f64, color: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = px(6.);
        ui.allocate_ui_with_layout(Vec2::new(px(62.), px(14.)), Layout::left_to_right(Align::Center), |ui| {
            ui.set_width(px(62.));
            ui.label(RichText::new(label).color(DIM).size(theme::small()));
        });
        let bar_w = (ui.available_width() - px(44.)).max(px(24.));
        let (rect, _) = ui.allocate_exact_size(Vec2::new(bar_w, px(8.)), Sense::hover());
        ui.painter().rect_filled(rect, px(3.), Color32::from_white_alpha(20));
        let frac = (value / max_val.max(1e-6)).clamp(0.0, 1.0) as f32;
        let fill = egui::Rect::from_min_size(rect.min, Vec2::new(rect.width() * frac, rect.height()));
        ui.painter().rect_filled(fill, px(3.), color);
        ui.label(RichText::new(format!("{value:.2}")).color(TEXT).size(theme::small()));
    });
}

fn star_color(stars: f64) -> Color32 {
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

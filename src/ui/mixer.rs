use crate::audio::AudioTelemetry;
use crate::model::{EffectType, MixerEffect, ProjectState};
use crate::ui::theme::{
    BG_HEADER, BG_PANEL_DARK, BG_WELL, BORDER_DARK, FL_GREEN, FL_ORANGE, TEXT_DIM, TEXT_MAIN,
    fl_knob, fl_led_button, fl_peak_meter, fl_vertical_fader, gain_to_db_str, rgb,
};
use crate::ui::toolbar::WindowVisibility;
use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Vec2};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixer_stays_in_place_across_frames() {
        for size in [Vec2::new(1920.0, 1080.0), Vec2::new(1024.0, 680.0)] {
            for (selected, expand_fx) in [(0, false), (0, true), (1, false)] {
                let ctx = egui::Context::default();
                crate::ui::theme::apply_fl_theme(&ctx);
                let screen = Rect::from_min_size(Pos2::ZERO, size);
                let workspace = Rect::from_min_max(Pos2::new(120.0, 80.0), screen.max);
                let mut project = ProjectState::preset_project("Trap Demo 140");
                project.selected_mixer_track = selected;
                let telemetry = AudioTelemetry::new("test".into());
                let mut windows = WindowVisibility::default();
                let mut expanded = if expand_fx {
                    project.mixer_tracks[selected].effects.first().map(|fx| fx.id)
                } else {
                    None
                };
                let mut hint = String::new();
                let mut sync = false;
                let mut rectangles = Vec::new();

                for frame in 0..100 {
                    let input = egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    };
                    let _ = ctx.run(input, |ctx| {
                        draw_mixer(
                            ctx, &mut project, &telemetry, &mut windows, &mut expanded,
                            &mut hint, &mut sync, frame == 0, workspace,
                        );
                    });
                    rectangles.push(ctx.memory(|memory| {
                        memory.area_rect(egui::Id::new("fl_win_mixer")).unwrap()
                    }));
                }

                let initial = rectangles[10];
                let final_rect = rectangles[99];
                assert!(
                    (initial.min - final_rect.min).length() < 1.0
                        && (initial.size() - final_rect.size()).length() < 1.0,
                    "mixer drifted at {size:?}, track {selected}, expanded {expand_fx}: {initial:?} -> {final_rect:?}"
                );

                if size.x == 1920.0 && selected == 0 && !expand_fx {
                    let start = Pos2::new(final_rect.left(), final_rect.center().y);
                    let end = start + Vec2::new(200.0, 0.0);
                    let pointer_button = |pos, pressed| egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::default(),
                    };
                    let mut resized = Vec::new();
                    for frame in 0..50 {
                        let events = match frame {
                            0 => vec![egui::Event::PointerMoved(start)],
                            1 => vec![pointer_button(start, true)],
                            2 => vec![egui::Event::PointerMoved(end)],
                            3 => vec![pointer_button(end, false)],
                            _ => vec![],
                        };
                        let input = egui::RawInput {
                            screen_rect: Some(screen),
                            events,
                            ..Default::default()
                        };
                        let _ = ctx.run(input, |ctx| {
                            draw_mixer(
                                ctx, &mut project, &telemetry, &mut windows, &mut expanded,
                                &mut hint, &mut sync, false, workspace,
                            );
                        });
                        resized.push(ctx.memory(|memory| {
                            memory.area_rect(egui::Id::new("fl_win_mixer")).unwrap()
                        }));
                    }
                    // acoplado: arrastrar el borde no lo redimensiona ni lo mueve
                    let zone = crate::ui::layout::zones(workspace).mixer;
                    assert!(
                        (final_rect.min - zone.min).length() < 1.5 && (final_rect.size() - zone.size()).length() < 1.5,
                        "mixer is not on its zone: {final_rect:?} vs {zone:?}"
                    );
                    assert!(
                        (resized[49].min - final_rect.min).length() < 1.0
                            && (resized[49].size() - final_rect.size()).length() < 1.0,
                        "docked mixer moved: {final_rect:?} -> {:?}", resized[49]
                    );
                }
            }
        }
    }
}

/// Anchos de las dos columnas del panel derecho (ecualizador y envíos | ranuras)
const EQ_COLUMN_W: f32 = 212.0;
const SLOTS_COLUMN_W: f32 = 150.0;

#[allow(clippy::too_many_arguments)]
pub fn draw_mixer(
    ctx: &egui::Context,
    project: &mut ProjectState,
    telemetry: &AudioTelemetry,
    windows: &mut WindowVisibility,
    expanded_fx_id: &mut Option<u64>,
    hint: &mut String,
    sync_needed: &mut bool,
    reset_pos: bool,
    avail_rect: Rect,
) {
    let layout_rect = crate::ui::layout::zones(avail_rect).mixer;
    let mut win = egui::Window::new(
        RichText::new("Mezclador — Consola y Rack de FX")
            .strong()
            .size(12.0),
    )
    .id(egui::Id::new("fl_win_mixer"))
    .open(&mut windows.mixer)
    .resizable(true)
    .movable(true)
    .collapsible(true)
    .default_rect(layout_rect)
    .min_width(440.0)
    .min_height(240.0)
    .constrain_to(avail_rect);

    if reset_pos {
        win = win.current_pos(layout_rect.min);
    }

    let mut close = false;
    let win = crate::ui::winbar::dock(ctx, "fl_win_mixer", avail_rect, layout_rect, win);
    win.show(ctx, |ui| {
        let bar = crate::ui::winbar::bar(ui, "fl_win_mixer", "Mezclador — Consola y Rack de FX");
        close = bar.close;
        if bar.minimized {
            return;
        }
        // la ventana llena siempre su zona, aunque el contenido sea más pequeño
        ui.set_min_size(ui.available_size());
        // Reserve room for the frames and horizontal scrollbars.
        let scroll = &ui.spacing().scroll;
        let scrollbar_h = scroll.bar_width + scroll.bar_inner_margin + scroll.bar_outer_margin;
        let strip_h = (ui.available_height() - 14.0 - scrollbar_h).max(160.0);
        let fx_rack_w = EQ_COLUMN_W + SLOTS_COLUMN_W + 28.0;
        let strips_w = (ui.available_width() - fx_rack_w - 14.0 - ui.spacing().item_spacing.x)
            .max(100.0);

        ui.horizontal_top(|ui| {
            // Izquierda: Canales del Mezclador (Maestro + insertos)
            egui::ScrollArea::horizontal()
                .id_salt("mixer_strips_scroll")
                .max_width(strips_w)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 1.0;
                        let track_count = project.mixer_shown();
                        for idx in 0..track_count {
                            let is_sel = project.selected_mixer_track == idx;
                            let neutral = idx > 0 && project.mixer_tracks[idx].color == crate::model::NEUTRAL_TRACK;
                            let tr_col = rgb(project.mixer_tracks[idx].color);
                            let (pl, pr) = telemetry.peak(idx);

                            let frame_col = if is_sel {
                                Color32::from_rgb(52, 60, 72)
                            } else if idx == 0 {
                                Color32::from_rgb(35, 42, 50)
                            } else {
                                BG_PANEL_DARK
                            };

                            // como en FL, cada tira se tiñe con el color de su pista
                            let tint = |base: u8, c: u8| {
                                if neutral { base } else { (base as f32 * 0.78 + c as f32 * 0.22) as u8 }
                            };
                            let frame_col = Color32::from_rgb(
                                tint(frame_col.r(), tr_col.r()),
                                tint(frame_col.g(), tr_col.g()),
                                tint(frame_col.b(), tr_col.b()),
                            );

                            let strip = egui::Frame::new()
                                .fill(frame_col)
                                .stroke(Stroke::new(
                                    if is_sel { 1.4_f32 } else { 1.0_f32 },
                                    // la tira seleccionada se marca en verde, como en FL
                                    if is_sel { FL_GREEN } else { BORDER_DARK },
                                ))
                                .corner_radius(0)
                                .inner_margin(egui::Margin::same(4))
                                .show(ui, |ui| {
                                    ui.set_width(if idx == 0 { 52.0 } else { 40.0 });
                                    ui.set_min_height(strip_h);
                                    ui.vertical_centered(|ui| {
                                        let (hdr_r, hdr_resp) = ui.allocate_exact_size(
                                            Vec2::new(if idx == 0 { 48.0 } else { 36.0 }, 20.0),
                                            Sense::click(),
                                        );
                                        if hdr_resp.clicked() {
                                            project.selected_mixer_track = idx;
                                        }
                                        if idx > 0 {
                                            hdr_resp.context_menu(|ui| {
                                                if project.mixer_tracks[idx].frozen.is_some() {
                                                    if ui.button("Descongelar pista").clicked() {
                                                        match crate::edit::unfreeze_track(project, idx) {
                                                            Ok(()) => *hint = "Pista descongelada".into(),
                                                            Err(e) => *hint = e,
                                                        }
                                                        *sync_needed = true;
                                                        ui.close();
                                                    }
                                                } else if ui
                                                    .button("Congelar a audio")
                                                    .on_hover_text("Renderiza la pista con sus efectos a un clip de la Playlist y la silencia")
                                                    .clicked()
                                                {
                                                    match crate::edit::freeze_check(project, idx) {
                                                        Ok(()) => ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("freeze_request"), idx)),
                                                        Err(e) => *hint = e,
                                                    }
                                                    ui.close();
                                                }
                                            });
                                        }
                                        if ui.is_rect_visible(hdr_r) {
                                            let p = ui.painter();
                                            // Cabecera sólida del color de la pista, como en FL
                                            // sin color propio, la cabecera es solo el número (como la fila «C M 1 2 3…» de FL)
                                            if !neutral {
                                                p.rect_filled(hdr_r, CornerRadius::same(2), tr_col);
                                            }
                                            if is_sel && !neutral {
                                                p.rect_stroke(hdr_r, CornerRadius::same(2), Stroke::new(1.5_f32, Color32::WHITE), egui::StrokeKind::Inside);
                                            }
                                            let lbl = if idx == 0 {
                                                "M".into()
                                            } else {
                                                format!("{idx}")
                                            };
                                            let ink = if !neutral && 0.299 * tr_col.r() as f32 + 0.587 * tr_col.g() as f32 + 0.114 * tr_col.b() as f32 > 150.0 { Color32::from_rgb(20, 24, 30) } else { Color32::WHITE };
                                            if idx == 0 {
                                                // corona del Maestro
                                                let c = hdr_r.center();
                                                let pt = |x: f32, y: f32| Pos2::new(c.x + x, c.y + y);
                                                p.add(egui::Shape::closed_line(
                                                    vec![pt(-7.0, 5.0), pt(-8.0, -4.0), pt(-3.5, 0.0), pt(0.0, -5.5), pt(3.5, 0.0), pt(8.0, -4.0), pt(7.0, 5.0)],
                                                    Stroke::new(1.6_f32, ink),
                                                ));
                                                p.line_segment([pt(-6.5, 8.0), pt(6.5, 8.0)], Stroke::new(1.6_f32, ink));
                                            } else {
                                                p.text(
                                                    Pos2::new(hdr_r.center().x, hdr_r.center().y + 1.0),
                                                    egui::Align2::CENTER_CENTER,
                                                    lbl,
                                                    egui::FontId::proportional(11.5),
                                                    ink,
                                                );
                                            }
                                        }

                                        vertical_name(ui, &project.mixer_tracks[idx].name);

                                        status_icons(ui, &project.mixer_tracks[idx]);

                                        // Silenciar / Solo / Invertir Fase (Ø)
                                        ui.horizontal(|ui| {
                                            let mut unmuted = !project.mixer_tracks[idx].muted;
                                            let led = fl_led_button(
                                                ui,
                                                &mut unmuted,
                                                FL_GREEN,
                                                "Silenciar pista",
                                            );
                                            if led.clicked() {
                                                project.mixer_tracks[idx].muted = !unmuted;
                                                *sync_needed = true;
                                            }
                                            if idx > 0 {
                                                let mut solo = project.mixer_tracks[idx].solo;
                                                let s_led = fl_led_button(
                                                    ui,
                                                    &mut solo,
                                                    FL_ORANGE,
                                                    "Solo pista",
                                                );
                                                if s_led.clicked() {
                                                    project.mixer_tracks[idx].solo = solo;
                                                    *sync_needed = true;
                                                }
                                            }
                                            let inv = &mut project.mixer_tracks[idx].invert_phase;
                                            if ui
                                                .add_sized(
                                                    [14.0, 14.0],
                                                    egui::Button::new(
                                                        RichText::new("Ø").size(8.5).color(
                                                            if *inv { Color32::BLACK } else { TEXT_DIM },
                                                        ),
                                                    )
                                                    .fill(if *inv { FL_ORANGE } else { BG_WELL }),
                                                )
                                                .on_hover_text("Invertir polaridad (fase)")
                                                .clicked()
                                            {
                                                *inv = !*inv;
                                                *sync_needed = true;
                                            }
                                        });

                                        // Knobs de Pan y Separación Estéreo
                                        let tname = project.mixer_tracks[idx].name.clone();
                                        ui.horizontal(|ui| {
                                            crate::ui::theme::automatable(ui, crate::model::AutoTarget::MixerPan(idx));
                                            if fl_knob(
                                                ui,
                                                &mut project.mixer_tracks[idx].pan,
                                                -1.0..=1.0,
                                                0.0,
                                                30.0,
                                                true,
                                                FL_ORANGE,
                                                hint,
                                                &format!("{tname} Panoramización"),
                                            ) {
                                                *sync_needed = true;
                                            }
                                            if fl_knob(
                                                ui,
                                                &mut project.mixer_tracks[idx].stereo_width,
                                                0.0..=2.0,
                                                1.0,
                                                14.0,
                                                true,
                                                FL_GREEN,
                                                hint,
                                                &format!("{tname} Separación Estéreo (0=Mono, 1=Normal, 2=Ancho)"),
                                            ) {
                                                *sync_needed = true;
                                            }
                                        });

                                        // Vúmetro + Fader vertical
                                        let fader_h = (strip_h - 180.0).clamp(68.0, 420.0);
                                        ui.horizontal(|ui| {
                                            fl_peak_meter(ui, pl, pr, fader_h, 14.0);
                                            crate::ui::theme::automatable(ui, crate::model::AutoTarget::MixerVolume(idx));
                                            if fl_vertical_fader(
                                                ui,
                                                &mut project.mixer_tracks[idx].volume,
                                                0.0..=1.25,
                                                1.0,
                                                fader_h,
                                                if neutral { Color32::from_rgb(170, 178, 186) } else { tr_col },
                                            ) {
                                                *sync_needed = true;
                                                *hint = format!(
                                                    "{tname} Volumen: {}",
                                                    gain_to_db_str(project.mixer_tracks[idx].volume)
                                                );
                                            }
                                        });

                                        ui.label(
                                            RichText::new(gain_to_db_str(
                                                project.mixer_tracks[idx].volume,
                                            ))
                                            .size(9.0)
                                            .color(TEXT_DIM),
                                        );
                                    });
                                });
                            // un clic en cualquier parte de la tira la selecciona (sin quitar el clic a sus controles)
                            if let Some(pos) = ui.input(|i| i.pointer.press_origin().filter(|_| i.pointer.primary_pressed())) {
                                if strip.response.rect.contains(pos) {
                                    project.selected_mixer_track = idx;
                                }
                            }
                            if idx == 0 {
                                ui.add_space(8.0); // el Maestro va aparte, como en FL
                            }
                        }
                        if project.mixer_shown() < project.mixer_tracks.len()
                            && ui
                                .add_sized([22.0, 22.0], egui::Button::new("+"))
                                .on_hover_text("Mostrar una inserción más")
                                .clicked()
                        {
                            project.mixer_visible = project.mixer_shown();
                        }
                    });
                });

            // Derecha: Rack de Efectos (10 ranuras) para la pista seleccionada
            egui::ScrollArea::horizontal()
                .id_salt("mixer_fx_horizontal")
                .max_width(fx_rack_w + 14.0)
                .show(ui, |ui| {
                    egui::Frame::new()
                .fill(BG_PANEL_DARK)
                .stroke(Stroke::new(1.0_f32, BORDER_DARK))
                .corner_radius(3)
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                    ui.set_width(fx_rack_w);
                    ui.set_min_height(strip_h);
                    egui::ScrollArea::vertical().id_salt("mixer_right_scroll").max_height(strip_h).show(ui, |ui| {

                    let sel_idx = project
                        .selected_mixer_track
                        .min(project.mixer_tracks.len().saturating_sub(1));

                    egui::Frame::new()
                        .fill(BG_HEADER)
                        .corner_radius(3)
                        .inner_margin(egui::Margin::symmetric(6, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let col = rgb(project.mixer_tracks[sel_idx].color);
                                ui.colored_label(col, "■");
                                ui.label(
                                    RichText::new(if sel_idx == 0 { "Maestro".to_string() } else { format!("Inserción {sel_idx}") })
                                        .size(11.0)
                                        .strong(),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(
                                        &mut project.mixer_tracks[sel_idx].name,
                                    )
                                    .desired_width(110.0),
                                );

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.menu_button(
                                            RichText::new("+ FX").size(10.5).strong(),
                                            |ui| {
                                                plugin_menu(ui);
                                                ui.separator();
                                                for fx_t in EffectType::ALL {
                                                    if ui.button(fx_t.label()).clicked() {
                                                        let fx_id = project.alloc_id();
                                                        if project.mixer_tracks[sel_idx]
                                                            .effects
                                                            .len()
                                                            < 10
                                                        {
                                                            project.mixer_tracks[sel_idx]
                                                                .effects
                                                                .push(MixerEffect::new(
                                                                    fx_id, fx_t,
                                                                ));
                                                            *expanded_fx_id = Some(fx_id);
                                                            *sync_needed = true;
                                                        }
                                                        ui.close();
                                                    }
                                                }
                                            },
                                        );
                                    },
                                );
                            });
                        });

                    // a la izquierda el ecualizador y los envíos; a la derecha las ranuras, como en FL
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(EQ_COLUMN_W);

                    draw_insert_eq(ui, project, sel_idx, hint, sync_needed);
                    ui.add_space(4.0);
                    if sel_idx > 0 {
                        draw_routing(ui, project, sel_idx, hint, sync_needed, telemetry);
                    }
                    if sel_idx > 0 {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Retardo:").size(10.5).color(TEXT_DIM));
                            let r = ui.add(
                                egui::DragValue::new(&mut project.mixer_tracks[sel_idx].delay_ms)
                                    .range(-1000.0..=1000.0)
                                    .speed(0.5)
                                    .suffix(" ms"),
                            )
                            .on_hover_text("Retrasa (+) o adelanta (−) la salida de esta pista (doble clic: 0 ms). Adelantar retrasa todo lo demás: sube la latencia.");
                            if r.double_clicked() {
                                project.mixer_tracks[sel_idx].delay_ms = 0.0;
                            }
                            if r.changed() || r.double_clicked() {
                                *sync_needed = true;
                            }
                        });
                    }
                        });
                        ui.vertical(|ui| {
                            ui.set_width(SLOTS_COLUMN_W);
                    ui.add_space(4.0);

                    let mut remove_fx: Option<usize> = None;
                    let mut move_up: Option<usize> = None;

                    egui::ScrollArea::vertical()
                        .id_salt("mixer_fx_slots")
                        .max_height(10000.0)
                        .show(ui, |ui| {
                            let fx_len = project.mixer_tracks[sel_idx].effects.len();

                            for slot in 0..fx_len {
                                let fx_id = project.mixer_tracks[sel_idx].effects[slot].id;
                                let fx_label = project.mixer_tracks[sel_idx].effects[slot]
                                    .display_name()
                                    .to_string();
                                let is_open = *expanded_fx_id == Some(fx_id);

                                egui::Frame::new()
                                    .fill(BG_WELL)
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        if is_open { FL_ORANGE } else { BORDER_DARK },
                                    ))
                                    .corner_radius(3)
                                    .inner_margin(egui::Margin::same(4))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            let led = fl_led_button(
                                                ui,
                                                &mut project.mixer_tracks[sel_idx].effects[slot]
                                                    .enabled,
                                                FL_GREEN,
                                                "Activar / Desactivar efecto",
                                            );
                                            if led.clicked() {
                                                *sync_needed = true;
                                            }

                                            crate::ui::theme::automatable(ui, crate::model::AutoTarget::FxMix { track: sel_idx, fx_id });
                                            if fl_knob(
                                                ui,
                                                &mut project.mixer_tracks[sel_idx].effects[slot]
                                                    .mix,
                                                0.0..=1.0,
                                                1.0,
                                                16.0,
                                                false,
                                                FL_ORANGE,
                                                hint,
                                                "Mezcla Seco / Mojado del efecto",
                                            ) {
                                                *sync_needed = true;
                                            }

                                            let lbl_resp = ui.selectable_label(
                                                is_open,
                                                RichText::new(format!("{}. {}", slot + 1, fx_label))
                                                    .size(10.5),
                                            );
                                            if lbl_resp.clicked() {
                                                *expanded_fx_id =
                                                    if is_open { None } else { Some(fx_id) };
                                            }

                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui.small_button("✕").clicked() {
                                                        remove_fx = Some(slot);
                                                    }
                                                    if slot > 0 && ui.small_button("▲").clicked() {
                                                        move_up = Some(slot);
                                                    }
                                                },
                                            );
                                        });

                                        if is_open && project.mixer_tracks[sel_idx].effects[slot].plugin.is_some() {
                                            ui.separator();
                                            let plugin = project.mixer_tracks[sel_idx].effects[slot].plugin.as_mut().expect("comprobado");
                                            let target = crate::clap_host::Target::Effect(fx_id, plugin.id.clone());
                                            if crate::ui::plugins::params(ui, plugin, 220.0, target, Some(sel_idx)) {
                                                *sync_needed = true;
                                            }
                                        } else if is_open {
                                            ui.separator();
                                            let fx =
                                                &mut project.mixer_tracks[sel_idx].effects[slot];
                                            let labels = fx.param_labels();
                                            ui.horizontal(|ui| {
                                                if labels[0] != "-" {
                                                    ui.allocate_ui_with_layout(egui::vec2(52.0, 52.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                                                        crate::ui::theme::automatable(ui, crate::model::AutoTarget::FxParam { track: sel_idx, fx_id, param: 0 });
                                                        if fl_knob(
                                                            ui,
                                                            &mut fx.p1,
                                                            0.0..=1.0,
                                                            0.5,
                                                            22.0,
                                                            false,
                                                            FL_ORANGE,
                                                            hint,
                                                            labels[0],
                                                        ) {
                                                            *sync_needed = true;
                                                        }
                                                        ui.label(
                                                            RichText::new(labels[0])
                                                                .size(9.0)
                                                                .color(TEXT_DIM),
                                                        );
                                                    });
                                                }
                                                if labels[1] != "-" {
                                                    ui.allocate_ui_with_layout(egui::vec2(52.0, 52.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                                                        crate::ui::theme::automatable(ui, crate::model::AutoTarget::FxParam { track: sel_idx, fx_id, param: 1 });
                                                        if fl_knob(
                                                            ui,
                                                            &mut fx.p2,
                                                            0.0..=1.0,
                                                            0.5,
                                                            22.0,
                                                            false,
                                                            FL_ORANGE,
                                                            hint,
                                                            labels[1],
                                                        ) {
                                                            *sync_needed = true;
                                                        }
                                                        ui.label(
                                                            RichText::new(labels[1])
                                                                .size(9.0)
                                                                .color(TEXT_DIM),
                                                        );
                                                    });
                                                }
                                                if labels[2] != "-" {
                                                    ui.allocate_ui_with_layout(egui::vec2(52.0, 52.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                                                        crate::ui::theme::automatable(ui, crate::model::AutoTarget::FxParam { track: sel_idx, fx_id, param: 2 });
                                                        if fl_knob(
                                                            ui,
                                                            &mut fx.p3,
                                                            0.0..=1.0,
                                                            0.5,
                                                            22.0,
                                                            false,
                                                            FL_ORANGE,
                                                            hint,
                                                            labels[2],
                                                        ) {
                                                            *sync_needed = true;
                                                        }
                                                        ui.label(
                                                            RichText::new(labels[2])
                                                                .size(9.0)
                                                                .color(TEXT_DIM),
                                                        );
                                                    });
                                                }
                                                if labels[3] != "-" {
                                                    ui.allocate_ui_with_layout(egui::vec2(52.0, 52.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                                                        crate::ui::theme::automatable(ui, crate::model::AutoTarget::FxParam { track: sel_idx, fx_id, param: 3 });
                                                        if fl_knob(
                                                            ui,
                                                            &mut fx.p4,
                                                            0.0..=1.0,
                                                            0.5,
                                                            22.0,
                                                            false,
                                                            FL_ORANGE,
                                                            hint,
                                                            labels[3],
                                                        ) {
                                                            *sync_needed = true;
                                                        }
                                                        ui.label(
                                                            RichText::new(labels[3])
                                                                .size(9.0)
                                                                .color(TEXT_DIM),
                                                        );
                                                    });
                                                }
                                            });
                                        }
                                    });
                                ui.add_space(3.0);
                            }
                            // Ranuras libres numeradas, como en FL: pulsa una para cargar un efecto
                            for slot in fx_len..10 {
                                let label = RichText::new(format!("▸ Ranura {}", slot + 1)).size(10.5).color(TEXT_DIM);
                                ui.menu_button(label, |ui| {
                                    plugin_menu(ui);
                                    ui.separator();
                                    for fx_t in EffectType::ALL {
                                        if ui.button(fx_t.label()).clicked() {
                                            let fx_id = project.alloc_id();
                                            project.mixer_tracks[sel_idx].effects.push(MixerEffect::new(fx_id, fx_t));
                                            *expanded_fx_id = Some(fx_id);
                                            *sync_needed = true;
                                            ui.close();
                                        }
                                    }
                                });
                            }
                        });

                    if let Some(i) = remove_fx {
                        project.mixer_tracks[sel_idx].effects.remove(i);
                        *sync_needed = true;
                    }
                    if let Some(i) = move_up {
                        project.mixer_tracks[sel_idx].effects.swap(i, i - 1);
                        *sync_needed = true;
                    }
                        });
                    });
                    });

                        });
                });
                });
        });
    });
    if close {
        windows.mixer = false;
    }
}

/// Envíos y sidechain de la pista seleccionada
fn draw_routing(
    ui: &mut egui::Ui,
    project: &mut ProjectState,
    idx: usize,
    hint: &mut String,
    sync_needed: &mut bool,
    telemetry: &AudioTelemetry,
) {
    let names: Vec<String> = project
        .mixer_tracks
        .iter()
        .map(|t| t.name.clone())
        .collect();
    let candidates: Vec<usize> = (1..names.len())
        .filter(|&to| crate::routing::can_send(&project.mixer_tracks, idx, to))
        .collect();
    let track = &mut project.mixer_tracks[idx];
    egui::Frame::new()
        .fill(BG_WELL)
        .stroke(Stroke::new(1.0_f32, BORDER_DARK))
        .corner_radius(3)
        .inner_margin(egui::Margin::same(4))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if idx > 0 {
                    let mut armed = track.record_input.is_some();
                    if ui
                        .checkbox(&mut armed, "Grabar")
                        .on_hover_text("Armar esta inserción para grabación multipista")
                        .changed()
                    {
                        track.record_input = armed.then_some(0);
                        *sync_needed = true;
                    }
                    if ui
                        .checkbox(&mut track.input_monitor, "Escuchar")
                        .on_hover_text(
                            "Escuchar la entrada a través de los efectos de esta inserción",
                        )
                        .changed()
                    {
                        *sync_needed = true;
                    }
                    if track.input_monitor && track.record_input.is_none() {
                        ui.label("Entrada 1 (mono)");
                    }
                    if let Some(input) = &mut track.record_input {
                        ui.label("Entrada");
                        let mut one_based = *input as u32 + 1;
                        if ui
                            .add(egui::DragValue::new(&mut one_based).range(1..=64))
                            .changed()
                        {
                            *input = (one_based - 1) as u16;
                            *sync_needed = true;
                        }
                        if ui
                            .checkbox(&mut track.record_stereo, "Estéreo (+1)")
                            .changed()
                        {
                            *sync_needed = true;
                        }
                    }
                }
                ui.label(RichText::new("ENVÍOS").size(9.5).strong().color(TEXT_DIM));
                if idx > 0
                    && ui
                        .checkbox(&mut track.route_to_master, "Al Master")
                        .changed()
                {
                    *sync_needed = true;
                }
                if idx > 0 {
                    let device_channels = telemetry.device_channels.load(std::sync::atomic::Ordering::Relaxed);
                    if let Some(p) = track.output_pair.filter(|p| device_channels > 0 && (*p as u32) * 2 + 1 >= device_channels) {
                        ui.colored_label(
                            Color32::from_rgb(235, 165, 65),
                            format!("⚠ El dispositivo no tiene las salidas {}-{}: sale por el Maestro", p * 2 + 1, p * 2 + 2),
                        );
                    }
                    let label = |pair: Option<u16>| match pair {
                        None => "Maestro".to_string(),
                        Some(p) => format!("Salida {}-{}", p * 2 + 1, p * 2 + 2),
                    };
                    egui::ComboBox::from_id_salt(("mixer_output_pair", idx))
                        .selected_text(label(track.output_pair))
                        .width(88.0)
                        .show_ui(ui, |ui| {
                            for choice in std::iter::once(None).chain((0..8u16).map(Some)) {
                                if ui.selectable_value(&mut track.output_pair, choice, label(choice)).changed() {
                                    *sync_needed = true;
                                }
                            }
                        })
                        .response
                        .on_hover_text("Saca la pista directa a un par de canales del dispositivo, sin pasar por el Maestro. Al exportar se mezcla en el Maestro.");
                }
                ui.menu_button(RichText::new("+ Envío").size(10.0), |ui| {
                    if candidates.is_empty() {
                        ui.label("No hay destinos sin realimentación");
                    }
                    egui::ScrollArea::vertical()
                        .max_height(320.0)
                        .show(ui, |ui| {
                            for &to in &candidates {
                                if !track.sends.iter().any(|s| s.0 == to)
                                    && ui.button(format!("{to}. {}", names[to])).clicked()
                                {
                                    track.sends.push((to, 0.7));
                                    *sync_needed = true;
                                    ui.close();
                                }
                            }
                        });
                });
            });
            let mut remove = None;
            ui.horizontal_wrapped(|ui| {
                for (i, send) in track.sends.iter_mut().enumerate() {
                    let label = format!(
                        "Envío a {} (clic derecho en el número: quitar)",
                        names[send.0]
                    );
                    crate::ui::theme::automatable(
                        ui,
                        crate::model::AutoTarget::SendLevel {
                            from: idx,
                            to: send.0,
                        },
                    );
                    if fl_knob(
                        ui,
                        &mut send.1,
                        0.0..=1.0,
                        0.7,
                        20.0,
                        false,
                        FL_GREEN,
                        hint,
                        &label,
                    ) {
                        *sync_needed = true;
                    }
                    if ui
                        .small_button(format!("a {}", send.0))
                        .on_hover_text(label)
                        .secondary_clicked()
                    {
                        remove = Some(i);
                    }
                }
            });
            if let Some(i) = remove {
                track.sends.remove(i);
                *sync_needed = true;
            }

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("SIDECHAIN")
                        .size(9.5)
                        .strong()
                        .color(TEXT_DIM),
                );
                let mut from = track.sidechain.map(|s| s.0);
                egui::ComboBox::from_id_salt("sidechain_from")
                    .selected_text(
                        from.map(|f| names[f].clone())
                            .unwrap_or_else(|| "Desactivado".into()),
                    )
                    .width(96.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut from, None, "Desactivado");
                        for source in (1..names.len()).filter(|s| *s != idx) {
                            ui.selectable_value(
                                &mut from,
                                Some(source),
                                format!("{source}. {}", names[source]),
                            );
                        }
                    });
                if from != track.sidechain.map(|s| s.0) {
                    track.sidechain = from.map(|f| (f, track.sidechain.map_or(0.7, |s| s.1)));
                    *sync_needed = true;
                }
                if let Some((_, amount)) = &mut track.sidechain {
                    if fl_knob(
                        ui,
                        amount,
                        0.0..=1.0,
                        0.7,
                        20.0,
                        false,
                        FL_ORANGE,
                        hint,
                        "Intensidad del sidechain",
                    ) {
                        *sync_needed = true;
                    }
                }
            });
        });
}

/// Nombre de pista girado 90°, leído de abajo arriba como en FL
fn vertical_name(ui: &mut egui::Ui, name: &str) {
    const HEIGHT: f32 = 68.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(48.0, HEIGHT), Sense::hover());
    let font = egui::FontId::proportional(10.5);
    let mut job = egui::text::LayoutJob::simple_singleline(name.to_owned(), font, TEXT_MAIN);
    job.wrap = egui::text::TextWrapping::truncate_at_width(HEIGHT - 4.0);
    let galley = ui.painter().layout_job(job);
    let pos = Pos2::new(
        rect.center().x - galley.size().y * 0.5,
        rect.center().y + galley.size().x * 0.5,
    );
    ui.painter().add(
        egui::epaint::TextShape::new(pos, galley, TEXT_MAIN)
            .with_angle(-std::f32::consts::FRAC_PI_2),
    );
    response.on_hover_text(name);
}

/// Efectos CLAP instalados
fn plugin_menu(ui: &mut egui::Ui) {
    ui.menu_button("Plugins CLAP / VST3", |ui| {
        let list = crate::ui::plugins::installed(ui.ctx());
        if ui.button("Volver a buscar").clicked() {
            crate::ui::plugins::rescan(ui.ctx());
        }
        ui.separator();
        if list.iter().all(|p| p.instrument) {
            ui.label("No hay efectos en ~/.clap, ~/.vst3 ni /usr/lib");
        }
        egui::ScrollArea::vertical()
            .max_height(320.0)
            .show(ui, |ui| {
                for info in list.iter().filter(|p| !p.instrument) {
                    if ui
                        .button(&info.name)
                        .on_hover_text(info.path.display().to_string())
                        .clicked()
                    {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(egui::Id::new("plugin_request"), info.clone())
                        });
                        ui.close();
                    }
                }
            });
    });
}

/// Iconos de estado de la pista (apagados si no aplican): enlace/envíos, entrada de grabación,
/// escucha de la entrada y efectos cargados
fn status_icons(ui: &mut egui::Ui, t: &crate::model::MixerTrack) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(46.0, 13.0), Sense::hover());
    let p = ui.painter();
    let items = [
        (!t.sends.is_empty() || t.sidechain.is_some(), "Enlazada: tiene envíos o sidechain"),
        (t.record_input.is_some(), "Armada para grabar"),
        (t.input_monitor, "Escuchando la entrada"),
        (!t.effects.is_empty(), "Tiene efectos"),
        (t.frozen.is_some(), "Congelada a audio"),
    ];
    let step = rect.width() / items.len() as f32;
    for (i, (on, _)) in items.iter().enumerate() {
        let c = Pos2::new(rect.left() + step * (i as f32 + 0.5), rect.center().y);
        let col = if *on { FL_ORANGE } else { Color32::from_rgb(80, 90, 100) };
        let s = Stroke::new(1.3_f32, col);
        let pt = |x: f32, y: f32| Pos2::new(c.x + x, c.y + y);
        match i {
            0 => {
                // dos eslabones
                p.rect_stroke(Rect::from_center_size(pt(-2.0, 0.0), Vec2::new(6.0, 4.0)), 2, s, egui::StrokeKind::Inside);
                p.rect_stroke(Rect::from_center_size(pt(2.0, 0.0), Vec2::new(6.0, 4.0)), 2, s, egui::StrokeKind::Inside);
            }
            1 => {
                // micrófono
                p.rect_stroke(Rect::from_center_size(pt(0.0, -1.5), Vec2::new(3.5, 5.0)), 2, s, egui::StrokeKind::Inside);
                p.line_segment([pt(0.0, 2.0), pt(0.0, 4.5)], s);
                p.line_segment([pt(-2.0, 4.5), pt(2.0, 4.5)], s);
            }
            2 => {
                // auriculares
                p.add(egui::Shape::line(vec![pt(-4.0, 3.0), pt(-4.0, -1.0), pt(-2.0, -4.0), pt(2.0, -4.0), pt(4.0, -1.0), pt(4.0, 3.0)], s));
                p.rect_filled(Rect::from_center_size(pt(-4.0, 2.5), Vec2::new(2.5, 4.0)), 1, col);
                p.rect_filled(Rect::from_center_size(pt(4.0, 2.5), Vec2::new(2.5, 4.0)), 1, col);
            }
            4 => {
                // copo de nieve: congelada
                for a in 0..3 {
                    let ang = a as f32 * std::f32::consts::PI / 3.0;
                    let (dx, dy) = (ang.cos() * 4.5, ang.sin() * 4.5);
                    p.line_segment([pt(-dx, -dy), pt(dx, dy)], s);
                }
            }
            _ => {
                // efectos: pequeña onda
                p.add(egui::Shape::line(vec![pt(-4.5, 1.0), pt(-2.0, -3.0), pt(0.0, 3.0), pt(2.0, -3.0), pt(4.5, 1.0)], s));
            }
        }
    }
    if let Some(pos) = resp.hover_pos() {
        let i = (((pos.x - rect.left()) / step) as usize).min(items.len() - 1);
        let tip = format!("{}{}", items[i].1, if items[i].0 { "" } else { " (no)" });
        resp.on_hover_text(tip);
    }
}

/// Ecualizador integrado de la inserción, como el de cada inserción de FL: a la izquierda la curva de respuesta
/// (arrastra cada punto: horizontal = frecuencia, vertical = nivel), a su derecha un fader de nivel por banda y,
/// debajo, una fila de perillas de frecuencia y otra de ancho (Q)
fn draw_insert_eq(ui: &mut egui::Ui, project: &mut ProjectState, idx: usize, hint: &mut String, sync_needed: &mut bool) {
    let track = &mut project.mixer_tracks[idx];
    if track.eq_bands.len() != 3 {
        track.eq_bands = crate::model::default_insert_eq();
    }
    const COLORS: [Color32; 3] = [Color32::from_rgb(235, 110, 100), Color32::from_rgb(110, 210, 140), Color32::from_rgb(78, 168, 222)];
    const NAMES: [&str; 3] = ["Graves", "Medios", "Agudos"];
    let to_x = |freq: f32, rect: Rect| rect.left() + (freq / 20.0).max(1.0).ln() / 1000.0_f32.ln() * rect.width();
    let to_y = |db: f32, rect: Rect| rect.center().y - db.clamp(-18.0, 18.0) / 18.0 * rect.height() * 0.5;
    egui::Frame::new()
        .fill(BG_WELL)
        .stroke(Stroke::new(1.0_f32, BORDER_DARK))
        .corner_radius(3)
        .inner_margin(egui::Margin::same(4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                // curva de respuesta (20 Hz a 20 kHz, ±18 dB) con un punto arrastrable por banda
                let (rect, _) = ui.allocate_exact_size(Vec2::new(150.0, 118.0), Sense::hover());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, CornerRadius::same(2), BG_PANEL_DARK);
                for freq in [50.0, 100.0, 500.0, 1000.0, 5000.0, 10000.0] {
                    let x = to_x(freq, rect);
                    painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(1.0_f32, BORDER_DARK.gamma_multiply(0.6)));
                }
                for db in [-12.0, -6.0, 6.0, 12.0] {
                    let y = to_y(db, rect);
                    painter.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], Stroke::new(1.0_f32, BORDER_DARK.gamma_multiply(0.6)));
                }
                painter.line_segment(
                    [Pos2::new(rect.left(), rect.center().y), Pos2::new(rect.right(), rect.center().y)],
                    Stroke::new(1.0_f32, BORDER_DARK),
                );
                let points: Vec<Pos2> = (0..=60)
                    .map(|i| {
                        let freq = 20.0 * 1000.0_f32.powf(i as f32 / 60.0);
                        Pos2::new(rect.left() + i as f32 / 60.0 * rect.width(), to_y(crate::eq::magnitude_db(&track.eq_bands, freq, 44100.0), rect))
                    })
                    .collect();
                painter.add(egui::Shape::line(points, Stroke::new(1.5_f32, FL_ORANGE)));
                for (i, band) in track.eq_bands.iter_mut().enumerate() {
                    let center = Pos2::new(to_x(band.freq, rect), to_y(band.gain_db, rect));
                    let handle = Rect::from_center_size(center, Vec2::splat(14.0));
                    let response = ui
                        .interact(handle, ui.id().with(("eq_handle", idx, i)), Sense::click_and_drag())
                        .on_hover_text(format!("{}: {:.0} Hz, {:+.1} dB (doble clic: 0 dB)", NAMES[i], band.freq, band.gain_db));
                    if response.dragged() {
                        if let Some(pos) = response.interact_pointer_pos() {
                            let t = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                            band.freq = (20.0 * 1000.0_f32.powf(t)).clamp(20.0, 20000.0);
                            band.gain_db = ((rect.center().y - pos.y) / (rect.height() * 0.5) * 18.0).clamp(-crate::eq::MAX_GAIN_DB, crate::eq::MAX_GAIN_DB);
                            *sync_needed = true;
                        }
                    }
                    if response.double_clicked() {
                        band.gain_db = 0.0;
                        *sync_needed = true;
                    }
                    painter.circle_filled(center, 5.0, COLORS[i]);
                    painter.circle_stroke(center, 5.0, Stroke::new(1.0_f32, Color32::BLACK));
                }
                // un fader de nivel por banda, a la derecha de la curva
                for (i, band) in track.eq_bands.iter_mut().enumerate() {
                    ui.spacing_mut().slider_width = 114.0;
                    let fader = ui
                        .add(egui::Slider::new(&mut band.gain_db, -crate::eq::MAX_GAIN_DB..=crate::eq::MAX_GAIN_DB).vertical().show_value(false))
                        .on_hover_text(format!("{}: {:+.1} dB (doble clic: 0 dB)", NAMES[i], band.gain_db));
                    if fader.double_clicked() {
                        band.gain_db = 0.0;
                    }
                    if fader.changed() || fader.double_clicked() {
                        *sync_needed = true;
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Ecualizador").size(10.5).color(TEXT_DIM));
            });
            // perillas: fila de frecuencia (20 Hz a 20 kHz) y fila de ancho de banda (Q), en escala logarítmica
            for (row, label) in [("Frecuencia", "="), ("Ancho (Q)", "↔")].into_iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(label.1).size(11.0).color(TEXT_DIM)).on_hover_text(label.0);
                    for (i, band) in track.eq_bands.iter_mut().enumerate() {
                        let (value, low, high) = if row == 0 { (band.freq, 20.0_f32, 20000.0_f32) } else { (band.q, 0.2, 10.0) };
                        let mut norm = (value / low).max(1.0).ln() / (high / low).ln();
                        let default = if row == 0 { crate::model::default_insert_eq()[i].freq } else { crate::model::default_insert_eq()[i].q };
                        let default_norm = (default / low).max(1.0).ln() / (high / low).ln();
                        let text = if row == 0 { format!("{} {:.0} Hz", NAMES[i], value) } else { format!("{} Q {:.2}", NAMES[i], value) };
                        if fl_knob(ui, &mut norm, 0.0..=1.0, default_norm, 22.0, false, COLORS[i], hint, &text) {
                            let new = low * (high / low).powf(norm.clamp(0.0, 1.0));
                            if row == 0 { band.freq = new } else { band.q = new }
                            *sync_needed = true;
                        }
                    }
                });
            }
        });
}

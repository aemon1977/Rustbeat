use crate::audio::{AudioCommand, AudioEngineHandle};
use crate::model::{ChannelInstrument, DrumType, LoopMode, ProjectState, SynthParams};
use crate::ui::theme::{
    BG_HEADER, BG_PANEL, BG_WELL, BORDER_DARK, BORDER_LIGHT, FL_GREEN, FL_ORANGE, STEP_EVEN_OFF,
    STEP_ODD_OFF, STEP_ON, STEP_ON_HIGH, TEXT_DIM, TEXT_MAIN, fl_knob, fl_led_button, rgb,
};
use crate::ui::toolbar::WindowVisibility;
use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GraphMode {
    Off,
    Velocity,
    Pan,
    Pitch,
}

#[allow(clippy::too_many_arguments)]
pub fn draw_channel_rack(
    ctx: &egui::Context,
    project: &mut ProjectState,
    audio: &AudioEngineHandle,
    windows: &mut WindowVisibility,
    graph_mode: &mut GraphMode,
    hint: &mut String,
    sync_needed: &mut bool,
    reset_pos: bool,
    avail_rect: Rect,
) {
    let layout_rect = crate::ui::layout::zones(avail_rect).rack;
    let mut win = egui::Window::new(
        RichText::new("Channel Rack — Secuenciador")
            .strong()
            .size(12.0),
    )
    .id(egui::Id::new("fl_win_channel_rack"))
    .open(&mut windows.channel_rack)
    .resizable(true)
    .movable(true)
    .collapsible(true)
    .default_rect(layout_rect)
    .min_width(280.0)
    .min_height(190.0)
    .constrain_to(avail_rect);

    if reset_pos {
        win = win.current_pos(layout_rect.min);
    }

    let mut close = false;
    let win = crate::ui::winbar::dock(ctx, "fl_win_channel_rack", avail_rect, layout_rect, win);
    win.show(ctx, |ui| {
        let bar = crate::ui::winbar::bar(ui, "fl_win_channel_rack", "Channel Rack — Secuenciador");
        close = bar.close;
        if bar.minimized {
            return;
        }
        // la ventana llena siempre su zona, aunque el contenido sea más pequeño
        ui.set_min_size(ui.available_size());
        let Some(pat_idx) = project
            .patterns
            .iter()
            .position(|p| p.id == project.active_pattern_id)
        else {
            return;
        };

        // Barra superior del Channel Rack
        egui::Frame::new()
            .fill(BG_HEADER)
            .corner_radius(3)
            .inner_margin(egui::Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let pat_col = rgb(project.patterns[pat_idx].color);
                    ui.colored_label(pat_col, "■");
                    let name = ui.add(
                        egui::TextEdit::singleline(&mut project.patterns[pat_idx].name)
                            .desired_width(92.0),
                    );
                    if ui
                        .ctx()
                        .data_mut(|d| d.remove_temp::<bool>(egui::Id::new("rename_pattern")))
                        .unwrap_or(false)
                    {
                        name.request_focus();
                    }

                    ui.separator();
                    ui.label(RichText::new("Comp.:").size(10.5).color(TEXT_DIM));
                    let per_bar = project.steps_per_bar() as usize;
                    let mut bars = project.patterns[pat_idx].length_steps.div_ceil(per_bar);
                    if ui
                        .add(egui::DragValue::new(&mut bars).range(1..=64).speed(0.08))
                        .on_hover_text(
                            "Longitud del patrón en compases (arrastra o doble clic para escribir)",
                        )
                        .changed()
                    {
                        let length = bars * per_bar;
                        project.patterns[pat_idx].length_steps = length;
                        for data in project.patterns[pat_idx].channels.values_mut() {
                            data.ensure_len(length);
                        }
                        *sync_needed = true;
                    }

                    ui.separator();
                    ui.label(RichText::new("Swing:").size(10.5).color(TEXT_DIM));
                    ui.spacing_mut().slider_width = 56.0;
                    let sw = ui.add(
                        egui::Slider::new(&mut project.swing, 0.0..=0.75)
                            .show_value(false)
                            .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
                    );
                    if sw.changed() {
                        *sync_needed = true;
                    }
                    if sw.hovered() {
                        *hint = format!("Swing global: {:.0}%", project.swing * 100.0);
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let g_on = *graph_mode != GraphMode::Off;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Gráfico").size(10.5).color(if g_on {
                                        Color32::BLACK
                                    } else {
                                        TEXT_MAIN
                                    }),
                                )
                                .fill(if g_on {
                                    FL_ORANGE
                                } else {
                                    BG_PANEL
                                }),
                            )
                            .on_hover_text(
                                "Mostrar/ocultar Editor Gráfico (Velocidad / Pan / Tono)",
                            )
                            .clicked()
                        {
                            *graph_mode = if g_on {
                                GraphMode::Off
                            } else {
                                GraphMode::Velocity
                            };
                        }

                        ui.menu_button(RichText::new("+ Añadir").size(10.5).strong(), |ui| {
                            ui.label(RichText::new("Batería").size(10.0).color(TEXT_DIM));
                            for d in DrumType::ALL {
                                if ui.button(d.label()).clicked() {
                                    project.add_channel_drum(d);
                                    *sync_needed = true;
                                    ui.close();
                                }
                            }
                            ui.separator();
                            ui.label(
                                RichText::new("Sintetizadores 3xOsc")
                                    .size(10.0)
                                    .color(TEXT_DIM),
                            );
                            for p in SynthParams::PRESETS {
                                if ui.button(p).clicked() {
                                    project.add_channel_synth(p);
                                    *sync_needed = true;
                                    ui.close();
                                }
                            }
                        });
                    });
                });
            });

        ui.add_space(4.0);

        let is_playing = audio
            .telemetry
            .is_playing
            .load(std::sync::atomic::Ordering::Relaxed);
        let pat_len = project.patterns[pat_idx].length_steps;
        let current_step = if is_playing && project.loop_mode == LoopMode::Pattern {
            (audio.telemetry.playhead_step().floor() as usize) % pat_len.max(1)
        } else {
            usize::MAX
        };

        let mut delete_channel_id: Option<String> = None;
        let mut open_piano_roll_for: Option<String> = None;
        let mut open_plugin_for: Option<String> = None;
        let mut fill_steps_cmd: Option<(String, usize)> = None;
        let mut clear_steps_cmd: Option<String> = None;
        let mut clone_channel_id: Option<String> = None;
        let mut move_channel_cmd: Option<(usize, isize)> = None;

        egui::ScrollArea::both()
            .max_height(if *graph_mode != GraphMode::Off {
                (ui.available_height() - 150.0).max(120.0)
            } else {
                ui.available_height().max(120.0)
            })
            .show(ui, |ui| {
                let channel_count = project.channels.len();
                for ch_idx in 0..channel_count {
                    let ch_id = project.channels[ch_idx].id.clone();
                    let ch_color = rgb(project.channels[ch_idx].color);
                    let is_selected = project.selected_channel_id == ch_id;

                    if !project.patterns[pat_idx].channels.contains_key(&ch_id) {
                        project.patterns[pat_idx].channels.insert(
                            ch_id.clone(),
                            crate::model::PatternChannelData::new(pat_len),
                        );
                    }

                    ui.horizontal(|ui| {
                        // 1. LED de Silenciar / Solo
                        let mut unmuted = !project.channels[ch_idx].muted;
                        let led_resp = fl_led_button(
                            ui,
                            &mut unmuted,
                            FL_GREEN,
                            "Silenciar/Activar (Clic derecho: Solo)",
                        );
                        if led_resp.clicked() {
                            project.channels[ch_idx].muted = !unmuted;
                            *sync_needed = true;
                        }
                        if led_resp.secondary_clicked() {
                            let cur_solo = project.channels[ch_idx].solo;
                            for c in &mut project.channels {
                                c.solo = false;
                            }
                            project.channels[ch_idx].solo = !cur_solo;
                            *sync_needed = true;
                        }

                        // 2. Knobs de Pan y Volumen
                        let ch_name_for_hint = project.channels[ch_idx].name.clone();
                        crate::ui::theme::automatable(
                            ui,
                            crate::model::AutoTarget::ChannelPan(
                                project.channels[ch_idx].id.clone(),
                            ),
                        );
                        if fl_knob(
                            ui,
                            &mut project.channels[ch_idx].pan,
                            -1.0..=1.0,
                            0.0,
                            19.0,
                            true,
                            FL_ORANGE,
                            hint,
                            &format!("{ch_name_for_hint} Panoramización"),
                        ) {
                            *sync_needed = true;
                        }
                        crate::ui::theme::automatable(
                            ui,
                            crate::model::AutoTarget::ChannelVolume(
                                project.channels[ch_idx].id.clone(),
                            ),
                        );
                        if fl_knob(
                            ui,
                            &mut project.channels[ch_idx].volume,
                            0.0..=1.2,
                            0.85,
                            19.0,
                            false,
                            FL_ORANGE,
                            hint,
                            &format!("{ch_name_for_hint} Volumen"),
                        ) {
                            *sync_needed = true;
                        }

                        // 3. Destino en la consola: «Maestro», o la inserción a la que va el canal (siempre a la vista)
                        let mx = project.channels[ch_idx].mixer_track;
                        let label = if mx == 0 { "M".to_string() } else { format!("{mx}") };
                        let ink = if mx == 0 { TEXT_DIM } else { FL_ORANGE };
                        let menu = ui
                            .scope(|ui| {
                                ui.set_min_size(Vec2::new(30.0, 22.0));
                                ui.menu_button(RichText::new(format!("→ {label}")).size(10.5).color(ink), |ui| {
                                    route_menu(ui, project, ch_idx, sync_needed);
                                })
                            })
                            .inner;
                        let destination = if mx == 0 { "el Maestro".to_string() } else { format!("la Inserción {mx}") };
                        menu.response.on_hover_text(format!("Este canal suena por {destination}. Pulsa para mandarlo a otra inserción de la consola"));

                        // Indicador de actividad: nivel de la pista de Mixer a la que va el canal
                        {
                            let mt = project.channels[ch_idx].mixer_track;
                            let (pl, pr) = if mt == 0 { (0.0, 0.0) } else { audio.telemetry.peak(mt) };
                            let level = pl.max(pr);
                            let (r, _) = ui.allocate_exact_size(Vec2::new(5.0, 22.0), Sense::hover());
                            let p = ui.painter();
                            p.rect_filled(r, CornerRadius::same(1), Color32::from_rgb(30, 35, 42));
                            let norm = (level.clamp(0.0, 1.2) / 1.15).powf(0.55).clamp(0.0, 1.0);
                            let h = norm * (r.height() - 2.0);
                            if h > 0.5 {
                                let col = if norm > 0.85 { crate::ui::theme::FL_RED } else if norm > 0.65 { Color32::from_rgb(245, 200, 60) } else { FL_GREEN };
                                p.rect_filled(
                                    Rect::from_min_max(Pos2::new(r.left() + 1.0, r.bottom() - 1.0 - h), Pos2::new(r.right() - 1.0, r.bottom() - 1.0)),
                                    CornerRadius::ZERO,
                                    col,
                                );
                                ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
                            }
                        }

                        // 4. Botón del canal estilo FL Studio
                        let btn_size = Vec2::new(118.0, 24.0);
                        let (btn_rect, btn_resp) = ui.allocate_exact_size(btn_size, Sense::click());
                        if ui.is_rect_visible(btn_rect) {
                            let p = ui.painter();
                            // Como en FL: el botón se rellena con el color del canal
                            let luma = 0.299 * ch_color.r() as f32 + 0.587 * ch_color.g() as f32 + 0.114 * ch_color.b() as f32;
                            let text_col = if luma > 150.0 { Color32::from_rgb(20, 24, 30) } else { Color32::WHITE };
                            p.rect_filled(btn_rect, CornerRadius::same(3), ch_color.gamma_multiply(if is_selected { 1.0 } else { 0.72 }));
                            p.rect_stroke(
                                btn_rect,
                                CornerRadius::same(3),
                                Stroke::new(
                                    if is_selected { 1.6_f32 } else { 1.0_f32 },
                                    if is_selected { Color32::WHITE } else { BORDER_DARK },
                                ),
                                egui::StrokeKind::Inside,
                            );

                            instrument_icon(p, Pos2::new(btn_rect.left() + 12.0, btn_rect.center().y), &project.channels[ch_idx].instrument, text_col);
                            let text_pos = Pos2::new(btn_rect.left() + 24.0, btn_rect.center().y);
                            p.text(
                                text_pos,
                                egui::Align2::LEFT_CENTER,
                                &project.channels[ch_idx].name,
                                egui::FontId::proportional(11.0),
                                text_col,
                            );
                        }
                        if btn_resp.clicked() {
                            project.selected_channel_id = ch_id.clone();
                            project.selected_mixer_track = project.channels[ch_idx].mixer_track;
                            if let ChannelInstrument::Drum(dp) =
                                &project.channels[ch_idx].instrument
                            {
                                audio.send(AudioCommand::PreviewDrum(dp.drum_type));
                            }
                            open_plugin_for = Some(ch_id.clone());
                        }
                        btn_resp.context_menu(|ui| {
                            if ui.button("Abrir Piano Roll").clicked() {
                                open_piano_roll_for = Some(ch_id.clone());
                                ui.close();
                            }
                            if ui.button("Ajustes del Canal / Sintetizador").clicked() {
                                open_plugin_for = Some(ch_id.clone());
                                ui.close();
                            }
                            ui.separator();
                            if ui.button("Rellenar cada 2 pasos").clicked() {
                                fill_steps_cmd = Some((ch_id.clone(), 2));
                                ui.close();
                            }
                            if ui.button("Rellenar cada 4 pasos").clicked() {
                                fill_steps_cmd = Some((ch_id.clone(), 4));
                                ui.close();
                            }
                            if ui.button("Rellenar cada 8 pasos").clicked() {
                                fill_steps_cmd = Some((ch_id.clone(), 8));
                                ui.close();
                            }
                            if ui.button("Limpiar pasos / notas").clicked() {
                                clear_steps_cmd = Some(ch_id.clone());
                                ui.close();
                            }
                            ui.separator();
                            if ch_idx > 0 && ui.button("Subir canal").clicked() {
                                move_channel_cmd = Some((ch_idx, -1));
                                ui.close();
                            }
                            if ch_idx + 1 < channel_count && ui.button("Bajar canal").clicked() {
                                move_channel_cmd = Some((ch_idx, 1));
                                ui.close();
                            }
                            if ui.button("Clonar canal").clicked() {
                                clone_channel_id = Some(ch_id.clone());
                                ui.close();
                            }
                            if project.channels.len() > 1 && ui.button("Eliminar canal").clicked() {
                                delete_channel_id = Some(ch_id.clone());
                                ui.close();
                            }
                        });

                        // 5. Secuenciador de pasos o Vista previa de Piano Roll
                        let pat_ch = project.patterns[pat_idx].channels.get_mut(&ch_id).unwrap();
                        pat_ch.ensure_len(pat_len);

                        if !pat_ch.notes.is_empty() {
                            let total_w = (pat_len as f32 * 18.0).max(288.0);
                            let (pr_rect, pr_resp) =
                                ui.allocate_exact_size(Vec2::new(total_w, 24.0), Sense::click());
                            if ui.is_rect_visible(pr_rect) {
                                let p = ui.painter();
                                p.rect_filled(pr_rect, CornerRadius::same(2), BG_WELL);
                                p.rect_stroke(
                                    pr_rect,
                                    CornerRadius::same(2),
                                    Stroke::new(1.0_f32, BORDER_DARK),
                                    egui::StrokeKind::Inside,
                                );
                                let min_p =
                                    pat_ch.notes.iter().map(|n| n.pitch).min().unwrap_or(48);
                                let max_p =
                                    pat_ch.notes.iter().map(|n| n.pitch).max().unwrap_or(72);
                                let pitch_span = (max_p - min_p).max(12) as f32;
                                for n in &pat_ch.notes {
                                    let x0 = pr_rect.left()
                                        + (n.start_step / pat_len as f32) * pr_rect.width();
                                    let x1 = pr_rect.left()
                                        + ((n.start_step + n.duration_steps) / pat_len as f32)
                                            * pr_rect.width();
                                    let norm_y = (n.pitch - min_p) as f32 / pitch_span;
                                    let y =
                                        pr_rect.bottom() - 3.0 - norm_y * (pr_rect.height() - 6.0);
                                    p.rect_filled(
                                        Rect::from_min_max(
                                            Pos2::new(x0, y - 1.5),
                                            Pos2::new(x1.max(x0 + 3.0), y + 1.5),
                                        ),
                                        CornerRadius::ZERO,
                                        FL_GREEN,
                                    );
                                }
                                if current_step < pat_len {
                                    let px = pr_rect.left()
                                        + (current_step as f32 / pat_len as f32) * pr_rect.width();
                                    p.line_segment(
                                        [
                                            Pos2::new(px, pr_rect.top()),
                                            Pos2::new(px, pr_rect.bottom()),
                                        ],
                                        Stroke::new(1.5_f32, FL_ORANGE),
                                    );
                                }
                            }
                            if pr_resp.clicked() {
                                open_piano_roll_for = Some(ch_id.clone());
                            }
                            if pr_resp.hovered() {
                                *hint = format!(
                                    "{} (Piano Roll: {} notas — Clic para editar)",
                                    ch_name_for_hint,
                                    pat_ch.notes.len()
                                );
                            }
                        } else {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for s in 0..pat_len {
                                if s > 0 && s % 4 == 0 {
                                    ui.add_space(4.0);
                                }
                                let is_odd_group = (s / 4) % 2 == 1;
                                let step_active = pat_ch.steps[s].active;
                                let step_rect_size = Vec2::new(15.0, 24.0);
                                let (s_rect, s_resp) =
                                    ui.allocate_exact_size(step_rect_size, Sense::click_and_drag());

                                let (pressed, down) = ui.input(|i| {
                                    (i.pointer.primary_pressed(), i.pointer.primary_down())
                                });
                                let paint_id = egui::Id::new("step_paint");
                                let mut paint: Option<bool> =
                                    ui.ctx().data(|d| d.get_temp(paint_id)).flatten();
                                let change = step_gesture(
                                    pressed,
                                    down,
                                    s_resp.contains_pointer(),
                                    step_active,
                                    &mut paint,
                                );
                                ui.ctx().data_mut(|d| d.insert_temp(paint_id, paint));

                                if let Some(active) = change {
                                    pat_ch.steps[s].active = active;
                                    project.selected_channel_id = ch_id.clone();
                                    *sync_needed = true;
                                } else if s_resp.secondary_clicked()
                                    || (s_resp.hovered()
                                        && ui.input(|i| i.pointer.secondary_down()))
                                {
                                    pat_ch.steps[s].active = false;
                                    *sync_needed = true;
                                }

                                if ui.is_rect_visible(s_rect) {
                                    let p = ui.painter();
                                    let is_playhead = s == current_step;
                                    let fill = if pat_ch.steps[s].active {
                                        if is_playhead { STEP_ON_HIGH } else { STEP_ON }
                                    } else if is_odd_group {
                                        STEP_ODD_OFF
                                    } else {
                                        STEP_EVEN_OFF
                                    };
                                    p.rect_filled(s_rect, CornerRadius::same(2), fill);
                                    p.rect_stroke(
                                        s_rect,
                                        CornerRadius::same(2),
                                        Stroke::new(
                                            1.0_f32,
                                            if is_playhead {
                                                FL_ORANGE
                                            } else if s_resp.hovered() {
                                                BORDER_LIGHT
                                            } else {
                                                BORDER_DARK
                                            },
                                        ),
                                        egui::StrokeKind::Inside,
                                    );
                                    if pat_ch.steps[s].active {
                                        let slit = Rect::from_min_max(
                                            s_rect.min + Vec2::new(3.0, 3.0),
                                            Pos2::new(s_rect.right() - 3.0, s_rect.top() + 5.5),
                                        );
                                        p.rect_filled(
                                            slit,
                                            CornerRadius::same(1),
                                            Color32::from_rgb(255, 240, 210),
                                        );
                                    }
                                }
                            }
                        }
                    });
                    ui.add_space(2.0);
                }

                // Fila inferior de LED del cabezal de reproducción
                if !project.channels.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(203.0);
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for s in 0..pat_len {
                            if s > 0 && s % 4 == 0 {
                                ui.add_space(4.0);
                            }
                            let (led_r, _) =
                                ui.allocate_exact_size(Vec2::new(15.0, 6.0), Sense::hover());
                            if ui.is_rect_visible(led_r) {
                                let lit = s == current_step;
                                ui.painter().rect_filled(
                                    led_r,
                                    CornerRadius::same(2),
                                    if lit {
                                        FL_ORANGE
                                    } else {
                                        Color32::from_rgb(30, 34, 40)
                                    },
                                );
                            }
                        }
                    });
                }
            });

        // Aplicar acciones diferidas
        if let Some(cid) = open_piano_roll_for {
            project.selected_channel_id = cid;
            windows.piano_roll = true;
        }
        if let Some(cid) = open_plugin_for {
            project.selected_channel_id = cid;
            windows.plugin_editor = true;
        }
        if let Some((cid, stride)) = fill_steps_cmd {
            if let Some(d) = project.patterns[pat_idx].channels.get_mut(&cid) {
                d.notes.clear();
                for (i, st) in d.steps.iter_mut().enumerate() {
                    st.active = i % stride == 0;
                }
                *sync_needed = true;
            }
        }
        if let Some(cid) = clear_steps_cmd {
            if let Some(d) = project.patterns[pat_idx].channels.get_mut(&cid) {
                d.notes.clear();
                for st in &mut d.steps {
                    st.active = false;
                }
                *sync_needed = true;
            }
        }
        if let Some((idx, dir)) = move_channel_cmd {
            let target = (idx as isize + dir) as usize;
            if target < project.channels.len() {
                project.channels.swap(idx, target);
                *sync_needed = true;
            }
        }
        if let Some(cid) = clone_channel_id {
            if let Some(orig) = project.channels.iter().find(|c| c.id == cid).cloned() {
                let mut cloned = orig;
                let new_id = format!("ch_clone_{}", project.alloc_id());
                cloned.id = new_id.clone();
                cloned.name = format!("{} #2", cloned.name);
                project.channels.push(cloned);
                for p in &mut project.patterns {
                    p.channels.insert(
                        new_id.clone(),
                        crate::model::PatternChannelData::new(p.length_steps),
                    );
                }
                *sync_needed = true;
            }
        }
        if let Some(cid) = delete_channel_id {
            project.channels.retain(|c| c.id != cid);
            for p in &mut project.patterns {
                p.channels.remove(&cid);
            }
            if project.selected_channel_id == cid {
                project.selected_channel_id = project
                    .channels
                    .first()
                    .map(|c| c.id.clone())
                    .unwrap_or_default();
            }
            *sync_needed = true;
        }

        // Editor Gráfico por paso (Velocidad / Panoramización / Tono)
        if *graph_mode != GraphMode::Off {
            ui.separator();
            ui.horizontal(|ui| {
                let sel_name = project
                    .selected_channel()
                    .map(|c| c.name.as_str())
                    .unwrap_or("Ninguno");
                ui.label(
                    RichText::new(format!("Editor Gráfico ({sel_name}):"))
                        .size(10.5)
                        .strong()
                        .color(FL_ORANGE),
                );
                ui.selectable_value(graph_mode, GraphMode::Velocity, "Velocidad");
                ui.selectable_value(graph_mode, GraphMode::Pan, "Panoramización");
                ui.selectable_value(graph_mode, GraphMode::Pitch, "Tono");
            });

            let sel_id = project.selected_channel_id.clone();
            if let Some(pat_ch) = project.patterns[pat_idx].channels.get_mut(&sel_id) {
                let bars = pat_len.min(pat_ch.steps.len());
                let (g_rect, g_resp) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width().max(300.0), 68.0),
                    Sense::click_and_drag(),
                );
                if ui.is_rect_visible(g_rect) {
                    let p = ui.painter();
                    p.rect_filled(g_rect, CornerRadius::same(2), BG_WELL);
                    p.rect_stroke(
                        g_rect,
                        CornerRadius::same(2),
                        Stroke::new(1.0_f32, BORDER_DARK),
                        egui::StrokeKind::Inside,
                    );

                    let bar_w = g_rect.width() / bars.max(1) as f32;
                    if (g_resp.dragged() || g_resp.clicked())
                        && g_resp.interact_pointer_pos().is_some()
                    {
                        let pos = g_resp.interact_pointer_pos().unwrap();
                        let idx = (((pos.x - g_rect.left()) / bar_w) as usize)
                            .min(bars.saturating_sub(1));
                        let norm = (1.0 - (pos.y - g_rect.top()) / g_rect.height()).clamp(0.0, 1.0);
                        match *graph_mode {
                            GraphMode::Velocity => pat_ch.steps[idx].velocity = norm.max(0.05),
                            GraphMode::Pan => pat_ch.steps[idx].pan = norm * 2.0 - 1.0,
                            GraphMode::Pitch => {
                                pat_ch.steps[idx].pitch_offset =
                                    ((norm * 24.0) - 12.0).round() as i8
                            }
                            GraphMode::Off => {}
                        }
                        *sync_needed = true;
                    }

                    for i in 0..bars {
                        let st = &pat_ch.steps[i];
                        let x0 = g_rect.left() + i as f32 * bar_w + 1.5;
                        let x1 = g_rect.left() + (i + 1) as f32 * bar_w - 1.5;
                        let col = if st.active {
                            FL_ORANGE
                        } else {
                            Color32::from_rgb(72, 82, 95)
                        };
                        match *graph_mode {
                            GraphMode::Velocity => {
                                let y0 = g_rect.bottom() - st.velocity * g_rect.height();
                                p.rect_filled(
                                    Rect::from_min_max(
                                        Pos2::new(x0, y0),
                                        Pos2::new(x1, g_rect.bottom()),
                                    ),
                                    CornerRadius::ZERO,
                                    col,
                                );
                            }
                            GraphMode::Pan => {
                                let mid = g_rect.center().y;
                                let y = mid - st.pan * (g_rect.height() * 0.48);
                                p.rect_filled(
                                    Rect::from_min_max(
                                        Pos2::new(x0, y.min(mid)),
                                        Pos2::new(x1, y.max(mid)),
                                    ),
                                    CornerRadius::ZERO,
                                    col,
                                );
                            }
                            GraphMode::Pitch => {
                                let mid = g_rect.center().y;
                                let y = mid
                                    - (st.pitch_offset as f32 / 12.0) * (g_rect.height() * 0.48);
                                p.rect_filled(
                                    Rect::from_min_max(
                                        Pos2::new(x0, y.min(mid)),
                                        Pos2::new(x1, y.max(mid)),
                                    ),
                                    CornerRadius::ZERO,
                                    col,
                                );
                            }
                            GraphMode::Off => {}
                        }
                    }
                }
            }
        }
    });
    if close {
        windows.channel_rack = false;
    }
}

/// Pulsar un paso lo invierte una sola vez; arrastrar pinta los demás con ese mismo valor.
pub fn step_gesture(
    pressed: bool,
    down: bool,
    over: bool,
    active: bool,
    paint: &mut Option<bool>,
) -> Option<bool> {
    if pressed && over {
        *paint = Some(!active);
        return Some(!active);
    }
    if !down {
        *paint = None;
        return None;
    }
    paint.filter(|value| over && *value != active)
}

/// Icono vectorial del tipo de instrumento: tambor, sintetizador (sierra), sampler (onda), FM (seno) o plugin
fn instrument_icon(p: &egui::Painter, c: Pos2, inst: &ChannelInstrument, ink: Color32) {
    let s = Stroke::new(1.4_f32, ink);
    let pt = |x: f32, y: f32| Pos2::new(c.x + x, c.y + y);
    match inst {
        ChannelInstrument::Drum(_) => {
            p.circle_stroke(c, 5.0, s);
            p.circle_filled(c, 1.8, ink);
        }
        ChannelInstrument::Synth(_) => {
            p.add(egui::Shape::line(vec![pt(-6.0, 4.0), pt(-2.0, -4.0), pt(-2.0, 4.0), pt(2.0, -4.0), pt(2.0, 4.0), pt(6.0, -4.0)], s));
        }
        ChannelInstrument::Sampler(_) => {
            for (i, h) in [2.0, 4.5, 3.0, 5.0, 2.5].into_iter().enumerate() {
                let x = -5.0 + i as f32 * 2.5;
                p.line_segment([pt(x, -h), pt(x, h)], s);
            }
        }
        ChannelInstrument::Fm(_) => {
            let pts: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let t = i as f32 / 12.0;
                    pt(-6.0 + t * 12.0, -4.0 * (t * std::f32::consts::TAU).sin())
                })
                .collect();
            p.add(egui::Shape::line(pts, s));
        }
        ChannelInstrument::Clap(_) => {
            p.rect_stroke(Rect::from_center_size(c, Vec2::new(10.0, 8.0)), 1, s, egui::StrokeKind::Inside);
            p.line_segment([pt(-2.0, -6.0), pt(-2.0, -4.0)], s);
            p.line_segment([pt(2.0, -6.0), pt(2.0, -4.0)], s);
        }
    }
}

/// Menú de destino de un canal: Maestro, una inserción de la consola o una nueva
fn route_menu(ui: &mut egui::Ui, project: &mut ProjectState, ch_idx: usize, sync_needed: &mut bool) {
    let current = project.channels[ch_idx].mixer_track;
    let mut pick = None;
    if ui.selectable_label(current == 0, "Maestro (sin inserción)").clicked() {
        pick = Some(0);
    }
    egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
        for i in 1..project.mixer_shown() {
            let name = project.mixer_tracks.get(i).map(|m| m.name.clone()).unwrap_or_default();
            if ui.selectable_label(current == i, format!("{i}  {name}")).clicked() {
                pick = Some(i);
            }
        }
    });
    ui.separator();
    if project.mixer_shown() < project.mixer_tracks.len() && ui.button("+ Nueva inserción").clicked() {
        let new = project.mixer_shown();
        project.mixer_visible = new;
        pick = Some(new);
    }
    if let Some(insert) = pick {
        project.route_channel(ch_idx, insert);
        project.selected_mixer_track = insert;
        *sync_needed = true;
        ui.close();
    }
}

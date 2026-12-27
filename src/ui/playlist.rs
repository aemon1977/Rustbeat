use crate::audio::{AudioCommand, AudioEngineHandle};
use crate::model::{AutoTarget, ClipKind, LoopMode, PlaylistClip, ProjectState};
use crate::ui::theme::{
    BG_HEADER, BG_PANEL, BG_PANEL_DARK, BORDER_DARK, BORDER_LIGHT, FL_GREEN, FL_ORANGE, FL_RED,
    TEXT_DIM, TEXT_MAIN, fl_led_button, rgb,
};
use crate::ui::toolbar::WindowVisibility;
use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use std::collections::HashSet;

#[derive(Clone, Copy)]
pub enum ClipDrag {
    Move { clip_id: u64, offset_steps: f32 },
    Resize { clip_id: u64, orig_start: f32 },
    /// Recorta el principio de un clip de audio (el final se queda donde está)
    TrimStart { clip_id: u64, orig_end: f32 },
    Point { clip_id: u64, index: usize },
    MoveSelection { anchor_step: f32, anchor_track: i32 },
    Box { from: Pos2 },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PlaylistTool {
    Draw,
    Select,
    Cut,
    Mute,
    Erase,
}

pub struct PlaylistUiState {
    pub step_px: f32,
    pub track_h: f32,
    pub snap_steps: f32,
    pub drag: Option<ClipDrag>,
    pub loop_drag_start: Option<f32>,
    pub tool: PlaylistTool,
    /// Clip de audio abierto en el editor
    pub clip_editor: Option<u64>,
    pub selected: HashSet<u64>,
    pub clipboard: Vec<PlaylistClip>,
    drag_origin: Vec<(u64, f32, usize)>,
    pub focused: bool,
    pub claimed_focus: bool,
    /// Desplazamiento horizontal actual, ancho visible y salto pedido por la vista general (px)
    scroll_x: f32,
    view_w: f32,
    scroll_to: Option<f32>,
    /// Pistas visibles en orden (se recalcula en cada fotograma)
    rows: Vec<usize>,
}

impl PlaylistUiState {
    fn row_of(&self, track: usize) -> Option<usize> {
        self.rows.binary_search(&track).ok()
    }

    fn track_at_row(&self, row: i32) -> usize {
        let last = self.rows.len().saturating_sub(1) as i32;
        self.rows
            .get(row.clamp(0, last) as usize)
            .copied()
            .unwrap_or(0)
    }
}

impl Default for PlaylistUiState {
    fn default() -> Self {
        Self {
            step_px: 10.0,
            track_h: 30.0,
            snap_steps: 4.0,
            drag: None,
            scroll_x: 0.0,
            view_w: 800.0,
            scroll_to: None,
            loop_drag_start: None,
            tool: PlaylistTool::Draw,
            clip_editor: None,
            selected: HashSet::new(),
            clipboard: Vec::new(),
            drag_origin: Vec::new(),
            focused: false,
            claimed_focus: false,
            rows: Vec::new(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_playlist(
    ctx: &egui::Context,
    project: &mut ProjectState,
    audio: &AudioEngineHandle,
    windows: &mut WindowVisibility,
    state: &mut PlaylistUiState,
    hint: &mut String,
    sync_needed: &mut bool,
    reset_pos: bool,
    avail_rect: Rect,
) {
    let layout_rect = crate::ui::layout::zones(avail_rect).playlist;
    let mut win = egui::Window::new(RichText::new("Playlist — Arreglo").strong().size(12.0))
        .id(egui::Id::new("fl_win_playlist"))
        .open(&mut windows.playlist)
        .resizable(true)
        .movable(true)
        .collapsible(true)
        .default_rect(layout_rect)
        .min_width(420.0)
        .min_height(240.0)
        .constrain_to(avail_rect);

    if reset_pos {
        win = win.current_pos(layout_rect.min);
    }

    let mut close = false;
    let win = crate::ui::winbar::dock(ctx, "fl_win_playlist", avail_rect, layout_rect, win);
    win.show(ctx, |ui| {
        let bar = crate::ui::winbar::bar(ui, "fl_win_playlist", "Playlist — Arreglo");
        close = bar.close;
        if bar.minimized {
            return;
        }
        // la ventana llena siempre su zona, aunque el contenido sea más pequeño
        ui.set_min_size(ui.available_size());
        let bar_steps = project.steps_per_bar();
        // "Compás" como imán sigue al compás elegido
        if state.snap_steps > 4.0 {
            state.snap_steps = bar_steps;
        }
        // Barra superior
        egui::Frame::new()
            .fill(BG_HEADER)
            .corner_radius(3)
            .inner_margin(egui::Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (tool, label, tip) in [
                        (PlaylistTool::Draw, "✏", "Dibujar y mover clips"),
                        (PlaylistTool::Select, "⬚", "Seleccionar (Ctrl+C, Ctrl+V, Ctrl+B duplica, Supr borra)"),
                        (PlaylistTool::Cut, "✂", "Cortar un clip"),
                        (PlaylistTool::Mute, "🔇", "Silenciar o activar un clip (T)"),
                        (PlaylistTool::Erase, "×", "Borrar clips (D)"),
                    ] {
                        let active = state.tool == tool;
                        let button = egui::Button::new(
                            RichText::new(label).size(12.0).color(if active { Color32::BLACK } else { TEXT_MAIN }),
                        )
                        .min_size(Vec2::new(24.0, 22.0))
                        .fill(if active { FL_ORANGE } else { BG_PANEL_DARK });
                        if ui.add(button).on_hover_text(tip).clicked() {
                            state.tool = tool;
                        }
                    }
                    ui.separator();
                    ui.label(RichText::new("Imán:").size(10.5).color(TEXT_DIM));
                    egui::ComboBox::from_id_salt("pl_snap")
                        .selected_text(match state.snap_steps {
                            x if x > 4.0 => "Compás",
                            x if (x - 4.0).abs() < 0.1 => "Tiempo",
                            _ => "Paso",
                        })
                        .width(70.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut state.snap_steps, bar_steps, "Compás");
                            ui.selectable_value(&mut state.snap_steps, 4.0, "Tiempo");
                            ui.selectable_value(&mut state.snap_steps, 1.0, "Paso");
                        });

                    ui.separator();
                    ui.label(RichText::new("Zoom:").size(10.5).color(TEXT_DIM));
                    ui.add(egui::Slider::new(&mut state.step_px, 5.0..=20.0).show_value(false));

                    if project.song_loop_start.is_some() {
                        if ui
                            .small_button("Quitar bucle")
                            .on_hover_text("Eliminar selección de bucle en la regla")
                            .clicked()
                        {
                            project.song_loop_start = None;
                            project.song_loop_end = None;
                            *sync_needed = true;
                        }
                    }

                    ui.menu_button(RichText::new("Marcadores").size(10.5), |ui| {
                        if ui.button("+ Marcador en el cabezal").clicked() {
                            let at = (audio.telemetry.playhead_step() / 4.0).floor() * 4.0;
                            project.markers.push((at, format!("Parte {}", project.markers.len() + 1)));
                            project.markers.sort_by(|a, b| a.0.total_cmp(&b.0));
                        }
                        let mut remove = None;
                        for (i, (at, name)) in project.markers.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                if ui.button(format!("▶ {}", (*at / bar_steps).floor() as i32 + 1)).on_hover_text("Ir al marcador").clicked() {
                                    audio.send(AudioCommand::SeekStep(*at));
                                }
                                ui.add(egui::TextEdit::singleline(name).desired_width(100.0));
                                if ui.small_button("✕").clicked() {
                                    remove = Some(i);
                                }
                            });
                        }
                        if let Some(i) = remove {
                            project.markers.remove(i);
                        }
                    });

                    // Fundidos del clip de audio seleccionado
                    if state.selected.len() == 1 {
                        if let Some(c) = project.playlist_clips.iter_mut().find(|c| state.selected.contains(&c.id)) {
                            if matches!(c.kind, ClipKind::Audio { .. }) {
                                let length = c.length_steps;
                                for (label, value) in [("Entrada:", &mut c.fade_in), ("Salida:", &mut c.fade_out)] {
                                    ui.label(RichText::new(label).size(10.0).color(TEXT_DIM));
                                    if ui
                                        .add(egui::DragValue::new(value).range(0.0..=length).speed(0.25).max_decimals(1))
                                        .on_hover_text("Duración del fundido en pasos (arrastra)")
                                        .changed()
                                    {
                                        *sync_needed = true;
                                    }
                                }
                            }
                        }
                    }

                    // Tomas: comping entre grabaciones de la misma zona
                    {
                        let audio_sel: Vec<u64> = project
                            .playlist_clips
                            .iter()
                            .filter(|c| state.selected.contains(&c.id) && matches!(c.kind, ClipKind::Audio { .. }))
                            .map(|c| c.id)
                            .collect();
                        let group = audio_sel
                            .first()
                            .and_then(|id| project.playlist_clips.iter().find(|c| c.id == *id))
                            .map_or(0, |c| c.take_group);
                        if audio_sel.len() == 1 && group != 0 {
                            if ui
                                .button(RichText::new("Usar esta toma").size(10.5))
                                .on_hover_text("Esta toma suena en su zona y se silencian las demás. Corta con ✂ para elegir trozos de distintas tomas")
                                .clicked()
                            {
                                crate::edit::comp_select(project, audio_sel[0]);
                                *sync_needed = true;
                            }
                            if ui.button(RichText::new("Desagrupar").size(10.5)).on_hover_text("Deja de tratar estos clips como tomas").clicked() {
                                crate::edit::ungroup_takes(project, audio_sel[0]);
                                *sync_needed = true;
                            }
                        } else if audio_sel.len() >= 2
                            && ui.button(RichText::new("Agrupar como tomas").size(10.5)).on_hover_text("Trata los clips de audio seleccionados como tomas de lo mismo").clicked()
                        {
                            crate::edit::group_takes(project, &audio_sel);
                            *sync_needed = true;
                        }
                    }

                    ui.menu_button(RichText::new("Curva ▾").size(10.5), |ui| {
                        for (curve,label) in crate::model::AutomationCurve::ALL {
                            if ui.button(label).clicked() {
                                for clip in &mut project.playlist_clips {
                                    if state.selected.contains(&clip.id) && matches!(clip.kind, ClipKind::Automation { .. }) {
                                        clip.automation_curve = curve;
                                        *sync_needed = true;
                                    }
                                }
                                ui.close();
                            }
                        }
                        ui.label("Selecciona un clip de automatización para cambiar su curva.");
                    });
                    ui.menu_button(RichText::new("+ Auto").size(10.5).color(FL_ORANGE), |ui| {
                        let start = project.bar_start(audio.telemetry.playhead_step());
                        for target in automation_targets(project) {
                            if ui.button(project.automation_label(&target)).clicked() {
                                project.add_automation_clip(target, start);
                                project.loop_mode = LoopMode::Song;
                                *sync_needed = true;
                                *hint = "Clip de automatización: clic añade punto, arrastra para moverlo, clic derecho lo borra".into();
                                ui.close();
                            }
                        }
                    });

                    ui.scope(|ui| {
                        let song_on = project.loop_mode == LoopMode::Song;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(if song_on {
                                        "CANCIÓN"
                                    } else {
                                        "→ CANCIÓN"
                                    })
                                    .size(10.0)
                                    .color(if song_on {
                                        Color32::BLACK
                                    } else {
                                        TEXT_MAIN
                                    }),
                                )
                                .fill(if song_on { FL_GREEN } else { BG_PANEL }),
                            )
                            .clicked()
                        {
                            project.loop_mode = LoopMode::Song;
                            *sync_needed = true;
                        }
                    });
                });
            });

        ui.add_space(4.0);

        let total_bars = ((project.song_length_steps() / bar_steps) as usize + 4).max(16);
        let total_steps = total_bars as f32 * bar_steps;
        let grid_w = total_steps * state.step_px;

        ui.horizontal_top(|ui| {
            // Selector izquierdo de Patrones
            egui::Frame::new()
                .fill(BG_PANEL_DARK)
                .stroke(Stroke::new(1.0_f32, BORDER_DARK))
                .corner_radius(3)
                .inner_margin(egui::Margin::same(4))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                    ui.set_width(120.0);
                    ui.set_min_height(ui.available_height());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("PATRONES")
                                .size(10.0)
                                .strong()
                                .color(TEXT_DIM),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("+")
                                .on_hover_text("Nuevo patrón")
                                .clicked()
                            {
                                project.add_pattern();
                                *sync_needed = true;
                            }
                            if ui
                                .small_button("⧉")
                                .on_hover_text("Clonar patrón activo")
                                .clicked()
                            {
                                project.clone_active_pattern();
                                *sync_needed = true;
                            }
                        });
                    });
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt("pl_pat_picker")
                        .show(ui, |ui| {
                            let pats: Vec<(String, String, [u8; 3])> = project
                                .patterns
                                .iter()
                                .map(|p| (p.id.clone(), p.name.clone(), p.color))
                                .collect();
                            for (pid, pname, pcol) in pats {
                                let active = project.active_pattern_id == pid;
                                let fill = rgb(pcol);
                                let dark = 0.299 * fill.r() as f32 + 0.587 * fill.g() as f32 + 0.114 * fill.b() as f32 > 150.0;
                                let label = RichText::new(pname)
                                    .size(11.0)
                                    .color(if dark { Color32::from_rgb(20, 24, 30) } else { Color32::WHITE });
                                let button = egui::Button::new(label)
                                    .fill(if active { fill } else { fill.gamma_multiply(0.6) })
                                    .stroke(if active { Stroke::new(1.5_f32, Color32::WHITE) } else { Stroke::NONE })
                                    .min_size(Vec2::new(ui.available_width(), 22.0));
                                let response = ui.add(button);
                                if response.clicked() {
                                    project.active_pattern_id = pid.clone();
                                    *sync_needed = true;
                                }
                                response.context_menu(|ui| {
                                    crate::ui::toolbar::pattern_menu(ui, project, &pid, sync_needed)
                                });
                            }
                        });
                    });
                });

            // Línea de tiempo + Cabeceras de Pista
            let ruler_h = 22.0;
            let track_hdr_w = 146.0;
            let num_tracks = project.playlist_tracks.len();
            state.rows = project.visible_tracks();
            let num_rows = state.rows.len();
            let grid_h = num_rows as f32 * state.track_h;

            // Vista general: todo el arreglo en miniatura; clic o arrastre para moverse
            ui.vertical(|ui| {
            {
                let (strip, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::click_and_drag());
                let painter = ui.painter_at(strip);
                painter.rect_filled(strip, CornerRadius::same(2), crate::ui::theme::BG_WELL);
                let total_px = (total_steps * state.step_px).max(1.0);
                let sx = |step: f32| strip.left() + (step * state.step_px / total_px) * strip.width();
                let rows = project.playlist_tracks.len().max(1) as f32;
                for c in &project.playlist_clips {
                    let color = match &c.kind {
                        ClipKind::Audio { .. } => Color32::from_rgb(110, 210, 140),
                        ClipKind::Automation { .. } => Color32::from_rgb(225, 95, 145),
                        ClipKind::Pattern => project
                            .patterns
                            .iter()
                            .find(|pt| pt.id == c.pattern_id)
                            .map_or(FL_ORANGE, |pt| rgb(pt.color)),
                    };
                    let y = strip.top() + 2.0 + (c.track_index as f32 / rows).min(1.0) * (strip.height() - 4.0);
                    let r = Rect::from_min_max(
                        Pos2::new(sx(c.start_step), y),
                        Pos2::new(sx(c.start_step + c.length_steps).max(sx(c.start_step) + 1.0), y + 2.0),
                    );
                    painter.rect_filled(r, CornerRadius::ZERO, color);
                }
                let view = Rect::from_min_max(
                    Pos2::new(strip.left() + state.scroll_x / total_px * strip.width(), strip.top()),
                    Pos2::new(
                        (strip.left() + (state.scroll_x + state.view_w) / total_px * strip.width()).min(strip.right()),
                        strip.bottom(),
                    ),
                );
                painter.rect_stroke(view, CornerRadius::same(2), Stroke::new(1.0_f32, Color32::WHITE), egui::StrokeKind::Inside);
                if (resp.clicked() || resp.dragged()) && resp.interact_pointer_pos().is_some() {
                    let x = resp.interact_pointer_pos().map_or(0.0, |p| p.x);
                    let centre = (x - strip.left()) / strip.width() * total_px;
                    state.scroll_to = Some((centre - state.view_w / 2.0).max(0.0));
                }
                if resp.hovered() {
                    *hint = "Vista general: clic o arrastra para moverte por el arreglo".into();
                }
            }

            let mut area = egui::ScrollArea::both().id_salt("pl_timeline_scroll");
            if let Some(x) = state.scroll_to.take() {
                area = area.horizontal_scroll_offset(x);
            }
            let area_out = area
                .show(ui, |ui| {
                    let (canvas_r, _) = ui.allocate_exact_size(
                        Vec2::new(track_hdr_w + grid_w, ruler_h + grid_h),
                        Sense::hover(),
                    );

                    let ruler_r = Rect::from_min_max(
                        Pos2::new(canvas_r.left() + track_hdr_w, canvas_r.top()),
                        Pos2::new(canvas_r.right(), canvas_r.top() + ruler_h),
                    );
                    let grid_r = Rect::from_min_max(
                        Pos2::new(canvas_r.left() + track_hdr_w, canvas_r.top() + ruler_h),
                        canvas_r.max,
                    );

                    // Regla: Clic izquierdo sitúa cabezal; Clic derecho arrastra región de bucle
                    let ruler_resp =
                        ui.interact(ruler_r, ui.id().with("pl_ruler"), Sense::click_and_drag());
                    if ruler_resp.hovered() {
                        *hint = "Regla: Clic izq. para saltar | Clic der. + arrastrar para bucle".into();
                    }
                    if let Some(pos) = ruler_resp.interact_pointer_pos() {
                        let s = ((pos.x - ruler_r.left()) / state.step_px).clamp(0.0, total_steps);
                        if ruler_resp.drag_started_by(egui::PointerButton::Secondary) {
                            let snapped = (s / bar_steps).floor() * bar_steps;
                            state.loop_drag_start = Some(snapped);
                        } else if ruler_resp.dragged_by(egui::PointerButton::Secondary) {
                            if let Some(ls) = state.loop_drag_start {
                                let le = ((s / bar_steps).ceil() * bar_steps).max(ls + bar_steps);
                                project.song_loop_start = Some(ls);
                                project.song_loop_end = Some(le);
                                *sync_needed = true;
                            }
                        } else if ruler_resp.secondary_clicked() {
                            project.song_loop_start = None;
                            project.song_loop_end = None;
                            *sync_needed = true;
                        } else if ruler_resp.clicked_by(egui::PointerButton::Primary)
                            || ruler_resp.dragged_by(egui::PointerButton::Primary)
                        {
                            project.loop_mode = LoopMode::Song;
                            audio.send(AudioCommand::SeekStep(s));
                            *sync_needed = true;
                        }
                    }

                    if ui.is_rect_visible(canvas_r) {
                        let p = ui.painter();
                        p.rect_filled(ruler_r, CornerRadius::ZERO, BG_HEADER);

                        // Rango de bucle en la regla
                        if let (Some(ls), Some(le)) =
                            (project.song_loop_start, project.song_loop_end)
                        {
                            let lx0 = ruler_r.left() + ls * state.step_px;
                            let lx1 = ruler_r.left() + le * state.step_px;
                            p.rect_filled(
                                Rect::from_min_max(
                                    Pos2::new(lx0, ruler_r.top()),
                                    Pos2::new(lx1, ruler_r.bottom()),
                                ),
                                CornerRadius::ZERO,
                                Color32::from_rgba_unmultiplied(235, 82, 82, 110),
                            );
                        }

                        for bar in 0..total_bars {
                            let bx = ruler_r.left() + bar as f32 * bar_steps * state.step_px;
                            p.line_segment(
                                [Pos2::new(bx, ruler_r.top()), Pos2::new(bx, grid_r.bottom())],
                                Stroke::new(1.2_f32, Color32::from_rgb(24, 34, 44)),
                            );
                            p.text(
                                Pos2::new(bx + 4.0, ruler_r.center().y),
                                egui::Align2::LEFT_CENTER,
                                format!("{}", bar + 1),
                                egui::FontId::proportional(10.5),
                                TEXT_MAIN,
                            );
                            for beat in 1..project.beats_per_bar {
                                let x = bx + (beat * 4) as f32 * state.step_px;
                                p.line_segment(
                                    [Pos2::new(x, grid_r.top()), Pos2::new(x, grid_r.bottom())],
                                    Stroke::new(0.6_f32, Color32::from_rgb(36, 49, 58)),
                                );
                            }
                        }

                        for t in 0..num_rows {
                            let y0 = grid_r.top() + t as f32 * state.track_h;
                            let y1 = y0 + state.track_h;
                            let row_col = if t % 2 == 0 {
                                Color32::from_rgb(52, 68, 78)
                            } else {
                                Color32::from_rgb(47, 62, 72)
                            };
                            p.rect_filled(
                                Rect::from_min_max(
                                    Pos2::new(grid_r.left(), y0),
                                    Pos2::new(grid_r.right(), y1),
                                ),
                                CornerRadius::ZERO,
                                row_col,
                            );
                            p.line_segment(
                                [Pos2::new(canvas_r.left(), y1), Pos2::new(grid_r.right(), y1)],
                                Stroke::new(1.0_f32, BORDER_DARK),
                            );
                        }
                    }

                    for (at, name) in &project.markers {
                        let x = ruler_r.left() + at * state.step_px;
                        let painter = ui.painter();
                        painter.line_segment([Pos2::new(x, ruler_r.top()), Pos2::new(x, grid_r.bottom())], Stroke::new(1.0_f32, FL_ORANGE));
                        painter.text(Pos2::new(x + 3.0, ruler_r.bottom() - 2.0), egui::Align2::LEFT_BOTTOM, format!("⚑ {name}"), egui::FontId::proportional(9.5), FL_ORANGE);
                    }

                    // Cabeceras de pistas editables
                    for (row, t) in state.rows.clone().into_iter().enumerate() {
                        let y0 = grid_r.top() + row as f32 * state.track_h;
                        let hdr_r = Rect::from_min_max(
                            Pos2::new(canvas_r.left(), y0),
                            Pos2::new(canvas_r.left() + track_hdr_w, y0 + state.track_h),
                        );
                        // Como en FL: las pistas con clips se tiñen de su color; las vacías quedan apagadas
                        let used = project.playlist_clips.iter().any(|c| c.track_index == t);
                        let tcol = rgb(project.playlist_tracks[t].color);
                        let luma = 0.299 * tcol.r() as f32 + 0.587 * tcol.g() as f32 + 0.114 * tcol.b() as f32;
                        let head_fill = if used { tcol.gamma_multiply(0.9) } else { BG_PANEL_DARK };
                        let head_text = if !used { TEXT_DIM } else if luma > 150.0 { Color32::from_rgb(20, 24, 30) } else { Color32::WHITE };
                        ui.scope_builder(egui::UiBuilder::new().max_rect(hdr_r), |ui| {
                            egui::Frame::new()
                                .fill(head_fill)
                                .stroke(Stroke::new(1.0_f32, BORDER_DARK))
                                .inner_margin(egui::Margin::symmetric(4, 4))
                                .show(ui, |ui| {
                                    ui.set_min_size(Vec2::new(
                                        track_hdr_w - 8.0,
                                        state.track_h - 8.0,
                                    ));
                                    ui.horizontal(|ui| {
                                        let col = rgb(project.playlist_tracks[t].color);
                                        let has_children = !project.playlist_tracks[t].grouped
                                            && project.playlist_tracks.get(t + 1).is_some_and(|n| n.grouped);
                                        if has_children {
                                            let collapsed = project.playlist_tracks[t].collapsed;
                                            if ui.small_button(if collapsed { "▶" } else { "▼" }).on_hover_text("Plegar o desplegar el grupo").clicked() {
                                                project.playlist_tracks[t].collapsed = !collapsed;
                                            }
                                        } else if project.playlist_tracks[t].grouped {
                                            ui.add_space(8.0);
                                        }
                                        let armed = project.playlist_tracks[t].record_armed;
                                        let swatch = ui
                                            .add(
                                                egui::Label::new(
                                                    RichText::new(if armed { "●" } else { "▮" }).color(if armed { FL_RED } else { col }),
                                                )
                                                .sense(Sense::click()),
                                            )
                                            .on_hover_text(if armed {
                                                "Las grabaciones caen en esta pista. Clic derecho: más opciones"
                                            } else {
                                                "Clic derecho: grabar en esta pista, enviarla a la consola o agrupar"
                                            });
                                        swatch.context_menu(|ui| {
                                            if ui.selectable_label(armed, "Grabar en esta pista").clicked() {
                                                for tr in &mut project.playlist_tracks {
                                                    tr.record_armed = false;
                                                }
                                                project.playlist_tracks[t].record_armed = !armed;
                                                ui.close();
                                            }
                                            send_menu(ui, project, t, sync_needed);
                                            let grouped = project.playlist_tracks[t].grouped;
                                            let text = if grouped { "Sacar del grupo" } else { "Agrupar con la pista de arriba" };
                                            if ui.add_enabled(t > 0, egui::Button::new(text)).clicked() {
                                                project.playlist_tracks[t].grouped = !grouped;
                                                project.playlist_tracks[t].collapsed = false;
                                                ui.close();
                                            }
                                        });
                                        let mut unmuted = !project.playlist_tracks[t].muted;
                                        let led = fl_led_button(
                                            ui,
                                            &mut unmuted,
                                            FL_GREEN,
                                            "Silenciar pista (Clic derecho: Solo)",
                                        );
                                        if led.clicked() {
                                            project.playlist_tracks[t].muted = !unmuted;
                                            *sync_needed = true;
                                            switch_to_song_for_mute(project, hint);
                                        }
                                        if led.secondary_clicked() {
                                            let s = project.playlist_tracks[t].solo;
                                            for tr in &mut project.playlist_tracks {
                                                tr.solo = false;
                                            }
                                            project.playlist_tracks[t].solo = !s;
                                            *sync_needed = true;
                                            switch_to_song_for_mute(project, hint);
                                        }
                                        let old_name = project.playlist_tracks[t].name.clone();
                                        let renamed = ui
                                            .add(
                                                egui::TextEdit::singleline(&mut project.playlist_tracks[t].name)
                                                    .frame(false)
                                                    .text_color(head_text)
                                                    .desired_width(54.0),
                                            )
                                            .changed();
                                        if renamed {
                                            // la inserción a la que va esta pista cambia de nombre con ella
                                            let (dest, new_name) = (project.playlist_tracks[t].mixer_track, project.playlist_tracks[t].name.clone());
                                            project.follow_rename(dest, &old_name, &new_name);
                                        }
                                        // destino en la consola, siempre a la vista: «→ 3», «→ M» o «→ ·» (el de cada clip)
                                        let dest = match project.playlist_tracks[t].mixer_track {
                                            None => "→ ·".to_string(),
                                            Some(0) => "→ M".to_string(),
                                            Some(n) => format!("→ {n}"),
                                        };
                                        ui.menu_button(RichText::new(dest).size(10.0).color(head_text), |ui| {
                                            send_menu_items(ui, project, t, sync_needed);
                                        })
                                        .response
                                        .on_hover_text("Enviar esta pista a la consola (inserción del mezclador)");
                                    });
                                });
                        });
                    }

                    // Interacción con clips de patrones
                    let grid_resp =
                        ui.interact(grid_r, ui.id().with("pl_grid"), Sense::click_and_drag());
                    let grid_snap = state.snap_steps;
                    let snap = move |v: f32| -> f32 { (v / grid_snap).floor() * grid_snap };
                    let snap_round = move |v: f32| -> f32 { (v / grid_snap).round() * grid_snap };

                    if ui.input(|i| i.pointer.primary_pressed())
                        && ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| ui.clip_rect().contains(p) && grid_r.contains(p))
                    {
                        state.focused = true;
                        state.claimed_focus = true;
                    }
                    if state.focused && !ui.ctx().wants_keyboard_input() {
                        let at = grid_resp.hover_pos().map(|p| snap(((p.x - grid_r.left()) / state.step_px).max(0.0)));
                        if clip_keys(ui, state, project, at, audio.telemetry.playhead_step(), hint) {
                            *sync_needed = true;
                        }
                    }

                    if let Some(pos) = grid_resp.interact_pointer_pos() {
                        let step_f =
                            ((pos.x - grid_r.left()) / state.step_px).clamp(0.0, total_steps - 1.0);
                        let row_at = |y: f32| ((y - grid_r.top()) / state.track_h).floor() as i32;
                        let tr_idx = state.track_at_row(row_at(pos.y));
                        if grid_resp.double_clicked() {
                            let at = ((pos.x - grid_r.left()) / state.step_px).max(0.0);
                            if let Some(c) = project.playlist_clips.iter().find(|c| {
                                c.track_index == tr_idx
                                    && at >= c.start_step
                                    && at <= c.start_step + c.length_steps
                                    && matches!(c.kind, ClipKind::Audio { .. })
                            }) {
                                state.clip_editor = Some(c.id);
                            }
                        }

                        // Clip de automatización bajo el ratón, solo en su zona de curva
                        let automation_hit = project
                            .playlist_clips
                            .iter()
                            .position(|c| {
                                matches!(c.kind, ClipKind::Automation { .. })
                                    && c.track_index == tr_idx
                                    && step_f >= c.start_step
                                    && step_f <= c.start_step + c.length_steps - 7.0 / state.step_px
                                    && pos.y > clip_rect(c, grid_r, state).top() + CLIP_HEADER
                            });

                        if state.tool != PlaylistTool::Draw && !ui.input(|i| i.pointer.secondary_released()) {
                            let clip_at = |project: &ProjectState, at: Pos2| {
                                let step = (at.x - grid_r.left()) / state.step_px;
                                let row = ((at.y - grid_r.top()) / state.track_h).floor() as i32;
                                let track = state.track_at_row(row);
                                project
                                    .playlist_clips
                                    .iter()
                                    .rev()
                                    .find(|c| c.track_index == track && step >= c.start_step && step <= c.start_step + c.length_steps)
                                    .map(|c| c.id)
                            };
                            let shift = ui.input(|i| i.modifiers.shift);
                            let clicked = grid_resp.clicked_by(egui::PointerButton::Primary);
                            match state.tool {
                                PlaylistTool::Erase if clicked || grid_resp.dragged_by(egui::PointerButton::Primary) => {
                                    if let Some(id)=clip_at(project,pos) {
                                        project.playlist_clips.retain(|c|c.id!=id); state.selected.remove(&id); *sync_needed=true;
                                    }
                                }
                                PlaylistTool::Cut if clicked => {
                                    if let Some(id) = clip_at(project, pos) {
                                        if crate::edit::split_clip(project, id, snap_round(step_f)) {
                                            *sync_needed = true;
                                        } else {
                                            *hint = "No se puede cortar tan cerca del borde (prueba con el imán en Paso)".into();
                                        }
                                    }
                                }
                                PlaylistTool::Mute if clicked => {
                                    if let Some(id) = clip_at(project, pos) {
                                        if let Some(c) = project.playlist_clips.iter_mut().find(|c| c.id == id) {
                                            c.muted = !c.muted;
                                            *sync_needed = true;
                                        }
                                    }
                                }
                                PlaylistTool::Select => {
                                    if grid_resp.drag_started_by(egui::PointerButton::Primary) {
                                        let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                                        if let Some(id) = clip_at(project, from) {
                                            let was_selected = state.selected.contains(&id);
                                            if !was_selected {
                                                if !shift {
                                                    state.selected.clear();
                                                }
                                                state.selected.insert(id);
                                            } else if shift {
                                                let copies = crate::edit::copy_clips(project, &state.selected);
                                                let first = copies.iter().map(|c| c.start_step).fold(f32::MAX, f32::min);
                                                state.selected = crate::edit::paste_clips(project, &copies, first);
                                            }
                                            state.drag_origin = project
                                                .playlist_clips
                                                .iter()
                                                .filter(|c| state.selected.contains(&c.id))
                                                .map(|c| (c.id, c.start_step, c.track_index))
                                                .collect();
                                            state.drag = Some(ClipDrag::MoveSelection {
                                                anchor_step: (from.x - grid_r.left()) / state.step_px,
                                                anchor_track: ((from.y - grid_r.top()) / state.track_h).floor() as i32,
                                            });
                                        } else {
                                            if !shift {
                                                state.selected.clear();
                                            }
                                            state.drag = Some(ClipDrag::Box { from });
                                        }
                                    } else if clicked {
                                        match clip_at(project, pos) {
                                            Some(id) if shift => {
                                                if !state.selected.remove(&id) {
                                                    state.selected.insert(id);
                                                }
                                            }
                                            Some(id) => state.selected = HashSet::from([id]),
                                            None => state.selected.clear(),
                                        }
                                    }
                                    match state.drag {
                                        Some(ClipDrag::MoveSelection { anchor_step, anchor_track }) => {
                                            let first = state.drag_origin.iter().map(|o| o.1).fold(f32::MAX, f32::min);
                                            let delta = snap_round(step_f - anchor_step).max(-first);
                                            let low = state.drag_origin.iter().map(|o| o.2 as i32).min().unwrap_or(0);
                                            let high = state.drag_origin.iter().map(|o| o.2 as i32).max().unwrap_or(0);
                                            let row = ((pos.y - grid_r.top()) / state.track_h).floor() as i32;
                                            let tracks = (row - anchor_track).max(-low).min(num_tracks as i32 - 1 - high);
                                            for c in &mut project.playlist_clips {
                                                if let Some(o) = state.drag_origin.iter().find(|o| o.0 == c.id) {
                                                    c.start_step = o.1 + delta;
                                                    c.track_index = (o.2 as i32 + tracks) as usize;
                                                    *sync_needed = true;
                                                }
                                            }
                                        }
                                        Some(ClipDrag::Box { from }) => {
                                            let area = Rect::from_two_pos(from, pos);
                                            for c in &project.playlist_clips {
                                                if clip_rect(c, grid_r, state).intersects(area) {
                                                    state.selected.insert(c.id);
                                                }
                                            }
                                            ui.painter().rect_stroke(area, CornerRadius::ZERO, Stroke::new(1.0_f32, FL_ORANGE), egui::StrokeKind::Inside);
                                        }
                                        _ => {}
                                    }
                                }
                                _ => {}
                            }
                        } else if grid_resp.secondary_clicked() && automation_hit.is_some() {
                            let ci = automation_hit.expect("comprobado");
                            let r = clip_rect(&project.playlist_clips[ci], grid_r, state);
                            let offset = project.playlist_clips[ci].offset_steps;
                            if let ClipKind::Automation { points, .. } = &mut project.playlist_clips[ci].kind {
                                let r = r.translate(Vec2::new(-offset * state.step_px, 0.0));
                                if let Some(i) = nearest_point(points, r, state.step_px, pos) {
                                    // el primero y el último se conservan
                                    if i > 0 && i + 1 < points.len() {
                                        points.remove(i);
                                        *sync_needed = true;
                                    }
                                }
                            }
                        } else if grid_resp.secondary_clicked() {
                            let before = project.playlist_clips.len();
                            project.playlist_clips.retain(|c| {
                                !(c.track_index == tr_idx
                                    && step_f >= c.start_step
                                    && step_f <= c.start_step + c.length_steps)
                            });
                            if project.playlist_clips.len() != before {
                                *sync_needed = true;
                            }
                        } else if (grid_resp.drag_started_by(egui::PointerButton::Primary)
                            || grid_resp.clicked_by(egui::PointerButton::Primary))
                            && automation_hit.is_some()
                        {
                            let ci = automation_hit.expect("comprobado");
                            let r = clip_rect(&project.playlist_clips[ci], grid_r, state);
                            let clip = &mut project.playlist_clips[ci];
                            let local = step_f - clip.start_step + clip.offset_steps;
                            let r = r.translate(Vec2::new(-clip.offset_steps * state.step_px, 0.0));
                            if let ClipKind::Automation { points, .. } = &mut clip.kind {
                                let index = nearest_point(points, r, state.step_px, pos).unwrap_or_else(|| {
                                    let i = points.iter().position(|pt| pt.0 > local).unwrap_or(points.len());
                                    points.insert(i, (local, point_value(r, pos.y)));
                                    *sync_needed = true;
                                    i
                                });
                                if grid_resp.drag_started() {
                                    state.drag = Some(ClipDrag::Point { clip_id: clip.id, index });
                                }
                            }
                        } else if grid_resp.drag_started_by(egui::PointerButton::Primary)
                            || grid_resp.clicked_by(egui::PointerButton::Primary)
                        {
                            // El puntero ya se ha movido cuando egui detecta el arrastre: los bordes
                            // se miden desde donde se pulsó.
                            let press = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                            let press_step = ((press.x - grid_r.left()) / state.step_px).max(0.0);
                            if let Some(hit) = project
                                .playlist_clips
                                .iter()
                                .find(|c| {
                                    c.track_index == tr_idx
                                        && press_step >= c.start_step
                                        && press_step <= c.start_step + c.length_steps
                                })
                                .cloned()
                            {
                                let right_x = grid_r.left()
                                    + (hit.start_step + hit.length_steps) * state.step_px;
                                let left_x = grid_r.left() + hit.start_step * state.step_px;
                                let is_audio = matches!(hit.kind, ClipKind::Audio { .. });
                                if is_audio && (press.x - left_x).abs() <= 7.0 {
                                    state.drag = Some(ClipDrag::TrimStart {
                                        clip_id: hit.id,
                                        orig_end: hit.start_step + hit.length_steps,
                                    });
                                } else if (press.x - right_x).abs() <= 7.0 {
                                    state.drag = Some(ClipDrag::Resize {
                                        clip_id: hit.id,
                                        orig_start: hit.start_step,
                                    });
                                } else {
                                    state.drag = Some(ClipDrag::Move {
                                        clip_id: hit.id,
                                        offset_steps: step_f - hit.start_step,
                                    });
                                }
                            } else {
                                let pat_len = project
                                    .active_pattern()
                                    .map(|p| p.length_steps as f32)
                                    .unwrap_or(16.0);
                                let new_id = project.alloc_id();
                                let pat_id = project.active_pattern_id.clone();
                                project.playlist_clips.push(PlaylistClip {
                                    id: new_id,
                                    pattern_id: pat_id,
                                    track_index: tr_idx,
                                    start_step: snap(step_f),
                                    length_steps: pat_len,
                                    kind: ClipKind::Pattern,
                                    offset_steps: 0.0,
                                    muted: false,
                                    fade_in: 0.0,
                                    fade_out: 0.0,
                                    gain_db: 0.0,
                                    take_group: 0,
                                    automation_curve: crate::model::AutomationCurve::Linear,
                                });
                                *sync_needed = true;
                                *hint = "Clip de patrón colocado (Clic derecho: borrar | Borde derecho: redimensionar)".into();
                            }
                        } else if grid_resp.dragged_by(egui::PointerButton::Primary) {
                            if let Some(d) = state.drag {
                                match d {
                                    ClipDrag::MoveSelection { .. } | ClipDrag::Box { .. } => {}
                                    ClipDrag::Point { clip_id, index } => {
                                        if let Some(c) = project.playlist_clips.iter_mut().find(|c| c.id == clip_id) {
                                            let r = clip_rect(c, grid_r, state);
                                            let offset = c.offset_steps;
                                            let (start, len) = (c.start_step - offset, c.length_steps + offset);
                                            if let ClipKind::Automation { points, .. } = &mut c.kind {
                                                if index < points.len() {
                                                    let low = if index == 0 { 0.0 } else { points[index - 1].0 };
                                                    let high = points.get(index + 1).map_or(len, |pt| pt.0).max(low);
                                                    let x = ((pos.x - grid_r.left()) / state.step_px - start).clamp(low, high);
                                                    points[index] = (x, point_value(r, pos.y));
                                                    *sync_needed = true;
                                                }
                                            }
                                        }
                                    }
                                    ClipDrag::Move {
                                        clip_id,
                                        offset_steps,
                                    } => {
                                        if let Some(c) = project
                                            .playlist_clips
                                            .iter_mut()
                                            .find(|c| c.id == clip_id)
                                        {
                                            c.start_step =
                                                snap_round(step_f - offset_steps).max(0.0);
                                            c.track_index = tr_idx;
                                            *sync_needed = true;
                                        }
                                    }
                                    ClipDrag::Resize {
                                        clip_id,
                                        orig_start,
                                    } => {
                                        if let Some(c) = project
                                            .playlist_clips
                                            .iter_mut()
                                            .find(|c| c.id == clip_id)
                                        {
                                            let end_s = snap_round(step_f)
                                                .max(orig_start + state.snap_steps);
                                            let mut length = (end_s - orig_start).max(4.0);
                                            if let Some(limit) = audio_steps_available(&project.samples, project.bpm, c) {
                                                // un audio no puede alargarse más que lo grabado
                                                length = length.min(limit).max(0.25);
                                            }
                                            c.length_steps = length;
                                            *sync_needed = true;
                                        }
                                    }
                                    ClipDrag::TrimStart { clip_id, orig_end } => {
                                        if let Some(c) = project
                                            .playlist_clips
                                            .iter_mut()
                                            .find(|c| c.id == clip_id)
                                        {
                                            // no se puede ir antes del inicio de la grabación ni cruzar el final
                                            let earliest = c.start_step - c.offset_steps;
                                            let new_start = snap_round(step_f).clamp(earliest, orig_end - 0.25);
                                            c.offset_steps += new_start - c.start_step;
                                            c.start_step = new_start;
                                            c.length_steps = orig_end - new_start;
                                            *sync_needed = true;
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if ui.input(|i| i.pointer.primary_released()) {
                        state.drag = None;
                    }

                    // Dibujar Clips + Cabezal Canción
                    if ui.is_rect_visible(grid_r) {
                        let p = ui.painter();
                        for clip in &project.playlist_clips {
                            if !matches!(clip.kind, ClipKind::Pattern) {
                                draw_special_clip(p, project, clip, clip_rect(clip, grid_r, state), state.step_px);
                                continue;
                            }
                            let pat = project.patterns.iter().find(|pt| pt.id == clip.pattern_id);
                            let pat_name = pat.map(|pt| pt.name.as_str()).unwrap_or("Patrón");
                            let col = pat.map(|pt| rgb(pt.color)).unwrap_or(FL_ORANGE);

                            let x0 = grid_r.left() + clip.start_step * state.step_px;
                            let x1 =
                                grid_r.left() + (clip.start_step + clip.length_steps) * state.step_px;
                            let Some(row) = state.row_of(clip.track_index) else { continue };
                            let y0 = grid_r.top() + row as f32 * state.track_h + 2.0;
                            let y1 = y0 + state.track_h - 4.0;
                            let r = Rect::from_min_max(
                                Pos2::new(x0, y0),
                                Pos2::new(x1.max(x0 + 8.0), y1),
                            );

                            let body_col =
                                Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 65);
                            p.rect_filled(r, CornerRadius::same(3), body_col);
                            p.rect_stroke(
                                r,
                                CornerRadius::same(3),
                                Stroke::new(1.0_f32, col),
                                egui::StrokeKind::Inside,
                            );

                            let hdr = Rect::from_min_max(
                                r.min,
                                Pos2::new(r.right(), (r.top() + 13.0).min(r.bottom())),
                            );
                            p.rect_filled(hdr, CornerRadius::same(2), col);
                            let tx = clip_icon(p, hdr, &ClipKind::Pattern);
                            p.text(
                                Pos2::new(hdr.left() + tx, hdr.center().y),
                                egui::Align2::LEFT_CENTER,
                                pat_name,
                                egui::FontId::proportional(9.5),
                                Color32::BLACK,
                            );

                            if let Some(pt) = pat {
                                let pat_len = (pt.length_steps as f32).max(1.0);
                                let body_top = hdr.bottom() + 2.0;
                                let body_h = (r.bottom() - body_top - 2.0).max(4.0);
                                for (c_idx, ch) in project.channels.iter().enumerate() {
                                    if let Some(cd) = pt.channels.get(&ch.id) {
                                        let row_y = body_top
                                            + (c_idx as f32 / project.channels.len().max(1) as f32)
                                                * body_h;
                                        if !cd.notes.is_empty() {
                                            let band = body_h / project.channels.len().max(1) as f32;
                                            let lo = cd.notes.iter().map(|n| n.pitch).min().unwrap_or(60);
                                            let hi = cd.notes.iter().map(|n| n.pitch).max().unwrap_or(60);
                                            let span = (hi - lo).max(1) as f32;
                                            for n in &cd.notes {
                                                let nx = r.left()
                                                    + ((n.start_step - clip.offset_steps).rem_euclid(pat_len) / pat_len)
                                                        * r.width().min(pat_len * state.step_px);
                                                if nx < r.right() {
                                                    let ny = row_y + band * (1.0 - (n.pitch - lo) as f32 / span) * 0.9;
                                                    let w = (n.duration_steps * state.step_px).max(2.0);
                                                    p.line_segment(
                                                        [Pos2::new(nx, ny), Pos2::new((nx + w).min(r.right()), ny)],
                                                        Stroke::new(1.5_f32, BORDER_LIGHT),
                                                    );
                                                }
                                            }
                                        } else {
                                            for (si, st) in cd.steps.iter().enumerate() {
                                                if st.active {
                                                    let sx = r.left()
                                                        + ((si as f32 - clip.offset_steps).rem_euclid(pat_len) / pat_len)
                                                            * r.width()
                                                                .min(pat_len * state.step_px);
                                                    if sx < r.right() {
                                                        p.circle_filled(
                                                            Pos2::new(sx + 1.5, row_y),
                                                            1.3,
                                                            Color32::WHITE,
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        draw_recording_preview(ui.ctx(), p, project, state, grid_r);

                        for clip in &project.playlist_clips {
                            let r = clip_rect(clip, grid_r, state);
                            if clip.muted {
                                p.rect_filled(r, CornerRadius::same(3), Color32::from_black_alpha(150));
                            }
                            if state.selected.contains(&clip.id) {
                                p.rect_stroke(r, CornerRadius::same(3), Stroke::new(2.0_f32, FL_RED), egui::StrokeKind::Inside);
                            }
                        }

                        if project.loop_mode == LoopMode::Song {
                            let play_step = audio.telemetry.playhead_step();
                            let px = grid_r.left() + play_step * state.step_px;
                            p.line_segment(
                                [Pos2::new(px, ruler_r.top()), Pos2::new(px, grid_r.bottom())],
                                Stroke::new(2.0_f32, FL_RED),
                            );
                        }
                    }
                });
            state.scroll_x = area_out.state.offset.x;
            state.view_w = area_out.inner_rect.width();
            });
        });
    });
    if close {
        windows.playlist = false;
    }
}

const CLIP_HEADER: f32 = 13.0;

fn clip_rect(clip: &PlaylistClip, grid: Rect, state: &PlaylistUiState) -> Rect {
    // los clips de pistas plegadas quedan fuera de la vista
    let Some(row) = state.row_of(clip.track_index) else {
        return Rect::from_min_size(Pos2::new(-1.0e6, -1.0e6), Vec2::ZERO);
    };
    let x0 = grid.left() + clip.start_step * state.step_px;
    let y0 = grid.top() + row as f32 * state.track_h + 2.0;
    Rect::from_min_size(
        Pos2::new(x0, y0),
        Vec2::new(
            (clip.length_steps * state.step_px).max(8.0),
            state.track_h - 4.0,
        ),
    )
}

fn point_pos(r: Rect, step_px: f32, point: (f32, f32)) -> Pos2 {
    let top = r.top() + CLIP_HEADER + 3.0;
    Pos2::new(
        r.left() + point.0 * step_px,
        r.bottom() - 3.0 - point.1 * (r.bottom() - 3.0 - top),
    )
}

fn point_value(r: Rect, y: f32) -> f32 {
    let top = r.top() + CLIP_HEADER + 3.0;
    ((r.bottom() - 3.0 - y) / (r.bottom() - 3.0 - top)).clamp(0.0, 1.0)
}

fn nearest_point(points: &[(f32, f32)], r: Rect, step_px: f32, at: Pos2) -> Option<usize> {
    points
        .iter()
        .enumerate()
        .map(|(i, &pt)| (i, point_pos(r, step_px, pt).distance(at)))
        .filter(|(_, d)| *d <= 7.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// Clips de audio (forma de onda) y de automatización (curva con puntos)
fn draw_special_clip(
    p: &egui::Painter,
    project: &ProjectState,
    clip: &PlaylistClip,
    r: Rect,
    step_px: f32,
) {
    let (color, title) = match &clip.kind {
        ClipKind::Audio {
            sample_id,
            mixer_track,
        } => {
            let name = project
                .samples
                .get(sample_id)
                .map(|s| s.name.as_str())
                .unwrap_or("Audio");
            let dest = project.playlist_tracks.get(clip.track_index).and_then(|t| t.mixer_track).unwrap_or(*mixer_track);
            let route = if dest == 0 {
                "Maestro".into()
            } else {
                format!("Inserción {dest}")
            };
            let take = if clip.take_group != 0 {
                let mut firsts: Vec<(u64, &str)> = Vec::new();
                for c in project.playlist_clips.iter().filter(|c| c.take_group == clip.take_group) {
                    if let ClipKind::Audio { sample_id: sid, .. } = &c.kind {
                        match firsts.iter_mut().find(|(_, s)| *s == sid.as_str()) {
                            Some(f) => f.0 = f.0.min(c.id),
                            None => firsts.push((c.id, sid.as_str())),
                        }
                    }
                }
                firsts.sort();
                let n = firsts.iter().position(|(_, s)| *s == sample_id.as_str()).unwrap_or(0) + 1;
                format!("Toma {n} · ")
            } else {
                String::new()
            };
            (
                Color32::from_rgb(110, 210, 140),
                format!("{take}{name}  ({route})"),
            )
        }
        ClipKind::Automation { target, .. } => (
            Color32::from_rgb(225, 95, 145),
            project.automation_label(target),
        ),
        ClipKind::Pattern => return,
    };
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    p.rect_filled(r, CornerRadius::same(3), color.gamma_multiply(0.25));
    p.rect_stroke(
        r,
        CornerRadius::same(3),
        Stroke::new(1.0_f32, color),
        egui::StrokeKind::Inside,
    );
    let header = Rect::from_min_size(r.min, Vec2::new(r.width(), CLIP_HEADER));
    p.rect_filled(header, CornerRadius::same(2), color);
    let tx = clip_icon(&p, header, &clip.kind);
    p.text(
        Pos2::new(header.left() + tx, header.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(9.5),
        Color32::BLACK,
    );

    match &clip.kind {
        ClipKind::Audio { sample_id, .. } => {
            // rampas de los fundidos
            let (top, bottom) = (header.bottom(), r.bottom() - 1.0);
            if clip.fade_in > 0.0 {
                p.line_segment(
                    [
                        Pos2::new(r.left(), bottom),
                        Pos2::new(r.left() + clip.fade_in * step_px, top),
                    ],
                    Stroke::new(1.5_f32, Color32::WHITE),
                );
            }
            if clip.fade_out > 0.0 {
                p.line_segment(
                    [
                        Pos2::new(r.right() - clip.fade_out * step_px, top),
                        Pos2::new(r.right(), bottom),
                    ],
                    Stroke::new(1.5_f32, Color32::WHITE),
                );
            }
            let Some(buf) = project.samples.get(sample_id) else {
                return;
            };
            let frames_per_px =
                buf.sample_rate as f32 * 60.0 / project.bpm.max(30.0) / 4.0 / step_px;
            let middle = (header.bottom() + r.bottom()) * 0.5;
            let half = (r.bottom() - header.bottom()) * 0.48;
            // solo las columnas visibles
            let first = (p.clip_rect().left() - r.left()).max(0.0) as usize;
            let last = (p.clip_rect().right() - r.left()).max(0.0) as usize;
            let skipped = clip.offset_steps * step_px * frames_per_px;
            let gain = 10f32.powf(clip.gain_db / 20.0);
            for x in first..last {
                let a = (skipped + x as f32 * frames_per_px) as usize;
                let b = ((skipped + (x + 1) as f32 * frames_per_px) as usize).min(buf.left.len());
                if a >= b {
                    break;
                }
                let stride = ((b - a) / 32).max(1);
                let amp = buf.left[a..b]
                    .iter()
                    .step_by(stride)
                    .fold(0.0f32, |m, v| m.max(v.abs()))
                    .max(0.0) * gain
                    .min(1.0);
                let px = r.left() + x as f32;
                p.line_segment(
                    [
                        Pos2::new(px, middle - amp * half),
                        Pos2::new(px, middle + amp * half + 0.5),
                    ],
                    Stroke::new(1.0_f32, color),
                );
            }
        }
        ClipKind::Automation { points, .. } => {
            let content = r.translate(Vec2::new(-clip.offset_steps * step_px, 0.0));
            let mut line = Vec::new();
            for pair in points.windows(2) {
                for n in 0..=24 {
                    let x = pair[0].0 + (pair[1].0 - pair[0].0) * n as f32 / 24.0;
                    if let Some(y) =
                        crate::model::automation_value_with_curve(points, x, clip.automation_curve)
                    {
                        if clip.automation_curve == crate::model::AutomationCurve::Hold && n == 24 {
                            line.push(point_pos(content, step_px, (x, pair[0].1)));
                        }
                        line.push(point_pos(content, step_px, (x, y)));
                    }
                }
            }
            p.add(egui::Shape::line(line, Stroke::new(1.8_f32, color)));
            let line: Vec<Pos2> = points
                .iter()
                .map(|&pt| point_pos(content, step_px, pt))
                .collect();
            for pt in line {
                p.circle_filled(pt, 3.2, Color32::WHITE);
                p.circle_stroke(pt, 3.2, Stroke::new(1.0_f32, color));
            }
        }
        ClipKind::Pattern => {}
    }
}

/// Parámetros automatizables según la pista de Mixer y el canal seleccionados
fn automation_targets(project: &ProjectState) -> Vec<AutoTarget> {
    let mut targets = vec![AutoTarget::MasterVolume, AutoTarget::Tempo];
    let track = project.selected_mixer_track;
    targets.push(AutoTarget::MixerVolume(track));
    if track > 0 {
        targets.push(AutoTarget::MixerPan(track));
    }
    if let Some(mixer) = project.mixer_tracks.get(track) {
        for fx in &mixer.effects {
            targets.push(AutoTarget::FxMix {
                track,
                fx_id: fx.id,
            });
            if let Some(plugin) = &fx.plugin {
                for param in &plugin.params {
                    targets.push(AutoTarget::PluginFxParam {
                        track,
                        fx_id: fx.id,
                        param_id: param.id,
                    });
                }
                continue;
            }
            let labels = crate::model::MixerEffect::param_labels(fx);
            for (param, label) in labels.iter().enumerate() {
                if *label != "-" {
                    targets.push(AutoTarget::FxParam {
                        track,
                        fx_id: fx.id,
                        param,
                    });
                }
            }
        }
    }
    if let Some(ch) = project.selected_channel() {
        targets.push(AutoTarget::ChannelVolume(ch.id.clone()));
        targets.push(AutoTarget::ChannelPan(ch.id.clone()));
        if let crate::model::ChannelInstrument::Clap(plugin) = &ch.instrument {
            for param in &plugin.params {
                targets.push(AutoTarget::InstrumentParam {
                    channel_id: ch.id.clone(),
                    param_id: param.id,
                });
            }
        }
    }
    targets
}

/// Ctrl+A/C/X/V/B y Supr sobre los clips seleccionados
fn clip_keys(
    ui: &egui::Ui,
    state: &mut PlaylistUiState,
    project: &mut ProjectState,
    hover_step: Option<f32>,
    playhead: f32,
    hint: &mut String,
) -> bool {
    use crate::edit::{CLIPBOARD_MARK, copy_clips, paste_clips};
    use egui::{Event, Key};
    let events = ui.input(|i| i.events.clone());
    let mut changed = false;
    for event in events {
        match event {
            Event::Copy | Event::Cut if !state.selected.is_empty() => {
                state.clipboard = copy_clips(project, &state.selected);
                ui.ctx().copy_text(CLIPBOARD_MARK.into());
                *hint = format!("{} clips copiados", state.clipboard.len());
                if matches!(event, Event::Cut) {
                    project
                        .playlist_clips
                        .retain(|c| !state.selected.contains(&c.id));
                    state.selected.clear();
                    changed = true;
                }
            }
            Event::Paste(_) if !state.clipboard.is_empty() => {
                let at = hover_step.unwrap_or_else(|| project.bar_start(playhead));
                state.selected = paste_clips(project, &state.clipboard, at);
                state.tool = PlaylistTool::Select;
                changed = true;
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => match key {
                Key::A if modifiers.command => {
                    state.selected = project.playlist_clips.iter().map(|c| c.id).collect();
                    state.tool = PlaylistTool::Select;
                }
                Key::B if modifiers.command && !state.selected.is_empty() => {
                    let copies = copy_clips(project, &state.selected);
                    let end = copies
                        .iter()
                        .map(|c| c.start_step + c.length_steps)
                        .fold(0.0, f32::max);
                    state.selected = paste_clips(project, &copies, end);
                    changed = true;
                }
                Key::D if modifiers.command => {
                    state.selected.clear();
                }
                Key::P | Key::E | Key::C | Key::T | Key::D
                    if !modifiers.command
                        && !modifiers.alt
                        && !ui
                            .ctx()
                            .data(|d| d.get_temp::<bool>(egui::Id::new("typing_piano_enabled")))
                            .unwrap_or(false) =>
                {
                    state.tool = match key {
                        Key::P => PlaylistTool::Draw,
                        Key::E => PlaylistTool::Select,
                        Key::C => PlaylistTool::Cut,
                        Key::T => PlaylistTool::Mute,
                        _ => PlaylistTool::Erase,
                    };
                }
                Key::Delete | Key::Backspace if !state.selected.is_empty() => {
                    project
                        .playlist_clips
                        .retain(|c| !state.selected.contains(&c.id));
                    state.selected.clear();
                    changed = true;
                }
                _ => {}
            },
            _ => {}
        }
    }
    changed
}

/// Las pistas de la Playlist solo suenan en modo CANCIÓN: si el usuario las silencia, es que
/// quiere oír el arreglo, así que se cambia de modo en vez de dejar el botón sin efecto.
fn switch_to_song_for_mute(project: &mut ProjectState, hint: &mut String) {
    if project.loop_mode == LoopMode::Pattern && !project.playlist_clips.is_empty() {
        project.loop_mode = LoopMode::Song;
        *hint = "Modo CANCIÓN activado: el silenciado de pistas de la Playlist solo afecta al arreglo".into();
    }
}

type RecordingPreview = (f32, std::sync::Arc<parking_lot::Mutex<Vec<f32>>>, u32);

/// Clip provisional que crece mientras se graba, con la onda que va entrando
fn draw_recording_preview(
    ctx: &egui::Context,
    p: &egui::Painter,
    project: &ProjectState,
    state: &PlaylistUiState,
    grid: Rect,
) {
    let Some((start, peaks, rate)) = ctx.data(|d| d.get_temp::<RecordingPreview>(egui::Id::new("rec_preview"))) else {
        return;
    };
    let peaks = peaks.lock();
    let frames = peaks.len() * crate::input::PEAK_FRAMES;
    let steps = (frames as f32 / rate.max(1) as f32 * project.bpm.max(30.0) / 15.0).max(0.5);
    let track = project.free_playlist_track(start, steps);
    let Some(row) = state.row_of(track) else { return };
    let r = Rect::from_min_size(
        Pos2::new(grid.left() + start * state.step_px, grid.top() + row as f32 * state.track_h + 2.0),
        Vec2::new((steps * state.step_px).max(8.0), state.track_h - 4.0),
    );
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    p.rect_filled(r, CornerRadius::same(3), FL_RED.gamma_multiply(0.25));
    p.rect_stroke(r, CornerRadius::same(3), Stroke::new(1.0_f32, FL_RED), egui::StrokeKind::Inside);
    let header = Rect::from_min_size(r.min, Vec2::new(r.width(), CLIP_HEADER));
    p.rect_filled(header, CornerRadius::same(2), FL_RED);
    p.text(
        Pos2::new(header.left() + 4.0, header.center().y),
        egui::Align2::LEFT_CENTER,
        "● Grabando...",
        egui::FontId::proportional(9.5),
        Color32::WHITE,
    );
    let middle = (header.bottom() + r.bottom()) * 0.5;
    let half = (r.bottom() - header.bottom()) * 0.48;
    let per_px = (frames as f32 / r.width().max(1.0)).max(1.0);
    let visible_from = (p.clip_rect().left() - r.left()).max(0.0) as usize;
    let visible_to = (p.clip_rect().right() - r.left()).max(0.0) as usize;
    for x in visible_from..visible_to.min(r.width() as usize) {
        let a = (x as f32 * per_px) as usize / crate::input::PEAK_FRAMES;
        let b = (((x + 1) as f32 * per_px) as usize / crate::input::PEAK_FRAMES + 1).min(peaks.len());
        if a >= b {
            continue;
        }
        let amp = peaks[a..b].iter().fold(0.0f32, |m, v| m.max(*v)).min(1.0);
        let px = r.left() + x as f32;
        p.line_segment(
            [Pos2::new(px, middle - amp * half), Pos2::new(px, middle + amp * half + 0.5)],
            Stroke::new(1.0_f32, Color32::WHITE),
        );
    }
}

/// Pasos de audio que quedan por reproducir desde el desfase actual del clip
fn audio_steps_available(
    samples: &std::collections::HashMap<String, std::sync::Arc<crate::model::SampleBuffer>>,
    bpm: f32,
    clip: &PlaylistClip,
) -> Option<f32> {
    let ClipKind::Audio { sample_id, .. } = &clip.kind else { return None };
    let buffer = samples.get(sample_id)?;
    let total = buffer.left.len() as f32 / buffer.sample_rate.max(1) as f32 * bpm.max(30.0) / 15.0;
    Some((total - clip.offset_steps).max(0.25))
}

/// Icono vectorial del tipo de clip en su cabecera (cuadrícula, onda o curva); devuelve dónde empieza el texto
fn clip_icon(p: &egui::Painter, hdr: Rect, kind: &ClipKind) -> f32 {
    if hdr.width() < 40.0 {
        return 4.0;
    }
    let ink = Stroke::new(1.2_f32, Color32::from_black_alpha(200));
    let c = Pos2::new(hdr.left() + 8.0, hdr.center().y);
    match kind {
        ClipKind::Pattern => {
            for (dx, dy) in [(-3.0, -3.0), (1.0, -3.0), (-3.0, 1.0), (1.0, 1.0)] {
                p.rect_filled(Rect::from_min_size(Pos2::new(c.x + dx, c.y + dy), Vec2::splat(2.5)), CornerRadius::ZERO, ink.color);
            }
        }
        ClipKind::Audio { .. } => {
            for (i, h) in [2.0, 4.5, 3.0, 5.0, 2.0].into_iter().enumerate() {
                let x = c.x - 4.0 + i as f32 * 2.0;
                p.line_segment([Pos2::new(x, c.y - h), Pos2::new(x, c.y + h)], ink);
            }
        }
        ClipKind::Automation { .. } => {
            let pts = [(-4.5, 3.0), (-1.5, -3.0), (1.5, 1.0), (4.5, -3.5)];
            for w in pts.windows(2) {
                p.line_segment(
                    [Pos2::new(c.x + w[0].0, c.y + w[0].1), Pos2::new(c.x + w[1].0, c.y + w[1].1)],
                    ink,
                );
            }
        }
    }
    16.0
}

/// Entrada del clic derecho de la cabecera: submenú con el destino en la consola
fn send_menu(ui: &mut egui::Ui, project: &mut ProjectState, t: usize, sync_needed: &mut bool) {
    ui.menu_button("Enviar a la consola", |ui| send_menu_items(ui, project, t, sync_needed));
}

/// Opciones de destino de una pista de la Playlist: cada clip, Maestro, una inserción o una nueva
fn send_menu_items(ui: &mut egui::Ui, project: &mut ProjectState, t: usize, sync_needed: &mut bool) {
    let current = project.playlist_tracks[t].mixer_track;
    let mut pick = None;
    if ui.selectable_label(current.is_none(), "Según cada clip").clicked() {
        pick = Some(None);
    }
    if ui.selectable_label(current == Some(0), "Maestro").clicked() {
        pick = Some(Some(0));
    }
    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
        for i in 1..project.mixer_shown() {
            let name = project.mixer_tracks.get(i).map(|m| m.name.clone()).unwrap_or_default();
            if ui.selectable_label(current == Some(i), format!("{i}  {name}")).clicked() {
                pick = Some(Some(i));
            }
        }
    });
    ui.separator();
    if project.mixer_shown() < project.mixer_tracks.len() && ui.button("+ Nueva inserción").clicked() {
        let new = project.mixer_shown();
        project.mixer_visible = new;
        pick = Some(Some(new));
    }
    if let Some(dest) = pick {
        project.playlist_tracks[t].mixer_track = dest;
        if let Some(insert) = dest {
            let name = project.playlist_tracks[t].name.clone();
            project.name_free_insert(insert, &name);
        }
        *sync_needed = true;
        ui.close();
    }
}

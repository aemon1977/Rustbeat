use crate::audio::{AudioCommand, AudioEngineHandle};
use crate::edit::{
    CLIPBOARD_MARK, add_chord, arpeggiate, copy_notes, move_notes, paste_notes, strum,
};
use crate::model::{LoopMode, NoteEvent, ProjectState, ScaleType, is_black_key, midi_note_name};
use crate::ui::theme::{
    BG_HEADER, BG_PANEL_DARK, BG_WELL, BORDER_DARK, FL_GREEN, FL_ORANGE, TEXT_DIM, TEXT_MAIN, rgb,
};
use crate::ui::toolbar::WindowVisibility;
use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PianoTool {
    Draw,
    Paint,
    Erase,
    Select,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ControlLaneMode {
    Velocity,
    Pan,
}

#[derive(Clone, Copy, PartialEq)]
pub enum DragAction {
    Move {
        note_id: u64,
        grab_offset_steps: f32,
    },
    Resize {
        note_id: u64,
        orig_start: f32,
    },
    Create {
        note_id: u64,
        anchor_step: f32,
    },
    MoveSelection {
        anchor_step: f32,
        anchor_pitch: i32,
    },
    Box {
        from: Pos2,
    },
}

pub struct PianoRollUiState {
    pub tool: PianoTool,
    pub lane_mode: ControlLaneMode,
    pub snap_steps: f32,
    pub default_dur_steps: f32,
    pub scale: ScaleType,
    pub scale_root: i32,
    pub ghost_notes: bool,
    pub draw_slide: bool,
    pub step_px: f32,
    pub row_h: f32,
    pub drag: Option<DragAction>,
    pub auditioned_key: Option<i32>,
    pub initial_scroll_done: bool,
    pub selected: HashSet<u64>,
    pub clipboard: Vec<NoteEvent>,
    /// (id, inicio, tono) al empezar a arrastrar la selección
    drag_origin: Vec<(u64, f32, i32)>,
    /// Los atajos de edición van a la última ventana en la que se pulsó
    pub focused: bool,
    pub claimed_focus: bool,
    /// Sin esto la ventana ocupa media pantalla y no tapa al Mixer
    pub wide: bool,
}

impl Default for PianoRollUiState {
    fn default() -> Self {
        Self {
            tool: PianoTool::Draw,
            lane_mode: ControlLaneMode::Velocity,
            snap_steps: 1.0,
            default_dur_steps: 1.0,
            scale: ScaleType::MinorNatural,
            scale_root: 9, // La (A)
            ghost_notes: true,
            draw_slide: false,
            step_px: 26.0,
            row_h: 15.0,
            drag: None,
            auditioned_key: None,
            initial_scroll_done: false,
            selected: HashSet::new(),
            clipboard: Vec::new(),
            drag_origin: Vec::new(),
            focused: false,
            claimed_focus: false,
            wide: false,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_piano_roll(
    ctx: &egui::Context,
    project: &mut ProjectState,
    audio: &AudioEngineHandle,
    windows: &mut WindowVisibility,
    state: &mut PianoRollUiState,
    hint: &mut String,
    sync_needed: &mut bool,
    reset_pos: bool,
    avail_rect: Rect,
) {
    let layout_rect = crate::ui::layout::zones(avail_rect).piano_roll;
    let mut win = egui::Window::new(RichText::new("Piano Roll").strong().size(12.0))
        .id(egui::Id::new("fl_win_piano_roll"))
        .open(&mut windows.piano_roll)
        .resizable(true)
        .movable(true)
        .collapsible(true)
        .default_rect(layout_rect)
        .min_width(480.0)
        .min_height(260.0)
        .constrain_to(avail_rect);

    if reset_pos {
        win = win.current_pos(layout_rect.min);
    }

    let mut close = false;
    let win = crate::ui::winbar::dock(ctx, "fl_win_piano_roll", avail_rect, layout_rect, win);
    win.show(ctx, |ui| {
        let bar = crate::ui::winbar::bar(ui, "fl_win_piano_roll", "Piano Roll");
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

        // Barra superior del Piano Roll
        egui::Frame::new()
            .fill(BG_HEADER)
            .corner_radius(3)
            .inner_margin(egui::Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let sel_name = project
                        .selected_channel()
                        .map(|c| c.name.clone())
                        .unwrap_or_else(|| "Elegir canal".into());
                    egui::ComboBox::from_id_salt("pr_channel_sel")
                        .selected_text(RichText::new(sel_name).strong().size(11.0))
                        .width(118.0)
                        .show_ui(ui, |ui| {
                            let list: Vec<(String, String)> = project
                                .channels
                                .iter()
                                .map(|c| (c.id.clone(), c.name.clone()))
                                .collect();
                            for (cid, cname) in list {
                                if ui
                                    .selectable_label(project.selected_channel_id == cid, cname)
                                    .clicked()
                                {
                                    project.selected_channel_id = cid;
                                }
                            }
                        });

                    ui.toggle_value(&mut state.wide, RichText::new("⬌ Ancho").size(10.0))
                        .on_hover_text("Permitir ensanchar el Piano Roll");
                    ui.separator();

                    // Herramientas
                    for (tool, label) in [
                        (PianoTool::Draw, "✏ Dibujar"),
                        (PianoTool::Paint, "🖌 Pintar"),
                        (PianoTool::Erase, "⌫ Borrar"),
                        (PianoTool::Select, "⬚ Seleccionar"),
                    ] {
                        let active = state.tool == tool;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(label).size(10.5).color(if active {
                                        Color32::BLACK
                                    } else {
                                        TEXT_MAIN
                                    }),
                                )
                                .fill(if active {
                                    FL_ORANGE
                                } else {
                                    BG_PANEL_DARK
                                }),
                            )
                            .clicked()
                        {
                            state.tool = tool;
                        }
                    }

                    ui.separator();

                    // Rejilla / Snap
                    ui.label(RichText::new("Imán:").size(10.5).color(TEXT_DIM));
                    egui::ComboBox::from_id_salt("pr_snap_sel")
                        .selected_text(match state.snap_steps {
                            x if (x - 0.25).abs() < 0.01 => "1/4 Paso",
                            x if (x - 0.5).abs() < 0.01 => "1/2 Paso",
                            x if (x - 1.0).abs() < 0.01 => "Paso",
                            x if (x - 2.0).abs() < 0.01 => "1/2 Tiempo",
                            _ => "Tiempo",
                        })
                        .width(76.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut state.snap_steps, 0.25, "1/4 Paso");
                            ui.selectable_value(&mut state.snap_steps, 0.5, "1/2 Paso");
                            ui.selectable_value(&mut state.snap_steps, 1.0, "Paso (1/16)");
                            ui.selectable_value(&mut state.snap_steps, 2.0, "1/2 Tiempo");
                            ui.selectable_value(&mut state.snap_steps, 4.0, "Tiempo (1/4)");
                        });

                    // Escala resaltada
                    ui.label(RichText::new("Escala:").size(10.5).color(TEXT_DIM));
                    egui::ComboBox::from_id_salt("pr_scale_sel")
                        .selected_text(state.scale.label())
                        .width(88.0)
                        .show_ui(ui, |ui| {
                            for sc in ScaleType::ALL {
                                ui.selectable_value(&mut state.scale, sc, sc.label());
                            }
                        });
                    if state.scale != ScaleType::None {
                        const ROOTS: [&str; 12] = [
                            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
                        ];
                        egui::ComboBox::from_id_salt("pr_root_sel")
                            .selected_text(ROOTS[state.scale_root.rem_euclid(12) as usize])
                            .width(44.0)
                            .show_ui(ui, |ui| {
                                for (i, &rname) in ROOTS.iter().enumerate() {
                                    ui.selectable_value(&mut state.scale_root, i as i32, rname);
                                }
                            });
                    }

                    ui.checkbox(&mut state.ghost_notes, RichText::new("Fantasma").size(10.5))
                        .on_hover_text("Ver notas fantasma de otros canales del mismo patrón");

                    ui.separator();
                    ui.label(RichText::new("Zoom:").size(10.0).color(TEXT_DIM));
                    ui.add(egui::Slider::new(&mut state.step_px, 14.0..=48.0).show_value(false));

                    // Herramientas rápidas estilo FL Studio
                    let ch_id = project.selected_channel_id.clone();
                    let pat_len = project.patterns[pat_idx].length_steps as f32;

                    ui.checkbox(&mut state.draw_slide, "Slide (S)");
                    let quantize_pressed = state.focused
                        && !ui.ctx().wants_keyboard_input()
                        && ui.input(|i| {
                            (i.modifiers.command || i.modifiers.alt) && i.key_pressed(egui::Key::Q)
                        });
                    if ui
                        .small_button("Cuantizar")
                        .on_hover_text("Alinear notas a la rejilla actual (Ctrl+Q)")
                        .clicked()
                        || quantize_pressed
                    {
                        if let Some(d) = project.patterns[pat_idx].channels.get_mut(&ch_id) {
                            for n in d.notes.iter_mut().filter(|n| {
                                state.selected.is_empty() || state.selected.contains(&n.id)
                            }) {
                                n.start_step = ((n.start_step / state.snap_steps).round()
                                    * state.snap_steps)
                                    .clamp(0.0, (pat_len - state.snap_steps).max(0.0));
                                n.duration_steps = ((n.duration_steps / state.snap_steps).round()
                                    * state.snap_steps)
                                    .max(state.snap_steps);
                            }
                            *sync_needed = true;
                            *hint = "Notas cuantizadas al imán actual".into();
                        }
                    }

                    ui.menu_button(RichText::new("Humanizar").size(10.5), |ui| {
                        let (tid, vid) = (egui::Id::new("hum_timing"), egui::Id::new("hum_vel"));
                        let mut timing: f32 = ui.ctx().data(|d| d.get_temp(tid)).unwrap_or(0.15);
                        let mut vel: f32 = ui.ctx().data(|d| d.get_temp(vid)).unwrap_or(0.10);
                        ui.add(egui::Slider::new(&mut timing, 0.0..=0.5).text("Tiempo (± pasos)"));
                        ui.add(egui::Slider::new(&mut vel, 0.0..=0.4).text("Velocidad (±)"));
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(tid, timing);
                            d.insert_temp(vid, vel);
                        });
                        ui.label(RichText::new("Afecta a las notas seleccionadas, o a todas si no hay selección.").size(10.0).color(TEXT_DIM));
                        if ui.button("Aplicar").clicked() {
                            if let Some(d) = project.patterns[pat_idx].channels.get_mut(&ch_id) {
                                let seed = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map_or(1, |t| t.as_nanos() as u64 | 1);
                                crate::edit::humanize_notes(&mut d.notes, &state.selected, timing, vel, pat_len, seed);
                                *sync_needed = true;
                                *hint = "Notas humanizadas".into();
                            }
                            ui.close();
                        }
                    })
                    .response
                    .on_hover_text("Variar un poco el momento y la fuerza de las notas");

                    if ui
                        .small_button("Legato")
                        .on_hover_text("Extender cada nota hasta la siguiente (Ctrl+L)")
                        .clicked()
                        || (state.focused
                            && !ui.ctx().wants_keyboard_input()
                            && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::L)))
                    {
                        if let Some(d) = project.patterns[pat_idx].channels.get_mut(&ch_id) {
                            d.notes.sort_by(|a, b| {
                                a.start_step
                                    .partial_cmp(&b.start_step)
                                    .unwrap_or(std::cmp::Ordering::Equal)
                            });
                            for i in 0..d.notes.len() {
                                let next_start = d
                                    .notes
                                    .iter()
                                    .skip(i + 1)
                                    .find(|n| n.start_step > d.notes[i].start_step + 0.05)
                                    .map(|n| n.start_step)
                                    .unwrap_or(pat_len);
                                d.notes[i].duration_steps =
                                    (next_start - d.notes[i].start_step).max(state.snap_steps);
                            }
                            *sync_needed = true;
                            *hint = "Legato aplicado a las notas del canal".into();
                        }
                    }

                    if ui
                        .small_button("-8va")
                        .on_hover_text("Bajar 1 octava")
                        .clicked()
                    {
                        if let Some(d) = project.patterns[pat_idx].channels.get_mut(&ch_id) {
                            for n in &mut d.notes {
                                n.pitch = (n.pitch - 12).clamp(0, 127);
                            }
                            *sync_needed = true;
                        }
                    }
                    if ui
                        .small_button("+8va")
                        .on_hover_text("Subir 1 octava")
                        .clicked()
                    {
                        if let Some(d) = project.patterns[pat_idx].channels.get_mut(&ch_id) {
                            for n in &mut d.notes {
                                n.pitch = (n.pitch + 12).clamp(0, 127);
                            }
                            *sync_needed = true;
                        }
                    }
                    ui.menu_button(RichText::new("Selección ▾").size(10.5), |ui| {
                        let Some(d) = project.patterns[pat_idx].channels.get_mut(&ch_id) else {
                            return;
                        };
                        if state.selected.is_empty() {
                            ui.label("Selecciona notas primero");
                            return;
                        }
                        let mut next = project.next_id;
                        let mut done = false;
                        for (label, intervals) in [
                            ("Acorde mayor", &[4, 7][..]),
                            ("Acorde menor", &[3, 7][..]),
                            ("Acorde de séptima", &[4, 7, 10][..]),
                            ("Acorde menor 7ª", &[3, 7, 10][..]),
                        ] {
                            if ui.button(label).clicked() {
                                add_chord(
                                    &mut d.notes,
                                    &mut state.selected,
                                    intervals,
                                    127,
                                    &mut next,
                                );
                                done = true;
                            }
                        }
                        ui.separator();
                        if ui.button("Rasguear").clicked() {
                            strum(&mut d.notes, &state.selected, 0.25);
                            done = true;
                        }
                        if ui.button("Arpegiar").clicked() {
                            arpeggiate(
                                &mut d.notes,
                                &mut state.selected,
                                state.snap_steps.max(0.5),
                                &mut next,
                            );
                            done = true;
                        }
                        ui.separator();
                        if ui.button("Activar / quitar deslizamiento").clicked() {
                            let all = d
                                .notes
                                .iter()
                                .filter(|n| state.selected.contains(&n.id))
                                .all(|n| n.slide);
                            for n in d
                                .notes
                                .iter_mut()
                                .filter(|n| state.selected.contains(&n.id))
                            {
                                n.slide = !all;
                            }
                            done = true;
                        }
                        if done {
                            project.next_id = next;
                            *sync_needed = true;
                            ui.close();
                        }
                    });
                    if ui
                        .small_button("Vaciar")
                        .on_hover_text("Borrar todas las notas de este canal")
                        .clicked()
                    {
                        if let Some(d) = project.patterns[pat_idx].channels.get_mut(&ch_id) {
                            d.notes.clear();
                            d.bend.clear();
                            d.pressure.clear();
                            d.slide.clear();
                            *sync_needed = true;
                        }
                    }
                    let has_curves = project.patterns[pat_idx].channels.get(&ch_id).is_some_and(|d| {
                        !(d.bend.is_empty() && d.pressure.is_empty() && d.slide.is_empty())
                    });
                    if has_curves
                        && ui
                            .small_button("Quitar expresión")
                            .on_hover_text("Borrar las curvas de bend, presión y «slide» MPE grabadas en este canal")
                            .clicked()
                    {
                        if let Some(d) = project.patterns[pat_idx].channels.get_mut(&ch_id) {
                            d.bend.clear();
                            d.pressure.clear();
                            d.slide.clear();
                            *sync_needed = true;
                        }
                    }
                });
            });

        ui.add_space(3.0);

        let pat_len = project.patterns[pat_idx].length_steps;
        let bar_steps = project.steps_per_bar() as usize;
        let ch_id = project.selected_channel_id.clone();
        let ch_color = project
            .selected_channel()
            .map(|c| rgb(c.color))
            .unwrap_or(FL_GREEN);

        if !project.patterns[pat_idx].channels.contains_key(&ch_id) {
            project.patterns[pat_idx].channels.insert(
                ch_id.clone(),
                crate::model::PatternChannelData::new(pat_len),
            );
        }

        // Recoger notas fantasma
        let mut ghost_rects: Vec<(f32, f32, i32)> = Vec::new();
        if state.ghost_notes {
            for (other_id, data) in &project.patterns[pat_idx].channels {
                if other_id != &ch_id {
                    for n in &data.notes {
                        ghost_rects.push((n.start_step, n.duration_steps, n.pitch));
                    }
                }
            }
        }

        let min_midi = 0;
        let max_midi = 127;
        let num_rows = (max_midi - min_midi + 1) as usize;
        let key_w = 56.0;
        let grid_w = (pat_len as f32 * state.step_px).max(ui.available_width() - key_w - 20.0);
        let grid_h = num_rows as f32 * state.row_h;

        let is_playing = audio
            .telemetry
            .is_playing
            .load(std::sync::atomic::Ordering::Relaxed);
        let play_step = if is_playing && project.loop_mode == LoopMode::Pattern {
            Some(audio.telemetry.playhead_step() % pat_len.max(1) as f32)
        } else {
            None
        };

        let mut next_alloc_id = project.next_id;
        let bend_curves = project.patterns[pat_idx]
            .channels
            .get(&ch_id)
            .map(|d| d.bend.clone())
            .unwrap_or_default();
        let notes = &mut project.patterns[pat_idx]
            .channels
            .get_mut(&ch_id)
            .unwrap()
            .notes;

        let vel_lane_h = 56.0;
        let scroll_h = (ui.available_height() - vel_lane_h - 14.0).max(150.0);

        let mut scroll_area = egui::ScrollArea::both()
            .id_salt("pr_grid_scroll")
            .max_height(scroll_h);
        if !state.initial_scroll_done {
            // Centrar la vista vertical inicial alrededor de C4-C5 (fila ~12-20)
            scroll_area = scroll_area.vertical_scroll_offset((max_midi - 70) as f32 * state.row_h);
            state.initial_scroll_done = true;
        }

        scroll_area.show(ui, |ui| {
            let (canvas_rect, _) =
                ui.allocate_exact_size(Vec2::new(key_w + grid_w, grid_h), Sense::hover());

            let key_area = Rect::from_min_max(
                canvas_rect.min,
                Pos2::new(canvas_rect.left() + key_w, canvas_rect.bottom()),
            );
            let grid_area = Rect::from_min_max(
                Pos2::new(canvas_rect.left() + key_w, canvas_rect.top()),
                canvas_rect.max,
            );

            // Teclado lateral interactivo
            let key_resp = ui.interact(key_area, ui.id().with("pr_keys"), Sense::click_and_drag());
            if key_resp.is_pointer_button_down_on() {
                if let Some(pos) = key_resp.interact_pointer_pos() {
                    let row = ((pos.y - key_area.top()) / state.row_h).floor() as i32;
                    let midi = (max_midi - row).clamp(min_midi, max_midi);
                    if state.auditioned_key != Some(midi) {
                        if let Some(prev) = state.auditioned_key {
                            audio.send(AudioCommand::PreviewNoteOff { note: prev });
                        }
                        audio.send(AudioCommand::PreviewChannelNoteOn {
                            channel_id: ch_id.clone(),
                            note: midi,
                            velocity: 0.85,
                        });
                        state.auditioned_key = Some(midi);
                    }
                }
            } else if let Some(prev) = state.auditioned_key.take() {
                audio.send(AudioCommand::PreviewNoteOff { note: prev });
            }

            let grid_resp =
                ui.interact(grid_area, ui.id().with("pr_grid"), Sense::click_and_drag());

            if ui.is_rect_visible(canvas_rect) {
                let p = ui.painter();
                for r in 0..num_rows {
                    let midi = max_midi - r as i32;
                    let y0 = canvas_rect.top() + r as f32 * state.row_h;
                    let y1 = y0 + state.row_h;
                    let black = is_black_key(midi);
                    let in_scale = state.scale.contains(midi, state.scale_root);

                    let row_bg = if in_scale {
                        if black {
                            Color32::from_rgb(35, 43, 50)
                        } else {
                            Color32::from_rgb(43, 52, 60)
                        }
                    } else if black {
                        Color32::from_rgb(26, 31, 38)
                    } else {
                        Color32::from_rgb(33, 39, 47)
                    };
                    p.rect_filled(
                        Rect::from_min_max(
                            Pos2::new(grid_area.left(), y0),
                            Pos2::new(grid_area.right(), y1),
                        ),
                        CornerRadius::ZERO,
                        row_bg,
                    );
                    p.line_segment(
                        [
                            Pos2::new(grid_area.left(), y1),
                            Pos2::new(grid_area.right(), y1),
                        ],
                        Stroke::new(0.5_f32, Color32::from_rgb(24, 28, 34)),
                    );

                    // Tecla de piano
                    let k_rect = Rect::from_min_max(
                        Pos2::new(key_area.left(), y0),
                        Pos2::new(key_area.right(), y1),
                    );
                    let is_aud = state.auditioned_key == Some(midi);
                    let k_col = if is_aud {
                        FL_ORANGE
                    } else if black {
                        Color32::from_rgb(32, 36, 42)
                    } else {
                        Color32::from_rgb(218, 224, 232)
                    };
                    p.rect_filled(k_rect, CornerRadius::ZERO, k_col);
                    p.rect_stroke(
                        k_rect,
                        CornerRadius::ZERO,
                        Stroke::new(0.6_f32, BORDER_DARK),
                        egui::StrokeKind::Inside,
                    );
                    if midi % 12 == 0 || !black {
                        let show_label = midi % 12 == 0 || state.row_h >= 16.0;
                        if show_label {
                            p.text(
                                Pos2::new(k_rect.right() - 4.0, k_rect.center().y),
                                egui::Align2::RIGHT_CENTER,
                                midi_note_name(midi),
                                egui::FontId::proportional(9.5),
                                if black || is_aud {
                                    Color32::WHITE
                                } else {
                                    Color32::from_rgb(40, 45, 52)
                                },
                            );
                        }
                    }
                }

                for s in 0..=pat_len {
                    let x = grid_area.left() + s as f32 * state.step_px;
                    let (w, col) = if s % bar_steps == 0 {
                        (1.5_f32, Color32::from_rgb(78, 90, 108))
                    } else if s % 4 == 0 {
                        (1.0_f32, Color32::from_rgb(56, 65, 78))
                    } else {
                        (0.6_f32, Color32::from_rgb(40, 46, 56))
                    };
                    p.line_segment(
                        [
                            Pos2::new(x, grid_area.top()),
                            Pos2::new(x, grid_area.bottom()),
                        ],
                        Stroke::new(w, col),
                    );
                }

                // Notas fantasma
                for &(gs, gd, gp) in &ghost_rects {
                    if gp < min_midi || gp > max_midi {
                        continue;
                    }
                    let row = (max_midi - gp) as f32;
                    let r = Rect::from_min_max(
                        Pos2::new(
                            grid_area.left() + gs * state.step_px,
                            grid_area.top() + row * state.row_h + 1.0,
                        ),
                        Pos2::new(
                            grid_area.left() + (gs + gd) * state.step_px,
                            grid_area.top() + (row + 1.0) * state.row_h - 1.0,
                        ),
                    );
                    p.rect_filled(
                        r,
                        CornerRadius::same(2),
                        Color32::from_rgba_unmultiplied(150, 165, 185, 42),
                    );
                    p.rect_stroke(
                        r,
                        CornerRadius::same(2),
                        Stroke::new(0.8_f32, Color32::from_rgba_unmultiplied(150, 165, 185, 85)),
                        egui::StrokeKind::Inside,
                    );
                }
            }

            if ui.input(|i| i.pointer.primary_pressed())
                && ui
                    .input(|i| i.pointer.interact_pos())
                    .is_some_and(|p| ui.clip_rect().contains(p) && grid_area.contains(p))
            {
                state.focused = true;
                state.claimed_focus = true;
            }
            if state.focused && !ui.ctx().wants_keyboard_input() {
                let hover_step = grid_resp.hover_pos().map(|p| {
                    (((p.x - grid_area.left()) / state.step_px) / state.snap_steps).floor()
                        * state.snap_steps
                });
                if edit_keys(
                    ui,
                    state,
                    notes,
                    hover_step,
                    pat_len as f32,
                    &mut next_alloc_id,
                    (min_midi, max_midi),
                    hint,
                ) {
                    *sync_needed = true;
                }
            }

            let snap = |val: f32| -> f32 { (val / state.snap_steps).floor() * state.snap_steps };
            let snap_round =
                |val: f32| -> f32 { (val / state.snap_steps).round() * state.snap_steps };

            if let Some(pos) = grid_resp.interact_pointer_pos() {
                let step_f =
                    ((pos.x - grid_area.left()) / state.step_px).clamp(0.0, pat_len as f32 - 0.1);
                let row_i = ((pos.y - grid_area.top()) / state.row_h).floor() as i32;
                let pitch = (max_midi - row_i).clamp(min_midi, max_midi);

                if state.tool == PianoTool::Select
                    && !ui.input(|i| i.pointer.secondary_down() || i.pointer.secondary_released())
                {
                    let note_at = |notes: &[NoteEvent], at: Pos2| {
                        let step = (at.x - grid_area.left()) / state.step_px;
                        let pitch =
                            max_midi - ((at.y - grid_area.top()) / state.row_h).floor() as i32;
                        notes
                            .iter()
                            .find(|n| {
                                n.pitch == pitch
                                    && step >= n.start_step
                                    && step <= n.start_step + n.duration_steps
                            })
                            .map(|n| n.id)
                    };
                    let shift = ui.input(|i| i.modifiers.shift);
                    if grid_resp.drag_started_by(egui::PointerButton::Primary) {
                        let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                        if let Some(id) = note_at(notes, from) {
                            let was_selected = state.selected.contains(&id);
                            if !was_selected {
                                if !shift {
                                    state.selected.clear();
                                }
                                state.selected.insert(id);
                            } else if shift {
                                // Mayús + arrastrar la selección: duplica
                                let copies = copy_notes(notes, &state.selected);
                                let first =
                                    copies.iter().map(|n| n.start_step).fold(f32::MAX, f32::min);
                                state.selected = paste_notes(
                                    notes,
                                    &copies,
                                    first,
                                    pat_len as f32,
                                    &mut next_alloc_id,
                                );
                                *sync_needed = true;
                            }
                            state.drag_origin = notes
                                .iter()
                                .filter(|n| state.selected.contains(&n.id))
                                .map(|n| (n.id, n.start_step, n.pitch))
                                .collect();
                            state.drag = Some(DragAction::MoveSelection {
                                anchor_step: (from.x - grid_area.left()) / state.step_px,
                                anchor_pitch: max_midi
                                    - ((from.y - grid_area.top()) / state.row_h).floor() as i32,
                            });
                        } else {
                            if !shift {
                                state.selected.clear();
                            }
                            state.drag = Some(DragAction::Box { from });
                        }
                    } else if grid_resp.clicked_by(egui::PointerButton::Primary) {
                        match note_at(notes, pos) {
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
                        Some(DragAction::MoveSelection {
                            anchor_step,
                            anchor_pitch,
                        }) => {
                            for n in notes.iter_mut() {
                                if let Some(o) = state.drag_origin.iter().find(|o| o.0 == n.id) {
                                    (n.start_step, n.pitch) = (o.1, o.2);
                                }
                            }
                            move_notes(
                                notes,
                                &state.selected,
                                snap_round(step_f - anchor_step),
                                pitch - anchor_pitch,
                                pat_len as f32,
                                (min_midi, max_midi),
                            );
                            *sync_needed = true;
                        }
                        Some(DragAction::Box { from }) => {
                            let area = Rect::from_two_pos(from, pos);
                            for n in notes.iter() {
                                let r =
                                    note_rect(n, grid_area, state.step_px, state.row_h, max_midi);
                                if r.intersects(area) {
                                    state.selected.insert(n.id);
                                }
                            }
                            ui.painter().rect_stroke(
                                area,
                                CornerRadius::ZERO,
                                Stroke::new(1.0_f32, FL_ORANGE),
                                egui::StrokeKind::Inside,
                            );
                        }
                        _ => {}
                    }
                } else if grid_resp.secondary_clicked()
                    || (ui.input(|i| i.pointer.secondary_down()) && grid_resp.hovered())
                    || (state.tool == PianoTool::Erase && ui.input(|i| i.pointer.primary_down()))
                {
                    let before = notes.len();
                    notes.retain(|n| {
                        !(n.pitch == pitch
                            && step_f >= n.start_step
                            && step_f <= n.start_step + n.duration_steps)
                    });
                    if notes.len() != before {
                        *sync_needed = true;
                    }
                } else if grid_resp.drag_started_by(egui::PointerButton::Primary)
                    || grid_resp.clicked_by(egui::PointerButton::Primary)
                {
                    if let Some(hit) = notes
                        .iter()
                        .find(|n| {
                            n.pitch == pitch
                                && step_f >= n.start_step
                                && step_f <= n.start_step + n.duration_steps
                        })
                        .cloned()
                    {
                        let right_edge_x = grid_area.left()
                            + (hit.start_step + hit.duration_steps) * state.step_px;
                        if (pos.x - right_edge_x).abs() <= 7.0 {
                            state.drag = Some(DragAction::Resize {
                                note_id: hit.id,
                                orig_start: hit.start_step,
                            });
                        } else {
                            state.drag = Some(DragAction::Move {
                                note_id: hit.id,
                                grab_offset_steps: step_f - hit.start_step,
                            });
                        }
                        audio.send(AudioCommand::PreviewChannelNoteOn {
                            channel_id: ch_id.clone(),
                            note: hit.pitch,
                            velocity: hit.velocity,
                        });
                        state.auditioned_key = Some(hit.pitch);
                    } else {
                        let s0 = snap(step_f).clamp(0.0, pat_len as f32 - state.snap_steps);
                        next_alloc_id += 1;
                        let nid = next_alloc_id;
                        notes.push(NoteEvent {
                            id: nid,
                            pitch,
                            start_step: s0,
                            duration_steps: state.default_dur_steps.max(state.snap_steps),
                            velocity: 0.82,
                            pan: 0.0,
                            slide: state.draw_slide,
                        });
                        state.drag = Some(DragAction::Create {
                            note_id: nid,
                            anchor_step: s0,
                        });
                        audio.send(AudioCommand::PreviewChannelNoteOn {
                            channel_id: ch_id.clone(),
                            note: pitch,
                            velocity: 0.82,
                        });
                        state.auditioned_key = Some(pitch);
                        *sync_needed = true;
                    }
                } else if grid_resp.dragged_by(egui::PointerButton::Primary) {
                    if state.tool == PianoTool::Paint && state.drag.is_none() {
                        let s0 = snap(step_f).clamp(0.0, pat_len as f32 - state.snap_steps);
                        let exists = notes
                            .iter()
                            .any(|n| n.pitch == pitch && (n.start_step - s0).abs() < 0.05);
                        if !exists {
                            next_alloc_id += 1;
                            notes.push(NoteEvent {
                                id: next_alloc_id,
                                pitch,
                                start_step: s0,
                                duration_steps: state.default_dur_steps,
                                velocity: 0.82,
                                pan: 0.0,
                                slide: state.draw_slide,
                            });
                            *sync_needed = true;
                        }
                    } else if let Some(act) = state.drag {
                        match act {
                            DragAction::Move {
                                note_id,
                                grab_offset_steps,
                            } => {
                                if let Some(n) = notes.iter_mut().find(|n| n.id == note_id) {
                                    let new_s = snap_round(step_f - grab_offset_steps)
                                        .clamp(0.0, (pat_len as f32 - n.duration_steps).max(0.0));
                                    if n.pitch != pitch {
                                        if let Some(prev) = state.auditioned_key {
                                            audio.send(AudioCommand::PreviewNoteOff { note: prev });
                                        }
                                        audio.send(AudioCommand::PreviewChannelNoteOn {
                                            channel_id: ch_id.clone(),
                                            note: pitch,
                                            velocity: n.velocity,
                                        });
                                        state.auditioned_key = Some(pitch);
                                    }
                                    n.start_step = new_s;
                                    n.pitch = pitch;
                                    *sync_needed = true;
                                }
                            }
                            DragAction::Resize {
                                note_id,
                                orig_start,
                            } => {
                                if let Some(n) = notes.iter_mut().find(|n| n.id == note_id) {
                                    let end_s =
                                        snap_round(step_f).max(orig_start + state.snap_steps);
                                    n.duration_steps = (end_s - orig_start)
                                        .clamp(state.snap_steps, pat_len as f32 - orig_start);
                                    state.default_dur_steps = n.duration_steps;
                                    *sync_needed = true;
                                }
                            }
                            DragAction::MoveSelection { .. } | DragAction::Box { .. } => {}
                            DragAction::Create {
                                note_id,
                                anchor_step,
                            } => {
                                if let Some(n) = notes.iter_mut().find(|n| n.id == note_id) {
                                    let end_s = snap_round(step_f);
                                    if end_s > anchor_step + state.snap_steps {
                                        n.duration_steps =
                                            (end_s - anchor_step).min(pat_len as f32 - anchor_step);
                                        state.default_dur_steps = n.duration_steps;
                                    }
                                    n.pitch = pitch;
                                    *sync_needed = true;
                                }
                            }
                        }
                    }
                }
            }

            if ui.input(|i| i.pointer.primary_released()) && state.drag.take().is_some() {
                if let Some(prev) = state.auditioned_key.take() {
                    audio.send(AudioCommand::PreviewNoteOff { note: prev });
                }
            }

            if ui.is_rect_visible(grid_area) {
                let p = ui.painter();
                for n in notes.iter() {
                    if n.pitch < min_midi || n.pitch > max_midi {
                        continue;
                    }
                    let row = (max_midi - n.pitch) as f32;
                    let r = Rect::from_min_max(
                        Pos2::new(
                            grid_area.left() + n.start_step * state.step_px,
                            grid_area.top() + row * state.row_h + 1.0,
                        ),
                        Pos2::new(
                            grid_area.left() + (n.start_step + n.duration_steps) * state.step_px
                                - 1.0,
                            grid_area.top() + (row + 1.0) * state.row_h - 1.0,
                        ),
                    );
                    let note_fill = Color32::from_rgb(
                        ((115.0 + ch_color.r() as f32 * 0.3) as u8).min(240),
                        212,
                        125,
                    );
                    let selected = state.selected.contains(&n.id);
                    // como en FL, las notas seleccionadas se ven en rojo
                    p.rect_filled(
                        r,
                        CornerRadius::same(2),
                        if selected {
                            Color32::from_rgb(235, 110, 100)
                        } else {
                            note_fill
                        },
                    );
                    p.rect_stroke(
                        r,
                        CornerRadius::same(2),
                        Stroke::new(1.0_f32, Color32::from_rgb(28, 70, 32)),
                        egui::StrokeKind::Inside,
                    );
                    if n.slide {
                        // triángulo de nota deslizante
                        let tip = Pos2::new(r.right() - 3.0, r.top() + 2.0);
                        p.add(egui::Shape::convex_polygon(
                            vec![
                                Pos2::new(tip.x - 9.0, r.bottom() - 2.0),
                                tip,
                                Pos2::new(tip.x, r.bottom() - 2.0),
                            ],
                            Color32::from_rgb(40, 40, 48),
                            Stroke::NONE,
                        ));
                    }
                    if let Some(curve) = bend_curves.get(&n.id) {
                        // curva de bend grabada (MPE): una fila por semitono, hasta el borde de la nota
                        let line: Vec<Pos2> = curve
                            .iter()
                            .map(|&(t, semitones)| {
                                let y = (r.center().y - semitones * state.row_h)
                                    .clamp(grid_area.top(), grid_area.bottom());
                                Pos2::new(r.left() + t * state.step_px, y)
                            })
                            .collect();
                        p.add(egui::Shape::line(line, Stroke::new(1.5_f32, Color32::from_rgb(30, 60, 160))));
                    }
                    if r.width() > 24.0 {
                        p.text(
                            Pos2::new(r.left() + 3.0, r.center().y),
                            egui::Align2::LEFT_CENTER,
                            midi_note_name(n.pitch),
                            egui::FontId::proportional(9.5),
                            Color32::from_rgb(18, 34, 18),
                        );
                    }
                }

                if let Some(ps) = play_step {
                    let px = grid_area.left() + ps * state.step_px;
                    p.line_segment(
                        [
                            Pos2::new(px, grid_area.top()),
                            Pos2::new(px, grid_area.bottom()),
                        ],
                        Stroke::new(2.0_f32, FL_ORANGE),
                    );
                }
            }
        });

        // Carril inferior de control (Velocidad o Panoramización)
        ui.horizontal(|ui| {
            let (lbl_r, lbl_resp) =
                ui.allocate_exact_size(Vec2::new(key_w, vel_lane_h), Sense::click());
            if lbl_resp.clicked() {
                state.lane_mode = match state.lane_mode {
                    ControlLaneMode::Velocity => ControlLaneMode::Pan,
                    ControlLaneMode::Pan => ControlLaneMode::Velocity,
                };
            }
            ui.painter()
                .rect_filled(lbl_r, CornerRadius::same(2), BG_PANEL_DARK);
            ui.painter().text(
                lbl_r.center(),
                egui::Align2::CENTER_CENTER,
                match state.lane_mode {
                    ControlLaneMode::Velocity => "Velocidad\n(clic: Pan)",
                    ControlLaneMode::Pan => "Pan\n(clic: Vel)",
                },
                egui::FontId::proportional(9.5),
                TEXT_DIM,
            );

            let (vel_r, vel_resp) = ui.allocate_exact_size(
                Vec2::new(ui.available_width().max(200.0), vel_lane_h),
                Sense::click_and_drag(),
            );
            if ui.is_rect_visible(vel_r) {
                let p = ui.painter();
                p.rect_filled(vel_r, CornerRadius::same(2), BG_WELL);
                p.rect_stroke(
                    vel_r,
                    CornerRadius::same(2),
                    Stroke::new(1.0_f32, BORDER_DARK),
                    egui::StrokeKind::Inside,
                );

                if (vel_resp.dragged() || vel_resp.clicked())
                    && vel_resp.interact_pointer_pos().is_some()
                {
                    let pos = vel_resp.interact_pointer_pos().unwrap();
                    let target_step = ((pos.x - vel_r.left()) / state.step_px).max(0.0);
                    let norm = (1.0 - (pos.y - vel_r.top()) / vel_r.height()).clamp(0.0, 1.0);
                    let mut best_idx: Option<usize> = None;
                    let mut best_dist = 1.5_f32;
                    for (i, n) in notes.iter().enumerate() {
                        let d = (n.start_step - target_step).abs();
                        if d < best_dist {
                            best_dist = d;
                            best_idx = Some(i);
                        }
                    }
                    if let Some(i) = best_idx {
                        match state.lane_mode {
                            ControlLaneMode::Velocity => {
                                let v = norm.clamp(0.08, 1.0);
                                notes[i].velocity = v;
                                *hint = format!("Velocidad de nota: {:.0}%", v * 100.0);
                            }
                            ControlLaneMode::Pan => {
                                let pan = norm * 2.0 - 1.0;
                                notes[i].pan = pan;
                                *hint = format!("Panoramización de nota: {:+.2}", pan);
                            }
                        }
                        *sync_needed = true;
                    }
                }

                for n in notes.iter() {
                    let x = vel_r.left() + n.start_step * state.step_px + 3.0;
                    if x > vel_r.right() {
                        continue;
                    }
                    match state.lane_mode {
                        ControlLaneMode::Velocity => {
                            let y = vel_r.bottom() - n.velocity * (vel_r.height() - 6.0) - 2.0;
                            p.line_segment(
                                [Pos2::new(x, vel_r.bottom() - 1.0), Pos2::new(x, y)],
                                Stroke::new(2.0_f32, FL_GREEN),
                            );
                            p.circle_filled(Pos2::new(x, y), 3.5, FL_ORANGE);
                        }
                        ControlLaneMode::Pan => {
                            let mid = vel_r.center().y;
                            let y = mid - n.pan * (vel_r.height() * 0.42);
                            p.line_segment(
                                [Pos2::new(x, mid), Pos2::new(x, y)],
                                Stroke::new(2.0_f32, FL_ORANGE),
                            );
                            p.circle_filled(Pos2::new(x, y), 3.5, FL_GREEN);
                        }
                    }
                }
            }
        });

        project.next_id = next_alloc_id;
    });
    if close {
        windows.piano_roll = false;
    }
}

fn note_rect(n: &NoteEvent, grid: Rect, step_px: f32, row_h: f32, max_midi: i32) -> Rect {
    let row = (max_midi - n.pitch) as f32;
    Rect::from_min_size(
        Pos2::new(
            grid.left() + n.start_step * step_px,
            grid.top() + row * row_h,
        ),
        Vec2::new(n.duration_steps * step_px, row_h),
    )
}

/// Ctrl+A/C/X/V/B, Supr y flechas sobre la selección
#[allow(clippy::too_many_arguments)]
fn edit_keys(
    ui: &egui::Ui,
    state: &mut PianoRollUiState,
    notes: &mut Vec<NoteEvent>,
    hover_step: Option<f32>,
    pat_len: f32,
    next_id: &mut u64,
    range: (i32, i32),
    hint: &mut String,
) -> bool {
    use egui::{Event, Key};
    let events = ui.input(|i| i.events.clone());
    let mut changed = false;
    for event in events {
        match event {
            Event::Copy | Event::Cut if !state.selected.is_empty() => {
                state.clipboard = copy_notes(notes, &state.selected);
                ui.ctx().copy_text(CLIPBOARD_MARK.into());
                *hint = format!("{} notas copiadas", state.clipboard.len());
                if matches!(event, Event::Cut) {
                    notes.retain(|n| !state.selected.contains(&n.id));
                    state.selected.clear();
                    changed = true;
                }
            }
            Event::Paste(_) if !state.clipboard.is_empty() => {
                let first = state
                    .clipboard
                    .iter()
                    .map(|n| n.start_step)
                    .fold(f32::MAX, f32::min);
                state.selected = paste_notes(
                    notes,
                    &state.clipboard,
                    hover_step.unwrap_or(first),
                    pat_len,
                    next_id,
                );
                state.tool = PianoTool::Select;
                changed = true;
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => match key {
                Key::A if modifiers.command => {
                    state.selected = notes.iter().map(|n| n.id).collect();
                    state.tool = PianoTool::Select;
                }
                Key::B if modifiers.command && !state.selected.is_empty() => {
                    let copies = copy_notes(notes, &state.selected);
                    let end = copies
                        .iter()
                        .map(|n| n.start_step + n.duration_steps)
                        .fold(0.0, f32::max);
                    state.selected = paste_notes(notes, &copies, end.ceil(), pat_len, next_id);
                    changed = true;
                }
                Key::D if modifiers.command => {
                    state.selected.clear();
                }
                Key::V if modifiers.alt => {
                    state.ghost_notes = !state.ghost_notes;
                }
                Key::P | Key::B | Key::D | Key::E | Key::S | Key::F
                    if !modifiers.command
                        && !modifiers.alt
                        && !ui
                            .ctx()
                            .data(|d| d.get_temp::<bool>(egui::Id::new("typing_piano_enabled")))
                            .unwrap_or(false) =>
                {
                    match key {
                        Key::P => state.tool = PianoTool::Draw,
                        Key::B => state.tool = PianoTool::Paint,
                        Key::D => state.tool = PianoTool::Erase,
                        Key::E => state.tool = PianoTool::Select,
                        Key::S => state.draw_slide = !state.draw_slide,
                        Key::F => {
                            state.lane_mode = if state.lane_mode == ControlLaneMode::Velocity {
                                ControlLaneMode::Pan
                            } else {
                                ControlLaneMode::Velocity
                            }
                        }
                        _ => {}
                    }
                }
                Key::Delete | Key::Backspace if !state.selected.is_empty() => {
                    notes.retain(|n| !state.selected.contains(&n.id));
                    state.selected.clear();
                    changed = true;
                }
                Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight
                    if !state.selected.is_empty() =>
                {
                    let octave = if modifiers.command { 12 } else { 1 };
                    let (steps, pitch) = match key {
                        Key::ArrowUp => (0.0, octave),
                        Key::ArrowDown => (0.0, -octave),
                        Key::ArrowLeft => (-state.snap_steps, 0),
                        _ => (state.snap_steps, 0),
                    };
                    move_notes(notes, &state.selected, steps, pitch, pat_len, range);
                    changed = true;
                }
                _ => {}
            },
            _ => {}
        }
    }
    changed
}

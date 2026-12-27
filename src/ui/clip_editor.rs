//! Editor de un clip de audio de la Playlist: recorte sobre la onda, ganancia, fundidos y
//! operaciones rápidas. Lo no destructivo (recorte, ganancia, fundidos) solo cambia el clip.
use crate::model::{ClipKind, ProjectState, SampleBuffer};
use crate::ui::theme::{BG_WELL, BORDER_DARK, FL_GREEN, FL_ORANGE, TEXT_DIM};
use crate::ui::winbar::WinBarExt;
use egui::{Color32, CornerRadius, Pos2, RichText, Sense, Stroke, Vec2};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq)]
enum Handle {
    Start,
    End,
}

/// Pico máximo (lineal) de las muestras entre dos posiciones en pasos
fn region_peak(buf: &SampleBuffer, from: f32, to: f32, steps_per_frame: f32) -> f32 {
    let a = ((from / steps_per_frame) as usize).min(buf.left.len());
    let b = ((to / steps_per_frame) as usize).clamp(a, buf.left.len());
    buf.left[a..b]
        .iter()
        .zip(&buf.right[a..b])
        .fold(0.0f32, |m, (l, r)| m.max(l.abs()).max(r.abs()))
}

/// Primer y último paso con sonido por encima del ruido de fondo
fn audible_range(buf: &SampleBuffer, steps_per_frame: f32) -> Option<(f32, f32)> {
    let loud = |i: usize| buf.left[i].abs().max(buf.right[i].abs()) > 0.004;
    let first = (0..buf.left.len()).find(|&i| loud(i))?;
    let last = (0..buf.left.len()).rev().find(|&i| loud(i))?;
    Some((first as f32 * steps_per_frame, (last + 1) as f32 * steps_per_frame))
}

pub fn draw_clip_editor(
    ctx: &egui::Context,
    project: &mut ProjectState,
    open: &mut Option<u64>,
    hint: &mut String,
    sync_needed: &mut bool,
) {
    let Some(id) = *open else { return };
    let Some(index) = project.playlist_clips.iter().position(|c| c.id == id) else {
        *open = None;
        return;
    };
    let ClipKind::Audio { sample_id, .. } = &project.playlist_clips[index].kind else {
        *open = None;
        return;
    };
    let sample_id = sample_id.clone();
    let Some(buf) = project.samples.get(&sample_id).cloned() else {
        *open = None;
        return;
    };
    let bpm = project.bpm.max(30.0);
    let steps_per_frame = bpm / 15.0 / buf.sample_rate.max(1) as f32;
    let total = (buf.left.len() as f32 * steps_per_frame).max(0.5);
    let seconds_per_step = 15.0 / bpm;
    let mut reverse = false;
    let mut window_open = true;

    let mut wb_close = false;
    egui::Window::new(RichText::new(format!("Editor de audio — {}", buf.name)).strong().size(12.0))
        .id(egui::Id::new("fl_win_clip_editor"))
        .open(&mut window_open)
        .resizable(false)
        .default_pos(Pos2::new(300.0, 200.0))
        .fl_bar(ctx, "fl_win_clip_editor").show(ctx, |ui| {
        let wb = crate::ui::winbar::bar_ex(ui, "fl_win_clip_editor", &format!("Editor de audio — {}", buf.name), false);
        if wb.close { wb_close = true; }
        if wb.minimized { return; }
            let clip = &mut project.playlist_clips[index];
            let (rect, response) = ui.allocate_exact_size(Vec2::new(620.0, 150.0), Sense::click_and_drag());
            let x_of = |s: f32| rect.left() + (s / total).clamp(0.0, 1.0) * rect.width();
            let (from_x, to_x) = (x_of(clip.offset_steps), x_of(clip.offset_steps + clip.length_steps));

            // Arrastrar los bordes de la zona activa
            let handle_id = egui::Id::new("clip_editor_handle");
            if response.drag_started() {
                let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or_default();
                let handle = if (origin.x - from_x).abs() <= 9.0 {
                    Some(Handle::Start)
                } else if (origin.x - to_x).abs() <= 9.0 {
                    Some(Handle::End)
                } else {
                    None
                };
                ui.ctx().data_mut(|d| d.insert_temp(handle_id, handle));
            }
            if response.dragged() {
                let handle = ui.ctx().data(|d| d.get_temp::<Option<Handle>>(handle_id)).flatten();
                if let (Some(handle), Some(pos)) = (handle, response.interact_pointer_pos()) {
                    let s = ((pos.x - rect.left()) / rect.width() * total).clamp(0.0, total);
                    match handle {
                        Handle::Start => {
                            let end = clip.offset_steps + clip.length_steps;
                            // no antes del inicio de la Playlist ni cruzando el final
                            let new_offset = s.clamp((clip.offset_steps - clip.start_step).max(0.0), end - 0.25);
                            let delta = new_offset - clip.offset_steps;
                            clip.start_step += delta;
                            clip.length_steps -= delta;
                            clip.offset_steps = new_offset;
                        }
                        Handle::End => {
                            clip.length_steps = (s - clip.offset_steps).clamp(0.25, total - clip.offset_steps);
                        }
                    }
                    *sync_needed = true;
                }
            }

            // Onda completa, con lo recortado atenuado
            let zoom_id = egui::Id::new("clip_editor_zoom");
            let mut zoom = ui.ctx().data(|d| d.get_temp::<bool>(zoom_id)).unwrap_or(false);
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, CornerRadius::same(3), BG_WELL);
            let middle = rect.center().y;
            let half = rect.height() * 0.46;
            // vista: con "Ampliar onda" la parte más fuerte llena la altura (solo cambia el dibujo)
            let scale = if zoom {
                let top = region_peak(&buf, 0.0, total, steps_per_frame);
                if top > 1e-4 { (0.98 / top).min(200.0) } else { 1.0 }
            } else {
                1.0
            };
            let per_px = buf.left.len() as f32 / rect.width();
            let stride = ((per_px / 48.0) as usize).max(1);
            for x in 0..rect.width() as usize {
                let a = (x as f32 * per_px) as usize;
                let b = (((x + 1) as f32 * per_px) as usize).min(buf.left.len());
                if a >= b {
                    break;
                }
                let amp = (a..b).step_by(stride).fold(0.0f32, |m, i| m.max(buf.left[i].abs())).max(0.0) * scale.min(1.0);
                let px = rect.left() + x as f32;
                let active = px >= from_x && px <= to_x;
                painter.line_segment(
                    [Pos2::new(px, middle - amp * half), Pos2::new(px, middle + amp * half + 0.5)],
                    Stroke::new(1.0_f32, if active { FL_GREEN } else { Color32::from_gray(70) }),
                );
            }
            for x in [from_x, to_x] {
                painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(2.0_f32, FL_ORANGE));
            }
            painter.rect_stroke(rect, CornerRadius::same(3), Stroke::new(1.0_f32, BORDER_DARK), egui::StrokeKind::Inside);
            if response.hovered() {
                *hint = "Arrastra las líneas naranjas para recortar el principio o el final del clip".into();
            }
            if ui.checkbox(&mut zoom, "Ampliar onda (solo para verla mejor)").changed() {
                ui.ctx().data_mut(|d| d.insert_temp(zoom_id, zoom));
            }
            ui.label(
                RichText::new(format!(
                    "Clip: {:.2} s de {:.2} s grabados (empieza en el segundo {:.2})",
                    clip.length_steps * seconds_per_step,
                    total * seconds_per_step,
                    clip.offset_steps * seconds_per_step
                ))
                .size(10.5)
                .color(TEXT_DIM),
            );

            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Ganancia:");
                *sync_needed |= ui
                    .add(egui::DragValue::new(&mut clip.gain_db).range(-36.0..=24.0).speed(0.1).suffix(" dB").max_decimals(1))
                    .on_hover_text("Doble clic para escribir un valor")
                    .changed();
                if ui.button("Normalizar").on_hover_text("Sube o baja el clip hasta que su pico llegue a -0,3 dB").clicked() {
                    let peak = region_peak(&buf, clip.offset_steps, clip.offset_steps + clip.length_steps, steps_per_frame);
                    if peak > 1e-5 {
                        clip.gain_db = (-0.3 - 20.0 * peak.log10()).clamp(-36.0, 24.0);
                        *sync_needed = true;
                    }
                }
                if ui.button("0 dB").clicked() {
                    clip.gain_db = 0.0;
                    *sync_needed = true;
                }
            });
            ui.horizontal(|ui| {
                ui.label("Fundido de entrada:");
                *sync_needed |= ui
                    .add(egui::DragValue::new(&mut clip.fade_in).range(0.0..=clip.length_steps).speed(0.1).suffix(" pasos").max_decimals(1))
                    .changed();
                ui.label("de salida:");
                *sync_needed |= ui
                    .add(egui::DragValue::new(&mut clip.fade_out).range(0.0..=clip.length_steps).speed(0.1).suffix(" pasos").max_decimals(1))
                    .changed();
            });
            ui.horizontal(|ui| {
                if ui.button("Recortar silencios").on_hover_text("Deja solo la parte con sonido").clicked() {
                    match audible_range(&buf, steps_per_frame) {
                        Some((first, last)) => {
                            let shift = first - clip.offset_steps;
                            clip.start_step = (clip.start_step + shift).max(0.0);
                            clip.offset_steps = first;
                            clip.length_steps = (last - first).max(0.25);
                            *sync_needed = true;
                        }
                        None => *hint = "El clip no tiene sonido por encima del ruido de fondo".into(),
                    }
                }
                if ui.button("Quitar recorte").on_hover_text("Vuelve a mostrar toda la grabación").clicked() {
                    clip.start_step = (clip.start_step - clip.offset_steps).max(0.0);
                    clip.offset_steps = 0.0;
                    clip.length_steps = total;
                    *sync_needed = true;
                }
                if ui.button("Invertir").on_hover_text("Reproduce el audio al revés").clicked() {
                    reverse = true;
                }
                if ui.selectable_label(clip.muted, "Silenciar").clicked() {
                    clip.muted = !clip.muted;
                    *sync_needed = true;
                }
            });
        });
    if wb_close { window_open = false; }

    if reverse {
        let clip = &mut project.playlist_clips[index];
        let edited = crate::formats::edit_audio(&buf, crate::formats::AudioEdit::Reverse);
        // la zona recortada se refleja para seguir sobre el mismo sonido
        clip.offset_steps = (total - clip.offset_steps - clip.length_steps).max(0.0);
        let new_id = format!("smp_{}", project.next_id);
        project.next_id += 1;
        project.samples.insert(new_id.clone(), Arc::new(edited));
        if let ClipKind::Audio { sample_id, .. } = &mut project.playlist_clips[index].kind {
            *sample_id = new_id;
        }
        *hint = "Audio invertido (Ctrl+Z lo deshace)".into();
        *sync_needed = true;
    }
    if !window_open {
        *open = None;
    }
}

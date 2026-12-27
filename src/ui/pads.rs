//! Pads de percusión: 16 pads que disparan los primeros 16 canales, como un FPC sencillo.
use crate::audio::{AudioCommand, AudioEngineHandle};
use crate::model::{ProjectState, StepData};
use crate::ui::theme::{rgb, BG_WELL, BORDER_DARK, TEXT_DIM, TEXT_MAIN};
use crate::ui::winbar::WinBarExt;
use egui::{Color32, CornerRadius, RichText, Sense, Stroke, Vec2};

pub fn draw_pads(
    ctx: &egui::Context,
    project: &mut ProjectState,
    audio: &AudioEngineHandle,
    open: &mut bool,
    recording: bool,
    hint: &mut String,
    sync_needed: &mut bool,
) {
    let mut wb_close = false;
    egui::Window::new(RichText::new("Pads de batería").strong().size(12.0))
        .id(egui::Id::new("fl_win_pads"))
        .open(open)
        .resizable(false)
        .default_pos(egui::pos2(480.0, 180.0))
        .fl_bar(ctx, "fl_win_pads").show(ctx, |ui| {
        let wb = crate::ui::winbar::bar_ex(ui, "fl_win_pads", &"Pads de batería", false);
        if wb.close { wb_close = true; }
        if wb.minimized { return; }
            let playing = audio.telemetry.is_playing.load(std::sync::atomic::Ordering::Relaxed);
            // numeración como en los controladores: el pad 1 abajo a la izquierda
            egui::Grid::new("pads_grid").spacing(Vec2::splat(6.0)).show(ui, |ui| {
                for row in (0..4).rev() {
                    for column in 0..4 {
                        let index = row * 4 + column;
                        let (rect, response) = ui.allocate_exact_size(Vec2::new(92.0, 70.0), Sense::click());
                        let channel = project.channels.get(index);
                        let pressed = response.is_pointer_button_down_on() && channel.is_some();
                        let base = channel.map_or(BG_WELL, |c| rgb(c.color).gamma_multiply(if pressed { 0.9 } else { 0.4 }));
                        let p = ui.painter();
                        p.rect_filled(rect, CornerRadius::same(6), base);
                        p.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.5_f32, channel.map_or(BORDER_DARK, |c| rgb(c.color))), egui::StrokeKind::Inside);
                        p.text(rect.left_top() + Vec2::new(6.0, 4.0), egui::Align2::LEFT_TOP, format!("{}", index + 1), egui::FontId::proportional(9.0), TEXT_DIM);
                        let name = channel.map_or("vacío", |c| c.name.as_str());
                        p.with_clip_rect(rect).text(rect.center(), egui::Align2::CENTER_CENTER, name, egui::FontId::proportional(10.5), if pressed { Color32::BLACK } else { TEXT_MAIN });
                        // suena al pulsar, no al soltar
                        let hit = response.contains_pointer() && ui.input(|i| i.pointer.primary_pressed());
                        if let (true, Some(id)) = (hit, channel.map(|c| c.id.clone())) {
                            audio.send(AudioCommand::PreviewChannelNoteOn { channel_id: id.clone(), note: 60, velocity: 0.9 });
                            project.selected_channel_id = id.clone();
                            // sin note-off un sintetizador se quedaría sonando para siempre
                            let tx = audio.tx.clone();
                            std::thread::spawn(move || {
                                std::thread::sleep(std::time::Duration::from_millis(260));
                                let _ = tx.send(AudioCommand::PreviewNoteOff { note: 60 });
                            });
                            if recording && playing && record_step(project, &id, audio.telemetry.playhead_step()) {
                                *sync_needed = true;
                                *hint = "Golpe grabado en el patrón".into();
                            }
                        }
                    }
                    ui.end_row();
                }
            });
            ui.label(RichText::new("Con REC activado y el patrón sonando, cada golpe se graba en su canal.").size(10.0).color(TEXT_DIM));
        });
    if wb_close { *open = false; }
}

/// Graba el golpe en el paso más cercano (como paso o como nota, según use el canal)
pub fn record_step(project: &mut ProjectState, channel_id: &str, playhead: f32) -> bool {
    let id = project.alloc_id();
    let Some(pattern) = project.active_pattern_mut() else { return false };
    let step = (playhead.round() as usize) % pattern.length_steps.max(1);
    let Some(data) = pattern.channels.get_mut(channel_id) else { return false };
    if data.notes.is_empty() {
        data.ensure_len(step + 1);
        data.steps[step] = StepData { active: true, ..StepData::default() };
    } else {
        data.notes.push(crate::model::NoteEvent {
            id, pitch: 60, start_step: step as f32, duration_steps: 1.0, velocity: 0.85, pan: 0.0, slide: false,
        });
    }
    true
}

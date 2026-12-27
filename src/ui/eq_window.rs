//! Ventana del EQ paramétrico: curva de respuesta con nodos arrastrables, al estilo del de FL.
use crate::eq::{EqBand, MAX_GAIN_DB, coefficients, magnitude_db};
use crate::model::{EffectType, ProjectState};
use crate::ui::theme::{BG_WELL, BORDER_DARK, TEXT_DIM, TEXT_MAIN};
use crate::ui::winbar::WinBarExt;
use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Vec2};

const BAND_COLORS: [[u8; 3]; 7] = [
    [176, 122, 224],
    [226, 100, 170],
    [228, 130, 84],
    [222, 206, 96],
    [128, 206, 104],
    [96, 204, 182],
    [104, 156, 230],
];
const LOW_HZ: f32 = 20.0;
const HIGH_HZ: f32 = 20000.0;
/// Frecuencia de muestreo usada para dibujar (la forma audible apenas cambia entre 44,1 y 48 kHz)
const DRAW_SR: f32 = 48000.0;

fn x_of(r: Rect, hz: f32) -> f32 {
    r.left() + (hz / LOW_HZ).ln() / (HIGH_HZ / LOW_HZ).ln() * r.width()
}

fn hz_at(r: Rect, x: f32) -> f32 {
    LOW_HZ * (HIGH_HZ / LOW_HZ).powf(((x - r.left()) / r.width()).clamp(0.0, 1.0))
}

fn y_of(r: Rect, db: f32) -> f32 {
    r.center().y - db / MAX_GAIN_DB * r.height() * 0.5
}

fn db_at(r: Rect, y: f32) -> f32 {
    ((r.center().y - y) / (r.height() * 0.5) * MAX_GAIN_DB).clamp(-MAX_GAIN_DB, MAX_GAIN_DB)
}

fn node_pos(r: Rect, band: &EqBand) -> Pos2 {
    Pos2::new(x_of(r, band.freq), y_of(r, band.gain_db))
}

#[allow(clippy::too_many_arguments)]
pub fn draw_eq_window(
    ctx: &egui::Context,
    project: &mut ProjectState,
    open_fx: &mut Option<u64>,
    dragging: &mut Option<usize>,
    audio: &crate::audio::AudioEngineHandle,
    hint: &mut String,
    sync_needed: &mut bool,
) {
    let Some(fx_id) = *open_fx else { return };
    if let Some(i) = project
        .mixer_tracks
        .iter()
        .position(|t| t.effects.iter().any(|f| f.id == fx_id))
    {
        audio
            .telemetry
            .analyzer_track
            .store(i as u32, std::sync::atomic::Ordering::Relaxed);
    }
    let sample_rate = audio.sample_rate;
    let spectrum = crate::eq::spectrum_db(&audio.telemetry.analyzer.lock());
    let found = project
        .mixer_tracks
        .iter_mut()
        .enumerate()
        .find_map(|(track_index, t)| {
            let name = t.name.clone();
            t.effects
                .iter_mut()
                .find(|f| f.id == fx_id && f.effect_type == EffectType::ParamEq)
                .map(|f| (track_index, name, f))
        });
    let Some((track_index, track_name, fx)) = found else {
        *open_fx = None;
        return;
    };

    let mut open = true;
    let selected_id = egui::Id::new(("eq_selected_band", fx_id));
    let mut selected = ctx
        .data(|d| d.get_temp::<usize>(selected_id))
        .unwrap_or(0)
        .min(fx.bands.len().saturating_sub(1));
    let mut wb_close = false;
    egui::Window::new(RichText::new(format!("EQ Paramétrico — {track_name}")).strong().size(12.0))
        .id(egui::Id::new("fl_win_eq"))
        .open(&mut open)
        .resizable(false)
        .collapsible(false)
        .default_pos(Pos2::new(360.0, 150.0))
        .fl_bar(ctx, "fl_win_eq").show(ctx, |ui| {
        let wb = crate::ui::winbar::bar_ex(ui, "fl_win_eq", &format!("EQ Paramétrico — {track_name}"), false);
        if wb.close { wb_close = true; }
        if wb.minimized { return; }
            let (area, response) = ui.allocate_exact_size(Vec2::new(620.0, 270.0), Sense::click_and_drag());
            let graph = area.shrink2(Vec2::new(4.0, 4.0));
            let pointer = response.interact_pointer_pos().or_else(|| response.hover_pos());
            let near = pointer.and_then(|p| {
                fx.bands
                    .iter()
                    .enumerate()
                    .map(|(i, b)| (i, node_pos(graph, b).distance(p)))
                    .filter(|(_, d)| *d <= 14.0)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(i, _)| i)
            });

            if response.clicked() || response.drag_started_by(egui::PointerButton::Primary) {if let Some(i)=near {selected=i;}}
            if response.drag_started_by(egui::PointerButton::Primary) {
                // se mide desde donde se pulsó, no desde donde ya se ha movido el ratón
                let origin = ui.input(|i| i.pointer.press_origin());
                *dragging = origin.and_then(|p| {
                    fx.bands.iter().position(|b| node_pos(graph, b).distance(p) <= 14.0)
                });
            }
            if !ui.input(|i| i.pointer.primary_down()) {
                *dragging = None;
            }
            if let (Some(i), Some(p)) = (*dragging, pointer) {
                if let Some(band) = fx.bands.get_mut(i) {
                    band.freq = hz_at(graph, p.x);
                    band.gain_db = db_at(graph, p.y);
                    *sync_needed = true;
                }
            }
            if let Some(i) = dragging.or(near) {
                let scroll = ui.input(|i| i.raw_scroll_delta.y);
                let band = &mut fx.bands[i];
                if scroll != 0.0 {
                    band.q = (band.q * if scroll > 0.0 { 1.15 } else { 1.0 / 1.15 }).clamp(0.1, 18.0);
                    *sync_needed = true;
                }
                if response.secondary_clicked() {
                    band.kind = band.kind.next();
                    *sync_needed = true;
                }
                if response.double_clicked() {
                    band.gain_db = 0.0;
                    *sync_needed = true;
                }
                *hint = format!(
                    "Banda {}: {} | {:.0} Hz | {:+.1} dB | Q {:.2}",
                    i + 1,
                    band.kind.label(),
                    band.freq,
                    band.gain_db,
                    band.q
                );
            }

            let p = ui.painter_at(area);
            p.rect_filled(area, CornerRadius::same(3), BG_WELL);
            let grid = Stroke::new(1.0_f32, Color32::from_rgb(52, 66, 76));
            for (hz, label) in [
                (20.0, "20"), (50.0, "50"), (100.0, "100"), (200.0, "200"), (500.0, "500"),
                (1000.0, "1k"), (2000.0, "2k"), (5000.0, "5k"), (10000.0, "10k"),
            ] {
                let x = x_of(graph, hz);
                p.line_segment([Pos2::new(x, graph.top()), Pos2::new(x, graph.bottom())], grid);
                p.text(Pos2::new(x + 3.0, graph.bottom() - 2.0), egui::Align2::LEFT_BOTTOM, label,
                    egui::FontId::proportional(9.0), TEXT_DIM);
            }
            for db in [-12.0, -6.0, 0.0, 6.0, 12.0] {
                let y = y_of(graph, db);
                p.line_segment([Pos2::new(graph.left(), y), Pos2::new(graph.right(), y)], grid);
                p.text(Pos2::new(graph.right() - 3.0, y - 1.0), egui::Align2::RIGHT_BOTTOM,
                    format!("{db:+.0}"), egui::FontId::proportional(9.0), TEXT_DIM);
            }

            // espectro en vivo detrás de la curva: de -78 dB (abajo) a 0 dB (arriba)
            let bin_hz = sample_rate / crate::eq::SPECTRUM_SIZE as f32;
            let columns = (graph.width() / 3.0) as usize;
            for i in 0..columns {
                let x = graph.left() + i as f32 * 3.0;
                let low = ((hz_at(graph, x) / bin_hz) as usize).clamp(1, spectrum.len() - 1);
                let high = ((hz_at(graph, x + 3.0) / bin_hz).ceil() as usize).clamp(low + 1, spectrum.len());
                let db = spectrum[low..high].iter().copied().fold(-120.0f32, f32::max);
                let height = ((db + 78.0) / 78.0).clamp(0.0, 1.0) * graph.height();
                if height > 0.5 {
                    p.rect_filled(
                        Rect::from_min_max(Pos2::new(x, graph.bottom() - height), Pos2::new(x + 2.0, graph.bottom())),
                        CornerRadius::ZERO,
                        Color32::from_rgba_unmultiplied(96, 180, 200, 55),
                    );
                }
            }

            let curve = |bands: &[EqBand]| -> Vec<Pos2> {
                (0..=300)
                    .map(|i| {
                        let x = graph.left() + graph.width() * i as f32 / 300.0;
                        let db = magnitude_db(bands, hz_at(graph, x), DRAW_SR);
                        Pos2::new(x, y_of(graph, db.clamp(-MAX_GAIN_DB, MAX_GAIN_DB)))
                    })
                    .collect()
            };
            for (i, band) in fx.bands.iter().enumerate() {
                if coefficients(band, DRAW_SR)[1] != 0.0 {
                    let [r, g, b] = BAND_COLORS[i % 7];
                    p.add(egui::Shape::line(
                        curve(std::slice::from_ref(band)),
                        Stroke::new(1.0_f32, Color32::from_rgb(r, g, b).gamma_multiply(0.5)),
                    ));
                }
            }
            p.add(egui::Shape::line(curve(&fx.bands), Stroke::new(2.0_f32, Color32::from_rgb(225, 232, 238))));
            for (i, band) in fx.bands.iter().enumerate() {
                let [r, g, b] = BAND_COLORS[i % 7];
                let color = Color32::from_rgb(r, g, b);
                let at = node_pos(graph, band);
                let active = dragging.or(near) == Some(i);
                p.circle_filled(at, if active { 11.0 } else { 9.0 }, color.gamma_multiply(0.35));
                p.circle_stroke(at, if active { 11.0 } else { 9.0 }, Stroke::new(1.5_f32, color));
                p.text(at, egui::Align2::CENTER_CENTER, format!("{}", i + 1),
                    egui::FontId::proportional(10.0), TEXT_MAIN);
            }
            p.rect_stroke(area, CornerRadius::same(3), Stroke::new(1.0_f32, BORDER_DARK), egui::StrokeKind::Inside);

            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("eq_band_inspector").selected_text(format!("Banda {}",selected+1)).show_ui(ui,|ui| {
                    for i in 0..fx.bands.len() {ui.selectable_value(&mut selected,i,format!("Banda {}",i+1));}
                });
                if let Some(band)=fx.bands.get_mut(selected) {
                    for (parameter,value,suffix,speed) in [
                        (crate::eq::EqParameter::Frequency,&mut band.freq," Hz",10.0),
                        (crate::eq::EqParameter::Gain,&mut band.gain_db," dB",0.1),
                        (crate::eq::EqParameter::Q,&mut band.q," Q",0.05),
                    ] {
                        let (min,max)=parameter.range();
                        let response=ui.add(egui::DragValue::new(value).range(min..=max).speed(speed).suffix(suffix));
                        if response.changed() {*sync_needed=true;}
                        crate::ui::theme::control_menu(ui,&response,crate::model::AutoTarget::EqBand{track:track_index,fx_id,band:selected,parameter});
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Arrastrar: frecuencia y ganancia | Rueda: anchura (Q) | Clic derecho: tipo | Doble clic: 0 dB")
                        .size(10.0)
                        .color(TEXT_DIM),
                );
                if ui.button("Restablecer").clicked() {
                    fx.bands = crate::eq::default_bands();
                    *sync_needed = true;
                }
            });
        });
    if wb_close { open = false; }
    ctx.data_mut(|d| d.insert_temp(selected_id, selected));
    if !open {
        *open_fx = None;
    }
}

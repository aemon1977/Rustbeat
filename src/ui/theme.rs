use egui::{Color32, CornerRadius, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2};
use std::f32::consts::PI;

pub const BG_DESKTOP: Color32 = Color32::from_rgb(40, 52, 60);
pub const BG_TOOLBAR: Color32 = Color32::from_rgb(89, 98, 103);
pub const BG_PANEL: Color32 = Color32::from_rgb(67, 76, 81);
pub const BG_PANEL_DARK: Color32 = Color32::from_rgb(49, 60, 69);
pub const BG_WELL: Color32 = Color32::from_rgb(34, 43, 49);
pub const BG_HEADER: Color32 = Color32::from_rgb(80, 90, 96);
pub const BORDER_DARK: Color32 = Color32::from_rgb(28, 36, 42);
pub const BORDER_LIGHT: Color32 = Color32::from_rgb(112, 124, 132);

pub const TEXT_MAIN: Color32 = Color32::from_rgb(226, 232, 236);
pub const TEXT_DIM: Color32 = Color32::from_rgb(170, 182, 190);

pub const FL_ORANGE: Color32 = Color32::from_rgb(255, 140, 40);
pub const FL_GREEN: Color32 = Color32::from_rgb(94, 224, 112);
pub const FL_RED: Color32 = Color32::from_rgb(235, 82, 82);

pub const STEP_EVEN_OFF: Color32 = Color32::from_rgb(100, 108, 113);
pub const STEP_ODD_OFF: Color32 = Color32::from_rgb(116, 94, 96);
pub const STEP_ON: Color32 = Color32::from_rgb(248, 148, 60);
pub const STEP_ON_HIGH: Color32 = Color32::from_rgb(255, 214, 158);

pub fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// La fuente de egui no trae algunos iconos (↶ ✕ ⧉...): DejaVu del sistema como respaldo.
fn add_symbol_font(ctx: &egui::Context) {
    let Ok(bytes) = std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf") else {
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("simbolos".into(), egui::FontData::from_owned(bytes).into());
    for family in fonts.families.values_mut() {
        family.push("simbolos".into());
    }
    ctx.set_fonts(fonts);
}

pub fn apply_fl_theme(ctx: &egui::Context) {
    add_symbol_font(ctx);
    // sin esto, con Windows en tema claro egui parte del estilo claro y los campos salen blancos
    ctx.set_theme(egui::ThemePreference::Dark);
    let mut style = (*ctx.style()).clone();
    style.animation_time = 0.0;
    style.visuals.dark_mode = true;
    style.visuals.panel_fill = BG_PANEL;
    style.visuals.window_fill = BG_PANEL;
    style.visuals.window_stroke = Stroke::new(1.0_f32, BORDER_DARK);
    style.visuals.window_corner_radius = CornerRadius::same(4);
    style.visuals.extreme_bg_color = BG_WELL;
    style.visuals.faint_bg_color = BG_PANEL_DARK;
    style.visuals.widgets.noninteractive.bg_fill = BG_PANEL;
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_MAIN);
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_DARK);
    style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(53, 62, 74);
    style.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(53, 62, 74);
    style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(66, 78, 92);
    style.visuals.widgets.active.weak_bg_fill = Color32::from_rgb(80, 95, 112);
    style.visuals.widgets.noninteractive.weak_bg_fill = BG_PANEL;
    style.visuals.override_text_color = None;
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_MAIN);
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_DARK);
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(66, 78, 92);
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, FL_ORANGE);
    style.visuals.widgets.active.bg_fill = Color32::from_rgb(80, 95, 112);
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    style.visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(255, 140, 40, 120);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, FL_ORANGE);
    style.spacing.item_spacing = Vec2::new(5.0, 4.0);
    style.spacing.window_margin = egui::Margin::same(6);
    ctx.set_style(style);
}

/// FL-style rotary knob: vertical drag to adjust, Shift for fine control, double-click to reset.
pub fn fl_knob(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default_val: f32,
    size: f32,
    bipolar: bool,
    accent: Color32,
    hint: &mut String,
    hint_label: &str,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click_and_drag());
    automation_menu(ui, &response);
    let min = *range.start();
    let max = *range.end();
    let span = (max - min).max(1e-6);
    let mut changed = false;

    if let Some(new_value) = wheel_adjust(ui, &response, *value, min, max) {
        *value = new_value;
        changed = true;
    }
    if response.double_clicked() {
        *value = default_val;
        changed = true;
    } else if response.dragged() {
        let fine = ui.input(|i| i.modifiers.shift);
        let sens = if fine { 0.0018 } else { 0.0055 };
        let delta = -response.drag_delta().y * sens * span;
        let new_val = (*value + delta).clamp(min, max);
        if (new_val - *value).abs() > 1e-6 {
            *value = new_val;
            changed = true;
        }
    }

    let norm = ((*value - min) / span).clamp(0.0, 1.0);
    if response.hovered() || response.dragged() {
        *hint = format!("{hint_label}: {:.2}", *value);
    }

    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let center = rect.center();
        let r = size * 0.43;

        // Outer dark ring
        p.circle_filled(center, r, Color32::from_rgb(24, 28, 34));
        p.circle_stroke(center, r, Stroke::new(1.2_f32, BORDER_DARK));

        // Inner metallic cap
        p.circle_filled(center, r * 0.72, Color32::from_rgb(56, 65, 76));
        p.circle_stroke(center, r * 0.72, Stroke::new(1.0_f32, BORDER_LIGHT));

        // Arc track (-135 deg to +135 deg, where 0 is straight up)
        let start_a = -0.75 * PI - PI * 0.5;
        let end_a = 0.75 * PI - PI * 0.5;
        let cur_a = start_a + norm * (end_a - start_a);
        let arc_r = r * 0.9;

        draw_arc(
            p,
            center,
            arc_r,
            start_a,
            end_a,
            Stroke::new(2.0_f32, Color32::from_rgb(38, 44, 52)),
        );
        if bipolar {
            let mid_a = -PI * 0.5;
            let (a0, a1) = if cur_a >= mid_a {
                (mid_a, cur_a)
            } else {
                (cur_a, mid_a)
            };
            draw_arc(p, center, arc_r, a0, a1, Stroke::new(2.2_f32, accent));
        } else {
            draw_arc(
                p,
                center,
                arc_r,
                start_a,
                cur_a,
                Stroke::new(2.2_f32, accent),
            );
        }

        // Pointer needle
        let dir = Vec2::new(cur_a.cos(), cur_a.sin());
        p.line_segment(
            [center + dir * (r * 0.18), center + dir * (r * 0.68)],
            Stroke::new(2.0_f32, Color32::WHITE),
        );
    }

    changed
}

fn draw_arc(painter: &egui::Painter, center: Pos2, radius: f32, a0: f32, a1: f32, stroke: Stroke) {
    let steps = 18;
    if (a1 - a0).abs() < 0.01 {
        return;
    }
    let pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let a = a0 + (a1 - a0) * t;
            center + Vec2::new(a.cos(), a.sin()) * radius
        })
        .collect();
    painter.add(egui::Shape::line(pts, stroke));
}

pub fn fl_led_button(ui: &mut Ui, active: &mut bool, color: Color32, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(13.0, 13.0), Sense::click());
    if resp.clicked() {
        *active = !*active;
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let bg = Color32::from_rgb(20, 24, 29);
        p.rect_filled(rect, CornerRadius::same(3), bg);
        p.rect_stroke(
            rect,
            CornerRadius::same(3),
            Stroke::new(1.0_f32, BORDER_DARK),
            egui::StrokeKind::Inside,
        );
        let fill = if *active {
            color
        } else {
            Color32::from_rgb(52, 58, 66)
        };
        p.rect_filled(rect.shrink(2.5), CornerRadius::same(2), fill);
    }
    resp.on_hover_text(tooltip)
}

pub fn fl_vertical_fader(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default_val: f32,
    height: f32,
    accent: Color32,
) -> bool {
    let width = 26.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    automation_menu(ui, &resp);
    let min = *range.start();
    let max = *range.end();
    let span = (max - min).max(1e-6);
    let mut changed = false;

    let track_top = rect.top() + 10.0;
    let track_bot = rect.bottom() - 10.0;
    let track_h = (track_bot - track_top).max(1.0);

    if let Some(new_value) = wheel_adjust(ui, &resp, *value, min, max) {
        *value = new_value;
        changed = true;
    }
    if resp.double_clicked() {
        *value = default_val;
        changed = true;
    } else if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let norm = 1.0 - ((pos.y - track_top) / track_h).clamp(0.0, 1.0);
            let new_val = min + norm * span;
            if (new_val - *value).abs() > 1e-5 {
                *value = new_val;
                changed = true;
            }
        }
    }

    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let cx = rect.center().x;

        // Escala en dB (0 dB = ganancia 1.0): marcas y números a la izquierda, marcas finas a la derecha
        let ink = Color32::from_rgb(76, 86, 100);
        for (db, label) in [(2.0_f32, ""), (0.0, "0"), (-3.0, ""), (-6.0, "6"), (-9.0, ""), (-12.0, "12"), (-20.0, "20")] {
            let g = 10f32.powf(db / 20.0);
            if g < min || g > max {
                continue;
            }
            let ty = track_bot - ((g - min) / span) * track_h;
            let tw = if label.is_empty() { 5.0 } else { 8.0 };
            p.line_segment([Pos2::new(cx + 3.5, ty), Pos2::new(cx + tw, ty)], Stroke::new(1.0_f32, ink));
            if label.is_empty() {
                p.line_segment([Pos2::new(cx - tw, ty), Pos2::new(cx - 3.5, ty)], Stroke::new(1.0_f32, ink));
            } else {
                p.text(
                    Pos2::new(cx - 4.0, ty),
                    egui::Align2::RIGHT_CENTER,
                    label,
                    egui::FontId::proportional(7.5),
                    if db == 0.0 { TEXT_MAIN } else { TEXT_DIM },
                );
            }
        }

        // Groove
        let groove = Rect::from_min_max(
            Pos2::new(cx - 2.5, track_top),
            Pos2::new(cx + 2.5, track_bot),
        );
        p.rect_filled(groove, CornerRadius::same(2), BG_WELL);
        p.rect_stroke(
            groove,
            CornerRadius::same(2),
            Stroke::new(1.0_f32, BORDER_DARK),
            egui::StrokeKind::Inside,
        );

        let norm = ((*value - min) / span).clamp(0.0, 1.0);
        let cap_y = track_bot - norm * track_h;

        // Active fill under cap
        let active_groove =
            Rect::from_min_max(Pos2::new(cx - 1.5, cap_y), Pos2::new(cx + 1.5, track_bot));
        p.rect_filled(active_groove, CornerRadius::same(1), accent);

        // Metallic FL fader cap
        let cap = Rect::from_center_size(Pos2::new(cx, cap_y), Vec2::new(18.0, 12.0));
        p.rect_filled(cap, CornerRadius::same(2), Color32::from_rgb(78, 88, 102));
        p.rect_stroke(
            cap,
            CornerRadius::same(2),
            Stroke::new(
                1.0_f32,
                if resp.hovered() || resp.dragged() {
                    FL_ORANGE
                } else {
                    BORDER_DARK
                },
            ),
            egui::StrokeKind::Inside,
        );
        p.line_segment(
            [
                Pos2::new(cap.left() + 2.0, cap_y),
                Pos2::new(cap.right() - 2.0, cap_y),
            ],
            Stroke::new(1.5_f32, Color32::WHITE),
        );
    }

    changed
}

pub fn fl_peak_meter(ui: &mut Ui, peak_l: f32, peak_r: f32, height: f32, width: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(2), BG_WELL);
    p.rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0_f32, BORDER_DARK),
        egui::StrokeKind::Inside,
    );

    let bar_w = (rect.width() - 5.0) * 0.5;
    let draw_ch = |x0: f32, level: f32| {
        let norm = (level.clamp(0.0, 1.2) / 1.15).powf(0.55).clamp(0.0, 1.0);
        let segs = 20;
        let seg_h = (rect.height() - 4.0) / segs as f32;
        let lit = (norm * segs as f32).round() as usize;
        for i in 0..segs {
            let y1 = rect.bottom() - 2.0 - i as f32 * seg_h;
            let y0 = y1 - seg_h + 1.2;
            let seg_rect = Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x0 + bar_w, y1));
            let col = if i < lit {
                if i > 16 {
                    FL_RED
                } else if i > 12 {
                    Color32::from_rgb(245, 200, 60)
                } else {
                    FL_GREEN
                }
            } else {
                Color32::from_rgb(30, 35, 42)
            };
            p.rect_filled(seg_rect, CornerRadius::ZERO, col);
        }
    };
    draw_ch(rect.left() + 2.0, peak_l);
    draw_ch(rect.left() + 3.0 + bar_w, peak_r);
}

pub fn gain_to_db_str(gain: f32) -> String {
    if gain <= 0.0005 {
        "-inf".into()
    } else {
        let db = 20.0 * gain.log10();
        format!("{:+.1} dB", db)
    }
}

/// El siguiente knob o fader ofrecerá "Crear clip de automatización" con clic derecho
pub fn automatable(ui: &Ui, target: crate::model::AutoTarget) {
    ui.ctx()
        .data_mut(|d| d.insert_temp(egui::Id::new("next_auto_target"), target));
}

/// Petición de automatización hecha desde un menú (la recoge la aplicación)
pub fn take_automation_request(ctx: &egui::Context) -> Option<crate::model::AutoTarget> {
    ctx.data_mut(|d| take(d, "auto_request"))
}

fn automation_menu(ui: &Ui, response: &Response) {
    let target: Option<crate::model::AutoTarget> =
        ui.ctx().data_mut(|d| take(d, "next_auto_target"));
    if let Some(target) = target {
        control_menu(ui, response, target);
    }
}

pub fn control_menu(_ui: &Ui, response: &Response, target: crate::model::AutoTarget) {
    response.context_menu(|ui| {
        for (label, key) in [
            ("Crear clip de automatización", "auto_request"),
            ("Vincular a controlador MIDI…", "midi_learn_request"),
            ("Eliminar vínculo MIDI", "midi_unlink_request"),
        ] {
            if ui.button(label).clicked() {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(egui::Id::new(key), target.clone()));
                ui.close();
            }
        }
    });
}

pub fn take_midi_request(ctx: &egui::Context, key: &str) -> Option<crate::model::AutoTarget> {
    ctx.data_mut(|d| take(d, key))
}

/// Lee y borra un valor temporal (remove_temp devolvería el valor por defecto si no existe)
fn take(data: &mut egui::util::IdTypeMap, key: &str) -> Option<crate::model::AutoTarget> {
    let id = egui::Id::new(key);
    let value = data.get_temp(id);
    data.remove::<crate::model::AutoTarget>(id);
    value
}

/// Valor tras girar la rueda `notches` muescas (positivo: hacia arriba). Cada una es un 2 % del
/// recorrido; con Mayús, un 0,4 %.
pub fn wheel_value(value: f32, notches: f32, min: f32, max: f32, fine: bool) -> f32 {
    let step = if fine { 0.004 } else { 0.02 };
    (value + notches * step * (max - min)).clamp(min, max)
}

/// Rueda del ratón sobre un knob o fader. Se queda con el desplazamiento para que la ventana
/// de detrás no se mueva a la vez.
fn wheel_adjust(ui: &Ui, response: &Response, value: f32, min: f32, max: f32) -> Option<f32> {
    if !response.hovered() {
        return None;
    }
    let (notches, fine) = ui.input(|i| {
        let notches: f32 = i
            .events
            .iter()
            .filter_map(|e| match e {
                egui::Event::MouseWheel { unit, delta, .. } => {
                    // con Mayús algunos sistemas mandan el giro en horizontal
                    let turn = if delta.y != 0.0 { delta.y } else { delta.x };
                    Some(match unit {
                        egui::MouseWheelUnit::Point => turn / 50.0,
                        _ => turn,
                    })
                }
                _ => None,
            })
            .sum();
        (notches, i.modifiers.shift)
    });
    // el desplazamiento suavizado dura varios fotogramas: se anula mientras el ratón siga encima
    ui.ctx().input_mut(|i| {
        i.smooth_scroll_delta = Vec2::ZERO;
        i.raw_scroll_delta = Vec2::ZERO;
    });
    if notches == 0.0 {
        return None;
    }
    let next = wheel_value(value, notches, min, max, fine);
    (next != value).then_some(next)
}

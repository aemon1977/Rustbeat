//! Iconos de la barra superior dibujados con formas (no dependen de ninguna fuente).
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2};

#[derive(Clone, Copy)]
pub enum Icon {
    Browser,
    Playlist,
    ChannelRack,
    PianoRoll,
    Mixer,
    Channel,
}

pub fn icon_button(ui: &mut Ui, icon: Icon, active: bool, on: Color32, off: Color32, ink: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(30.0, 26.0), Sense::click());
    let p = ui.painter();
    // Plano como en FL: sin recuadro; la ventana abierta se ilumina en naranja y la inactiva queda gris
    let _ = off;
    if active {
        p.rect_filled(rect, CornerRadius::same(3), Color32::from_rgb(52, 62, 74));
    } else if response.hovered() {
        p.rect_filled(rect, CornerRadius::same(3), Color32::from_rgb(46, 55, 66));
    }
    let color = if active { on } else if response.hovered() { Color32::WHITE } else { ink };
    let c = rect.center();
    let at = |x: f32, y: f32| Pos2::new(c.x + x, c.y + y);
    let bar = |x: f32, y: f32, w: f32, h: f32| {
        p.rect_filled(Rect::from_min_size(at(x, y), Vec2::new(w, h)), CornerRadius::same(1), color);
    };
    let line = Stroke::new(1.5_f32, color);
    match icon {
        Icon::Browser => {
            bar(-9.0, -7.0, 8.0, 3.0);
            bar(-9.0, -5.0, 18.0, 12.0);
        }
        Icon::Playlist => {
            bar(-9.0, -7.0, 11.0, 3.5);
            bar(-4.0, -1.5, 13.0, 3.5);
            bar(-9.0, 4.0, 8.0, 3.5);
        }
        Icon::ChannelRack => {
            for row in 0..3 {
                for col in 0..4 {
                    bar(-9.0 + col as f32 * 5.0, -7.0 + row as f32 * 5.5, 3.5, 3.5);
                }
            }
        }
        Icon::PianoRoll => {
            p.rect_stroke(Rect::from_center_size(c, Vec2::new(19.0, 15.0)), CornerRadius::same(1), line, egui::StrokeKind::Inside);
            for i in 1..4 {
                let x = -9.5 + i as f32 * 4.75;
                p.line_segment([at(x, -7.0), at(x, 7.0)], Stroke::new(1.0_f32, color));
                bar(x - 1.6, -7.0, 3.2, 8.0);
            }
        }
        Icon::Mixer => {
            for (i, knob) in [-3.0f32, 3.0, -1.0].into_iter().enumerate() {
                let x = -6.0 + i as f32 * 6.0;
                p.line_segment([at(x, -8.0), at(x, 8.0)], line);
                bar(x - 2.5, knob - 1.5, 5.0, 3.5);
            }
        }
        Icon::Channel => {
            p.circle_stroke(c, 7.0, line);
            p.line_segment([c, at(4.0, -4.5)], line);
        }
    }
    response
}

/// Iconos del Explorador, dibujados con formas (en Windows no hay fuente con estos símbolos)
#[derive(Clone, Copy, PartialEq)]
pub enum BIcon {
    Folder,
    Drum,
    Keys,
    Wave,
    Sample,
    Plug,
    Effect,
    Document,
    Star(bool),
    Search,
    Back,
    Forward,
    Refresh,
    Play,
    Stop,
    Speaker,
    Chevron(bool),
}

/// Dibuja `icon` centrado en `c`, dentro de un cuadro de unos 14 px
pub fn paint_icon(p: &egui::Painter, c: Pos2, icon: BIcon, color: Color32) {
    let at = |x: f32, y: f32| Pos2::new(c.x + x, c.y + y);
    let line = Stroke::new(1.4_f32, color);
    let thin = Stroke::new(1.0_f32, color);
    let fill = |x: f32, y: f32, w: f32, h: f32| {
        p.rect_filled(Rect::from_min_size(at(x, y), Vec2::new(w, h)), CornerRadius::same(1), color);
    };
    match icon {
        BIcon::Folder => {
            fill(-6.5, -4.5, 5.0, 2.5);
            fill(-6.5, -2.5, 13.0, 8.0);
        }
        BIcon::Drum => {
            p.circle_stroke(at(0.0, 0.0), 6.0, line);
            p.line_segment([at(-3.0, -6.0), at(3.0, 6.0)], thin);
            p.line_segment([at(3.0, -6.0), at(-3.0, 6.0)], thin);
        }
        BIcon::Keys => {
            p.rect_stroke(Rect::from_center_size(c, Vec2::new(14.0, 10.0)), CornerRadius::same(1), line, egui::StrokeKind::Inside);
            for x in [-2.3f32, 2.4] {
                p.line_segment([at(x, -1.0), at(x, 5.0)], thin);
            }
            for x in [-4.7f32, 0.0, 4.7] {
                fill(x - 1.0, -5.0, 2.2, 5.5);
            }
        }
        BIcon::Wave => {
            let points: Vec<Pos2> = (0..=14).map(|i| {
                let t = i as f32 / 14.0;
                at(-7.0 + t * 14.0, -(t * std::f32::consts::TAU).sin() * 4.5)
            }).collect();
            p.add(egui::Shape::line(points, line));
        }
        BIcon::Sample => {
            for (i, h) in [2.0f32, 5.0, 3.0, 6.5, 4.0, 2.0].into_iter().enumerate() {
                let x = -6.0 + i as f32 * 2.4;
                p.line_segment([at(x, -h), at(x, h)], Stroke::new(1.6_f32, color));
            }
        }
        BIcon::Plug => {
            fill(-4.0, -1.0, 8.0, 7.0);
            fill(-3.0, -6.0, 1.6, 5.0);
            fill(1.4, -6.0, 1.6, 5.0);
        }
        BIcon::Effect => {
            for (i, knob) in [-2.5f32, 2.0, -0.5].into_iter().enumerate() {
                let x = -4.5 + i as f32 * 4.5;
                p.line_segment([at(x, -6.0), at(x, 6.0)], thin);
                fill(x - 2.0, knob - 1.2, 4.0, 2.6);
            }
        }
        BIcon::Document => {
            p.rect_stroke(Rect::from_center_size(c, Vec2::new(10.0, 13.0)), CornerRadius::same(1), line, egui::StrokeKind::Inside);
            for y in [-2.0f32, 1.0, 4.0] {
                p.line_segment([at(-2.5, y), at(2.5, y)], thin);
            }
        }
        BIcon::Star(on) => {
            let points: Vec<Pos2> = (0..10).map(|i| {
                let r = if i % 2 == 0 { 6.5 } else { 2.8 };
                let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
                at(a.cos() * r, a.sin() * r + 0.5)
            }).collect();
            if on {
                p.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
            } else {
                p.add(egui::Shape::closed_line(points, thin));
            }
        }
        BIcon::Search => {
            p.circle_stroke(at(-1.5, -1.5), 4.5, line);
            p.line_segment([at(1.8, 1.8), at(6.0, 6.0)], Stroke::new(1.8_f32, color));
        }
        BIcon::Back => {
            p.add(egui::Shape::line(vec![at(2.5, -5.0), at(-2.5, 0.0), at(2.5, 5.0)], Stroke::new(1.8_f32, color)));
        }
        BIcon::Forward => {
            p.add(egui::Shape::line(vec![at(-2.5, -5.0), at(2.5, 0.0), at(-2.5, 5.0)], Stroke::new(1.8_f32, color)));
        }
        BIcon::Refresh => {
            let points: Vec<Pos2> = (0..=18).map(|i| {
                let a = -0.4 + i as f32 / 18.0 * 4.8;
                at(a.cos() * 5.5, a.sin() * 5.5)
            }).collect();
            let end = *points.last().unwrap();
            p.add(egui::Shape::line(points, line));
            p.add(egui::Shape::convex_polygon(vec![end + Vec2::new(-3.0, -3.5), end + Vec2::new(3.0, -1.5), end + Vec2::new(-1.0, 3.0)], color, Stroke::NONE));
        }
        BIcon::Play => {
            p.add(egui::Shape::convex_polygon(vec![at(-3.5, -5.0), at(5.0, 0.0), at(-3.5, 5.0)], color, Stroke::NONE));
        }
        BIcon::Stop => fill(-4.0, -4.0, 8.0, 8.0),
        BIcon::Speaker => {
            p.add(egui::Shape::convex_polygon(vec![at(-6.0, -2.0), at(-3.0, -2.0), at(1.0, -5.5), at(1.0, 5.5), at(-3.0, 2.0), at(-6.0, 2.0)], color, Stroke::NONE));
            p.add(egui::Shape::line(vec![at(3.0, -3.0), at(5.0, 0.0), at(3.0, 3.0)], thin));
        }
        BIcon::Chevron(open) => {
            let tri = if open {
                vec![at(-4.0, -2.0), at(4.0, -2.0), at(0.0, 3.0)]
            } else {
                vec![at(-2.0, -4.0), at(3.0, 0.0), at(-2.0, 4.0)]
            };
            p.add(egui::Shape::convex_polygon(tri, color, Stroke::NONE));
        }
    }
}

/// Botón plano solo con icono (como los de la barra del Explorador de FL)
pub fn flat_icon_button(ui: &mut Ui, icon: BIcon, size: f32, ink: Color32, hover_ink: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(3), Color32::from_rgb(46, 55, 66));
    }
    paint_icon(ui.painter(), rect.center(), icon, if response.hovered() { hover_ink } else { ink });
    response
}

/// El «+» redondo que FL pone al final de cada fila para añadir el sonido
pub fn add_button(ui: &mut Ui) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
    let color = if response.hovered() { Color32::WHITE } else { Color32::from_rgb(190, 198, 208) };
    let p = ui.painter();
    p.circle_stroke(rect.center(), 6.5, Stroke::new(1.3_f32, color));
    p.line_segment([rect.center() + Vec2::new(-3.0, 0.0), rect.center() + Vec2::new(3.0, 0.0)], Stroke::new(1.3_f32, color));
    p.line_segment([rect.center() + Vec2::new(0.0, -3.0), rect.center() + Vec2::new(0.0, 3.0)], Stroke::new(1.3_f32, color));
    response
}

/// Icono de 14 px en línea, del color dado, para ir delante de un nombre
pub fn inline_icon(ui: &mut Ui, icon: BIcon, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
    paint_icon(ui.painter(), rect.center(), icon, color);
}

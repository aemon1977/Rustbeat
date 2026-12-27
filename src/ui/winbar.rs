//! Barra de título propia de las ventanas flotantes: título a la izquierda y a la derecha
//! minimizar, maximizar/restaurar y cerrar (también doble clic en la barra para maximizar).
use crate::ui::theme::{BG_HEADER, FL_RED, TEXT_DIM, TEXT_MAIN};
use egui::{Color32, Context, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2};

pub const BAR_H: f32 = 22.0;

#[derive(Clone, Copy, Default)]
struct Mode {
    maximized: bool,
    minimized: bool,
    /// Rectángulo normal, guardado al maximizar o minimizar
    saved: Option<Rect>,
    /// Un fotograma para devolver la ventana a su sitio y tamaño
    /// Fotogramas que faltan para devolver la ventana a su sitio: primero el tamaño y luego la posición
    /// (egui recoloca la ventana con el tamaño del fotograma anterior)
    restore: u8,
}

pub struct BarResult {
    pub close: bool,
    /// Ventana plegada: no hay que dibujar el contenido
    pub minimized: bool,
}

fn mode(ctx: &Context, id: &str) -> Mode {
    ctx.data(|d| d.get_temp(Id::new(("winmode", id)))).unwrap_or_default()
}

fn set_mode(ctx: &Context, id: &str, m: Mode) {
    ctx.data_mut(|d| d.insert_temp(Id::new(("winmode", id)), m));
}

/// Prepara la ventana: sin barra de egui, y con el tamaño que toque si está maximizada o plegada
pub fn setup<'a>(ctx: &Context, id: &str, avail: Rect, win: egui::Window<'a>) -> egui::Window<'a> {
    let mut m = mode(ctx, id);
    let win = win.title_bar(false);
    if m.maximized {
        return win.fixed_rect(avail);
    }
    if m.minimized {
        let w = m.saved.map_or(300.0, |r| r.width());
        return win.fixed_size(Vec2::new(w, BAR_H));
    }
    if m.restore > 0 {
        m.restore -= 1;
        set_mode(ctx, id, m);
        if let Some(r) = m.saved {
            let win = win.fixed_size(r.size());
            return if m.restore == 0 { win.current_pos(r.min) } else { win };
        }
    }
    win
}

/// Ventana acoplada a su zona: siempre ocupa exactamente `zone` (se adapta al tamaño de la ventana de
/// la aplicación y no se mueve ni se redimensiona). Maximizada ocupa todo `avail`; plegada, solo su barra.
pub fn dock<'a>(ctx: &Context, id: &str, avail: Rect, zone: Rect, win: egui::Window<'a>) -> egui::Window<'a> {
    let m = mode(ctx, id);
    let win = win.title_bar(false);
    // la posición es la esquina de la ventana entera y el tamaño es el del contenido: se descuenta el marco
    let tm = egui::Frame::window(&ctx.style()).total_margin();
    let place = |win: egui::Window<'a>, r: Rect| {
        win.fixed_pos(r.min).fixed_size(Vec2::new(r.width() - tm.left - tm.right, r.height() - tm.top - tm.bottom))
    };
    if m.maximized {
        place(win, avail)
    } else if m.minimized {
        place(win, Rect::from_min_size(zone.min, Vec2::new(zone.width(), BAR_H + tm.top + tm.bottom)))
    } else {
        place(win, zone)
    }
}

/// Dibuja la barra dentro de la ventana y atiende sus botones
pub fn bar(ui: &mut Ui, id: &str, title: &str) -> BarResult {
    bar_ex(ui, id, title, true)
}

/// Como `bar`, y con `maximizable = false` no ofrece el botón de maximizar (diálogos pequeños)
pub fn bar_ex(ui: &mut Ui, id: &str, title: &str, maximizable: bool) -> BarResult {
    let ctx = ui.ctx().clone();
    let mut m = mode(&ctx, id);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), BAR_H), Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, 3, BG_HEADER);
    p.text(
        Pos2::new(rect.left() + 8.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(12.0),
        TEXT_MAIN,
    );
    let mut close = false;
    let mut toggle_min = false;
    let mut toggle_max = resp.double_clicked() && maximizable;
    let kinds: &[i32] = if maximizable { &[0, 1, 2] } else { &[0, 2] };
    for (i, kind) in kinds.iter().copied().enumerate() {
        let br = Rect::from_center_size(
            Pos2::new(rect.right() - 12.0 - (kinds.len() - 1 - i) as f32 * 22.0, rect.center().y),
            Vec2::splat(18.0),
        );
        let r = ui.interact(br, ui.id().with(("winbtn", id, kind)), Sense::click());
        let hot = r.hovered();
        if hot {
            let bg = if kind == 2 { FL_RED } else { Color32::from_white_alpha(30) };
            ui.painter().rect_filled(br, 3, bg);
        }
        let ink = Stroke::new(1.4_f32, if hot { Color32::WHITE } else { TEXT_DIM });
        let c = br.center();
        let p = ui.painter();
        match kind {
            0 => {
                p.line_segment([Pos2::new(c.x - 4.0, c.y + 2.0), Pos2::new(c.x + 4.0, c.y + 2.0)], ink);
            }
            1 => {
                let s = if m.maximized { 3.5 } else { 4.0 };
                p.rect_stroke(Rect::from_center_size(c, Vec2::splat(s * 2.0)), 0, ink, egui::StrokeKind::Inside);
                if m.maximized {
                    p.line_segment([Pos2::new(c.x - 1.0, c.y - 5.0), Pos2::new(c.x + 5.0, c.y - 5.0)], ink);
                    p.line_segment([Pos2::new(c.x + 5.0, c.y - 5.0), Pos2::new(c.x + 5.0, c.y + 1.0)], ink);
                }
            }
            _ => {
                p.line_segment([Pos2::new(c.x - 4.0, c.y - 4.0), Pos2::new(c.x + 4.0, c.y + 4.0)], ink);
                p.line_segment([Pos2::new(c.x - 4.0, c.y + 4.0), Pos2::new(c.x + 4.0, c.y - 4.0)], ink);
            }
        }
        if r.clicked() {
            match kind {
                0 => toggle_min = true,
                1 => toggle_max = true,
                _ => close = true,
            }
        }
    }
    let normal = !m.maximized && !m.minimized;
    if (toggle_min || toggle_max) && normal {
        m.saved = ctx.memory(|mem| mem.area_rect(Id::new(id)));
    }
    if toggle_min {
        m.minimized = !m.minimized;
        m.maximized = false;
        m.restore = if m.minimized { 0 } else { 2 };
    } else if toggle_max {
        m.maximized = !m.maximized;
        m.minimized = false;
        m.restore = if m.maximized { 0 } else { 2 };
    }
    set_mode(&ctx, id, m);
    BarResult { close, minimized: m.minimized }
}

/// `.fl_bar(ctx, id)` en la cadena de una ventana: id fijo, sin barra de egui y con el modo maximizada/plegada
pub trait WinBarExt<'a> {
    fn fl_bar(self, ctx: &Context, id: &str) -> egui::Window<'a>;
}

impl<'a> WinBarExt<'a> for egui::Window<'a> {
    fn fl_bar(self, ctx: &Context, id: &str) -> egui::Window<'a> {
        setup(ctx, id, ctx.available_rect(), self.id(Id::new(id)))
    }
}

//! Zonas fijas de las ventanas principales: cada una tiene su sitio y las de arriba no se pisan con el
//! Mezclador. El Piano Roll comparte zona con la Playlist (como pestañas: la que se abre queda delante).
use egui::{Pos2, Rect, Vec2};

pub struct Zones {
    pub rack: Rect,
    pub playlist: Rect,
    pub piano_roll: Rect,
    pub mixer: Rect,
}

pub fn zones(avail: Rect) -> Zones {
    const GAP: f32 = 6.0;
    let w = (avail.width() - GAP * 2.0).max(600.0);
    let mixer_h = (avail.height() * 0.38).max(250.0).min((avail.height() - 260.0).max(250.0));
    let top_h = (avail.height() - mixer_h - GAP * 3.0).max(240.0);
    let x0 = avail.left() + GAP;
    let y0 = avail.top() + GAP;
    let rack_w = (w * 0.30).max(400.0).min(w - 520.0).max(300.0);
    let rack = Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(rack_w, top_h));
    let right = Rect::from_min_size(
        Pos2::new(x0 + rack_w + GAP, y0),
        Vec2::new((w - rack_w - GAP).max(420.0), top_h),
    );
    let mixer = Rect::from_min_size(Pos2::new(x0, y0 + top_h + GAP), Vec2::new(w, mixer_h));
    Zones { rack, playlist: right, piano_roll: right, mixer }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zones_do_not_overlap_on_common_screens() {
        for (w, h) in [(1280.0, 720.0), (1440.0, 900.0), (1920.0, 1080.0), (2560.0, 1440.0)] {
            let avail = Rect::from_min_size(Pos2::new(230.0, 84.0), Vec2::new(w - 230.0, h - 84.0));
            let z = zones(avail);
            assert!(!z.rack.intersects(z.playlist), "{w}x{h}");
            assert!(!z.rack.intersects(z.mixer), "{w}x{h}");
            assert!(!z.playlist.intersects(z.mixer), "{w}x{h}");
            assert!(avail.expand(1.0).contains_rect(z.mixer), "{w}x{h}");
        }
    }
}

//! Foco real del sistema operativo: qué PID tiene la ventana activa ahora mismo, en vez de solo
//! el que egui sabe de su propia ventana. Lo usa «cierre automático» (ver `main.rs`) para no
//! confundir un editor de plugin (ventana nuestra aparte, a veces hasta de un proceso aparte)
//! con que el usuario se ha ido de verdad a otro programa.

#[cfg(target_os = "windows")]
pub use crate::win_gui::foreground_pid;

#[cfg(target_os = "macos")]
pub use crate::mac_gui::foreground_pid;

#[cfg(target_os = "linux")]
pub use linux::foreground_pid;

#[cfg(target_os = "linux")]
mod linux {
    use std::cell::OnceCell;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};
    use x11rb::rust_connection::RustConnection;

    /// Conexión y átomos reutilizados entre llamadas: `handle_auto_close` pregunta esto una vez
    /// por fotograma, y abrir una conexión X11 nueva cada vez sería mucho más caro que el resto
    /// del fotograma junto. Por hilo (no global) para no tener que exigir `Sync`.
    struct Query {
        connection: RustConnection,
        root: u32,
        active_window: u32,
        wm_pid: u32,
    }

    fn build() -> Option<Query> {
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        let active_window = connection
            .intern_atom(false, b"_NET_ACTIVE_WINDOW")
            .ok()?
            .reply()
            .ok()?
            .atom;
        let wm_pid = connection
            .intern_atom(false, b"_NET_WM_PID")
            .ok()?
            .reply()
            .ok()?
            .atom;
        Some(Query { connection, root, active_window, wm_pid })
    }

    thread_local! {
        static QUERY: OnceCell<Option<Query>> = const { OnceCell::new() };
    }

    /// PID dueño de la ventana activa según el gestor de ventanas (EWMH `_NET_ACTIVE_WINDOW` +
    /// `_NET_WM_PID`). `None` si no se pudo saber: sin X11/XWayland, sin gestor EWMH (poco común
    /// pero posible), o la ventana activa no publica su PID (en Wayland puro, sin XWayland,
    /// `_NET_ACTIVE_WINDOW` normalmente ni existe). El llamador debe tratar `None` como
    /// "no se sabe", no como "no es nuestra".
    pub fn foreground_pid() -> Option<u32> {
        QUERY.with(|cell| {
            let q = cell.get_or_init(build).as_ref()?;
            let active = q
                .connection
                .get_property(false, q.root, q.active_window, AtomEnum::WINDOW, 0, 1)
                .ok()?
                .reply()
                .ok()?
                .value32()?
                .next()?;
            if active == 0 {
                return None;
            }
            q.connection
                .get_property(false, active, q.wm_pid, AtomEnum::CARDINAL, 0, 1)
                .ok()?
                .reply()
                .ok()?
                .value32()?
                .next()
        })
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
pub fn foreground_pid() -> Option<u32> {
    None
}

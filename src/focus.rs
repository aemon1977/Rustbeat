//! Foco real del sistema operativo: qué PID tiene la ventana activa ahora mismo, en vez de solo
//! el que egui sabe de su propia ventana. Lo usa «cierre automático» (ver `main.rs`) para no
//! confundir un editor de plugin (ventana nuestra aparte, a veces hasta de un proceso aparte)
//! con que el usuario se ha ido de verdad a otro programa.

/// Qué se pudo averiguar de la ventana activa ahora mismo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Foreground {
    /// La ventana activa pertenece a este PID.
    Pid(u32),
    /// Seguro que no hay ninguna ventana nuestra con el foco (en Linux/X11: el gestor de
    /// ventanas dice que no hay ninguna ventana X11 activa — lo normal si el foco está en una
    /// app nativa de Wayland, que el servidor X ni ve). No se representa como `Pid(0)`: un PID
    /// real nunca es 0, pero `RemoteControl::pid()` sí puede devolver 0 (sin proceso hijo), y
    /// confundir los dos sería tratar "no es nuestra" como "es nuestra" por accidente.
    NotOurs,
    /// No se pudo saber (sin X11/XWayland, sin gestor EWMH, llamada fallida…). Distinto de
    /// `NotOurs`: aquí no hay ninguna garantía, así que el llamador debe decidir con cautela.
    Unknown,
}

#[cfg(target_os = "windows")]
pub use crate::win_gui::foreground;

#[cfg(target_os = "macos")]
pub use crate::mac_gui::foreground;

#[cfg(target_os = "linux")]
pub use linux::foreground;

#[cfg(target_os = "linux")]
mod linux {
    use super::Foreground;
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

    /// Ventana activa según el gestor de ventanas (EWMH `_NET_ACTIVE_WINDOW` + `_NET_WM_PID`).
    pub fn foreground() -> Foreground {
        QUERY.with(|cell| {
            let Some(q) = cell.get_or_init(build).as_ref() else {
                return Foreground::Unknown;
            };
            let Some(active) = q
                .connection
                .get_property(false, q.root, q.active_window, AtomEnum::WINDOW, 0, 1)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| r.value32().and_then(|mut v| v.next()))
            else {
                return Foreground::Unknown;
            };
            // EWMH: 0 ("None") es lo que pone un gestor de ventanas conforme cuando ninguna
            // ventana X11 tiene el foco — incluido cuando se lo ha llevado una app nativa de
            // Wayland, invisible para el servidor X. Nuestras propias ventanas (principal y
            // editores de plugin) son siempre X11, así que esto sí significa "no es nuestra".
            if active == 0 {
                return Foreground::NotOurs;
            }
            match q
                .connection
                .get_property(false, active, q.wm_pid, AtomEnum::CARDINAL, 0, 1)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| r.value32().and_then(|mut v| v.next()))
            {
                Some(pid) => Foreground::Pid(pid),
                // Hay una ventana X11 activa pero no publica su PID: no hay base para decir ni
                // que es nuestra ni que no lo es.
                None => Foreground::Unknown,
            }
        })
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
pub fn foreground() -> Foreground {
    Foreground::Unknown
}

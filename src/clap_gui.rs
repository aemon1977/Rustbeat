//! Ventana propia de un plugin CLAP, incrustada en una ventana X11 nuestra (o flotante si el
//! plugin lo prefiere). En Wayland funciona a través de XWayland.
use crate::clap_host::Host;
use clack_extensions::gui::{GuiApiType, GuiConfiguration, PluginGui, Window};
use clack_host::prelude::*;
#[cfg(target_os = "linux")]
use x11rb::connection::Connection;
#[cfg(target_os = "linux")]
use x11rb::protocol::Event;
#[cfg(target_os = "linux")]
use x11rb::protocol::xproto::{
    AtomEnum, ConnectionExt, CreateWindowAux, EventMask, PropMode, WindowClass,
};
#[cfg(target_os = "linux")]
use x11rb::rust_connection::RustConnection;
#[cfg(target_os = "linux")]
use x11rb::wrapper::ConnectionExt as _;

pub struct PluginWindow {
    /// `None` si el plugin crea su propia ventana flotante
    #[cfg(target_os = "linux")]
    host: Option<(RustConnection, u32, u32)>,
    #[cfg(target_os = "windows")]
    host: Option<crate::win_gui::HostWindow>,
    #[cfg(target_os = "macos")]
    host: Option<crate::mac_gui::HostWindow>,
}

impl PluginWindow {
    #[cfg(target_os = "linux")]
    pub fn open(instance: &mut PluginInstance<Host>, title: &str) -> Result<Self, String> {
        if std::env::var_os("DISPLAY").is_none() {
            return Err("Las ventanas de plugins necesitan X11 o XWayland".into());
        }
        let handle = instance.plugin_handle();
        let gui = handle
            .get_extension::<PluginGui>()
            .ok_or("Este plugin no tiene ventana propia")?;
        let api = GuiApiType::X11;
        let configuration = |is_floating| GuiConfiguration {
            api_type: api,
            is_floating,
        };
        let embedded = gui.is_api_supported(&handle, configuration(false));
        if !embedded && !gui.is_api_supported(&handle, configuration(true)) {
            return Err("La ventana de este plugin no es compatible con X11".into());
        }
        gui.create(&handle, configuration(!embedded))
            .map_err(|e| format!("No se pudo crear la ventana: {e}"))?;
        if !embedded {
            if let Err(e) = gui.show(&handle) {
                gui.destroy(&handle);
                return Err(format!("No se pudo mostrar la ventana: {e}"));
            }
            return Ok(Self { host: None });
        }

        let size = gui.get_size(&handle);
        let (width, height) = size.map_or((640, 400), |s| (s.width, s.height));
        let host = create_window(title, width as u16, height as u16).and_then(|host| {
            // la ventana debe existir en el servidor antes de que el plugin cuelgue de ella
            let parent = Window::from_x11_handle(host.1 as _);
            // SAFETY: `parent` es una ventana X11 válida que vive hasta después de `gui.destroy`
            unsafe { gui.set_parent(&handle, parent) }
                .map_err(|e| format!("El plugin no aceptó la ventana: {e}"))?;
            Ok(host)
        });
        match host {
            Ok(host) => {
                let _ = gui.show(&handle);
                Ok(Self { host: Some(host) })
            }
            Err(e) => {
                gui.destroy(&handle);
                Err(e)
            }
        }
    }

    #[cfg(target_os = "windows")]
    pub fn open(instance: &mut PluginInstance<Host>, title: &str) -> Result<Self, String> {
        let handle = instance.plugin_handle();
        let gui = handle
            .get_extension::<PluginGui>()
            .ok_or("Este plugin no tiene ventana propia")?;
        let api = GuiApiType::WIN32;
        let configuration = |is_floating| GuiConfiguration {
            api_type: api,
            is_floating,
        };
        let embedded = gui.is_api_supported(&handle, configuration(false));
        if !embedded && !gui.is_api_supported(&handle, configuration(true)) {
            return Err("La ventana de este plugin no es compatible con Win32".into());
        }
        gui.create(&handle, configuration(!embedded))
            .map_err(|e| format!("No se pudo crear la ventana: {e}"))?;
        if !embedded {
            if let Err(e) = gui.show(&handle) {
                gui.destroy(&handle);
                return Err(format!("No se pudo mostrar la ventana: {e}"));
            }
            return Ok(Self { host: None });
        }
        let size = gui.get_size(&handle);
        let (width, height) = size.map_or((640, 400), |s| (s.width, s.height));
        let host = crate::win_gui::HostWindow::open(title, width, height).and_then(|host| {
            // SAFETY: HWND válido durante toda la vida del editor y hasta gui.destroy.
            let parent = unsafe { Window::from_win32_hwnd(host.handle()) };
            unsafe { gui.set_parent(&handle, parent) }
                .map_err(|e| format!("El plugin no aceptó la ventana Win32: {e}"))?;
            Ok(host)
        });
        match host {
            Ok(host) => {
                let _ = gui.show(&handle);
                Ok(Self { host: Some(host) })
            }
            Err(error) => {
                gui.destroy(&handle);
                Err(error)
            }
        }
    }

    #[cfg(target_os = "macos")]
    pub fn open(instance: &mut PluginInstance<Host>, title: &str) -> Result<Self, String> {
        let handle = instance.plugin_handle();
        let gui = handle
            .get_extension::<PluginGui>()
            .ok_or("Este plugin no tiene ventana propia")?;
        let api = GuiApiType::COCOA;
        let configuration = |is_floating| GuiConfiguration {
            api_type: api,
            is_floating,
        };
        let embedded = gui.is_api_supported(&handle, configuration(false));
        if !embedded && !gui.is_api_supported(&handle, configuration(true)) {
            return Err("La ventana de este plugin no es compatible con Cocoa".into());
        }
        gui.create(&handle, configuration(!embedded))
            .map_err(|e| format!("No se pudo crear la ventana: {e}"))?;
        if !embedded {
            if let Err(e) = gui.show(&handle) {
                gui.destroy(&handle);
                return Err(format!("No se pudo mostrar la ventana: {e}"));
            }
            return Ok(Self { host: None });
        }
        let size = gui.get_size(&handle);
        let (width, height) = size.map_or((640, 400), |s| (s.width, s.height));
        let host = crate::mac_gui::HostWindow::open(title, width, height).and_then(|host| {
            // SAFETY: NSView válida durante toda la vida del editor y hasta gui.destroy.
            let parent = unsafe { Window::from_cocoa_nsview(host.handle()) };
            unsafe { gui.set_parent(&handle, parent) }
                .map_err(|e| format!("El plugin no aceptó la ventana Cocoa: {e}"))?;
            Ok(host)
        });
        match host {
            Ok(host) => {
                let _ = gui.show(&handle);
                Ok(Self { host: Some(host) })
            }
            Err(error) => {
                gui.destroy(&handle);
                Err(error)
            }
        }
    }

    /// `false` cuando el usuario ha pulsado el botón de cerrar
    #[cfg(target_os = "linux")]
    pub fn alive(&mut self, resize: Option<(u32, u32)>) -> bool {
        let Some((connection, window, delete)) = &self.host else {
            return true;
        };
        if let Some((width, height)) = resize {
            let aux = x11rb::protocol::xproto::ConfigureWindowAux::new()
                .width(width)
                .height(height);
            let _ = connection.configure_window(*window, &aux);
            let _ = connection.flush();
        }
        loop {
            match connection.poll_for_event() {
                Ok(Some(Event::ClientMessage(message)))
                    if message.data.as_data32()[0] == *delete =>
                {
                    return false;
                }
                Ok(Some(Event::DestroyNotify(event))) if event.window == *window => return false,
                Ok(Some(_)) => {}
                Ok(None) => return true,
                Err(_) => return false,
            }
        }
    }

    #[cfg(target_os = "windows")]
    pub fn alive(&mut self, resize: Option<(u32, u32)>) -> bool {
        let Some(host) = &mut self.host else {
            return true;
        };
        if let Some((width, height)) = resize {
            host.resize(width, height);
        }
        host.alive()
    }

    #[cfg(target_os = "macos")]
    pub fn alive(&mut self, resize: Option<(u32, u32)>) -> bool {
        let Some(host) = &mut self.host else {
            return true;
        };
        if let Some((width, height)) = resize {
            host.resize(width, height);
        }
        host.alive()
    }

    /// Destruye primero la interfaz del plugin y después nuestra ventana
    pub fn close(self, instance: &mut PluginInstance<Host>) {
        let handle = instance.plugin_handle();
        if let Some(gui) = handle.get_extension::<PluginGui>() {
            gui.destroy(&handle);
        }
        #[cfg(target_os = "linux")]
        if let Some((connection, window, _)) = self.host {
            let _ = connection.destroy_window(window);
            let _ = connection.flush();
        }
        #[cfg(target_os = "windows")]
        if let Some(host) = self.host {
            host.destroy();
        }
        #[cfg(target_os = "macos")]
        if let Some(host) = self.host {
            host.destroy();
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn create_window(
    title: &str,
    width: u16,
    height: u16,
) -> Result<(RustConnection, u32, u32), String> {
    let text = |e: &dyn std::fmt::Display| format!("Error de X11: {e}");
    let (connection, screen) = x11rb::connect(None).map_err(|e| text(&e))?;
    let screen = &connection.setup().roots[screen];
    let (root, black) = (screen.root, screen.black_pixel);
    let window = connection.generate_id().map_err(|e| text(&e))?;
    let aux = CreateWindowAux::new()
        .background_pixel(black)
        .event_mask(EventMask::STRUCTURE_NOTIFY);
    connection
        .create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            root,
            120,
            120,
            width.max(100),
            height.max(80),
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &aux,
        )
        .map_err(|e| text(&e))?;
    let atom = |name: &[u8]| -> Result<u32, String> {
        Ok(connection
            .intern_atom(false, name)
            .map_err(|e| text(&e))?
            .reply()
            .map_err(|e| text(&e))?
            .atom)
    };
    let (protocols, delete, utf8, name, wm_pid) = (
        atom(b"WM_PROTOCOLS")?,
        atom(b"WM_DELETE_WINDOW")?,
        atom(b"UTF8_STRING")?,
        atom(b"_NET_WM_NAME")?,
        atom(b"_NET_WM_PID")?,
    );
    connection
        .change_property32(
            PropMode::REPLACE,
            window,
            protocols,
            AtomEnum::ATOM,
            &[delete],
        )
        .map_err(|e| text(&e))?;
    // Para que «cierre automático» (ver `crate::focus`) pueda reconocer esta ventana como
    // nuestra al mirar el foco real del sistema operativo, sea o no el mismo proceso que la
    // ventana principal (un plugin en proceso aparte crea la suya con este mismo código).
    connection
        .change_property32(
            PropMode::REPLACE,
            window,
            wm_pid,
            AtomEnum::CARDINAL,
            &[std::process::id()],
        )
        .map_err(|e| text(&e))?;
    connection
        .change_property8(PropMode::REPLACE, window, name, utf8, title.as_bytes())
        .map_err(|e| text(&e))?;
    connection
        .change_property8(
            PropMode::REPLACE,
            window,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            title.as_bytes(),
        )
        .map_err(|e| text(&e))?;
    connection.map_window(window).map_err(|e| text(&e))?;
    connection.sync().map_err(|e| text(&e))?;
    Ok((connection, window, delete))
}

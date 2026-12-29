//! Editor VST3 con una ventana anfitriona nativa.
use crate::clap_host::Target;
use crate::vst3_fx::Control;
#[cfg(target_os = "linux")]
use x11rb::connection::Connection;
#[cfg(target_os = "linux")]
use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt};
#[cfg(target_os = "linux")]
use x11rb::protocol::Event;
#[cfg(target_os = "linux")]
use x11rb::rust_connection::RustConnection;

pub struct PluginWindow {
    pub target: Target,
    control: Control,
    #[cfg(target_os = "linux")]
    host: (RustConnection, u32, u32),
    #[cfg(target_os = "windows")]
    host: crate::win_gui::HostWindow,
    #[cfg(target_os = "macos")]
    host: crate::mac_gui::HostWindow,
}

impl PluginWindow {
    pub fn open(target: Target, control: Control, title: &str) -> Result<Self, String> {
        let mut plugin = control.plugin.lock();
        if !plugin.has_editor() { return Err("Este VST3 no tiene interfaz propia".into()); }
        let (width, height) = plugin.get_editor_size().unwrap_or((640, 400));
        #[cfg(target_os = "linux")]
        let host = crate::clap_gui::create_window(title, width.clamp(100, 8192) as u16, height.clamp(80, 8192) as u16)?;
        #[cfg(target_os = "linux")]
        let parent = vst3_host::plugin::WindowHandle::from_x11(host.1);
        #[cfg(target_os = "windows")]
        let host = crate::win_gui::HostWindow::open(
            title,
            width.clamp(100, 8192) as u32,
            height.clamp(80, 8192) as u32,
        )?;
        #[cfg(target_os = "windows")]
        let parent = unsafe { vst3_host::plugin::WindowHandle::from_hwnd(host.handle()) };
        #[cfg(target_os = "macos")]
        let host = crate::mac_gui::HostWindow::open(
            title,
            width.clamp(100, 8192) as u32,
            height.clamp(80, 8192) as u32,
        )?;
        #[cfg(target_os = "macos")]
        let parent = unsafe { vst3_host::plugin::WindowHandle::from_nsview(host.handle()) };
        if let Err(e) = plugin.open_editor(parent) {
            #[cfg(target_os = "linux")]
            {
            let _ = host.0.destroy_window(host.1);
            let _ = host.0.flush();
            }
            #[cfg(target_os = "windows")]
            host.destroy();
            #[cfg(target_os = "macos")]
            host.destroy();
            return Err(format!("No se pudo abrir la ventana VST3: {e}"));
        }
        drop(plugin);
        Ok(Self { target, control, host })
    }

    pub fn alive(&mut self) -> bool {
        if let Some(plugin) = self.control.plugin.try_lock() {
            if let Some((width, height)) = plugin.take_editor_resize_request() {
                #[cfg(target_os = "linux")]
                {
                let _ = self.host.0.configure_window(self.host.1, &ConfigureWindowAux::new()
                    .width(width.clamp(100,8192) as u32).height(height.clamp(80,8192) as u32));
                let _ = self.host.0.flush();
                }
                #[cfg(any(target_os = "windows", target_os = "macos"))]
                self.host.resize(width.clamp(100, 8192) as u32, height.clamp(80, 8192) as u32);
            }
        }
        #[cfg(target_os = "linux")]
        {
        loop {
            match self.host.0.poll_for_event() {
                Ok(Some(Event::ClientMessage(m))) if m.data.as_data32()[0] == self.host.2 => return false,
                Ok(Some(Event::DestroyNotify(e))) if e.window == self.host.1 => return false,
                Ok(Some(_)) => {},
                Ok(None) => return true,
                Err(_) => return false,
            }
        }
        }
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            self.host.alive()
        }
    }
}

impl Drop for PluginWindow {
    fn drop(&mut self) {
        let _ = self.control.plugin.lock().close_editor();
        #[cfg(target_os = "linux")]
        {
        let _ = self.host.0.destroy_window(self.host.1);
        let _ = self.host.0.flush();
        }
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        self.host.destroy();
    }
}

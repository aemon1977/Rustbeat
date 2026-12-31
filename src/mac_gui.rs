//! Contenedor Cocoa (AppKit) mínimo para editores VST3/CLAP: el mismo papel que `win_gui.rs`
//! en Windows y `create_window()` en Linux. Aquí no hace falta bombear eventos a mano como en
//! los otros dos: la ventana vive en el mismo `NSApplication` que ya arranca winit/eframe, y es
//! esa cola de eventos compartida la que la mantiene viva y respondiendo a clics.
use std::ffi::{CString, c_char, c_void};

type Id = *mut c_void;
type Sel = *mut c_void;

#[repr(C)]
struct NSPoint {
    x: f64,
    y: f64,
}
#[repr(C)]
struct NSSize {
    width: f64,
    height: f64,
}
#[repr(C)]
struct NSRect {
    origin: NSPoint,
    size: NSSize,
}

const STYLE_MASK: u64 = 1 /* Titled */ | 2 /* Closable */ | 8 /* Resizable */;
const BACKING_BUFFERED: u64 = 2;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend(receiver: Id, sel: Sel, ...) -> Id;
}

// Solo hace falta para que el enlazador meta las clases de Cocoa en el binario: no llamamos a
// ninguna función suya directamente, todo pasa por el runtime de Objective-C de arriba.
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

fn class(name: &str) -> Id {
    let c = CString::new(name).unwrap();
    unsafe { objc_getClass(c.as_ptr()) }
}

fn sel(name: &str) -> Sel {
    let c = CString::new(name).unwrap();
    unsafe { sel_registerName(c.as_ptr()) }
}

fn ns_string(text: &str) -> Id {
    let c = CString::new(text).unwrap_or_default();
    unsafe {
        let send: extern "C" fn(Id, Sel, *const c_char) -> Id = std::mem::transmute(objc_msgSend as *const () as usize);
        send(class("NSString"), sel("stringWithUTF8String:"), c.as_ptr())
    }
}

pub struct HostWindow {
    window: Id,
    view: Id,
}

impl HostWindow {
    pub fn open(title: &str, width: u32, height: u32) -> Result<Self, String> {
        let (width, height) = (width.clamp(100, 8192) as f64, height.clamp(80, 8192) as f64);
        let rect = NSRect { origin: NSPoint { x: 100.0, y: 100.0 }, size: NSSize { width, height } };
        unsafe {
            let alloc: extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const () as usize);
            let init_window: extern "C" fn(Id, Sel, NSRect, u64, u64, i8) -> Id =
                std::mem::transmute(objc_msgSend as *const () as usize);
            let window = alloc(class("NSWindow"), sel("alloc"));
            let window = init_window(window, sel("initWithContentRect:styleMask:backing:defer:"), rect, STYLE_MASK, BACKING_BUFFERED, 0);
            if window.is_null() {
                return Err("macOS no pudo crear la ventana del plugin".into());
            }

            let set_bool: extern "C" fn(Id, Sel, i8) = std::mem::transmute(objc_msgSend as *const () as usize);
            set_bool(window, sel("setReleasedWhenClosed:"), 0);

            let set_id: extern "C" fn(Id, Sel, Id) = std::mem::transmute(objc_msgSend as *const () as usize);
            set_id(window, sel("setTitle:"), ns_string(title));

            let get_id: extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const () as usize);
            let view = get_id(window, sel("contentView"));

            let order_front: extern "C" fn(Id, Sel, Id) = std::mem::transmute(objc_msgSend as *const () as usize);
            order_front(window, sel("makeKeyAndOrderFront:"), std::ptr::null_mut());

            Ok(Self { window, view })
        }
    }

    /// El `NSView*` del contenido: lo que CLAP (`cocoa_nsview`) y VST3 (`from_nsview`) esperan
    /// como ventana anfitriona donde dibujar su interfaz.
    pub fn handle(&self) -> *mut c_void {
        self.view
    }

    pub fn alive(&mut self) -> bool {
        unsafe {
            let is_visible: extern "C" fn(Id, Sel) -> i8 = std::mem::transmute(objc_msgSend as *const () as usize);
            is_visible(self.window, sel("isVisible")) != 0
        }
    }

    pub fn resize(&self, width: u32, height: u32) {
        let size = NSSize { width: width.clamp(100, 8192) as f64, height: height.clamp(80, 8192) as f64 };
        unsafe {
            let set_content_size: extern "C" fn(Id, Sel, NSSize) = std::mem::transmute(objc_msgSend as *const () as usize);
            set_content_size(self.window, sel("setContentSize:"), size);
        }
    }

    pub fn destroy(&self) {
        unsafe {
            let close: extern "C" fn(Id, Sel) = std::mem::transmute(objc_msgSend as *const () as usize);
            close(self.window, sel("close"));
        }
    }
}

/// PID de la app que tiene el foco real de macOS ahora mismo (ver `crate::focus`). Sirve tanto
/// para el editor de un plugin en proceso aparte (otra app por completo, con su propio PID) como,
/// en teoría, para uno local (comparte proceso con la ventana principal): no hace falta
/// distinguir los dos casos, ambos acaban comparándose contra el mismo `std::process::id()` o el
/// PID del hijo remoto en `Rack::is_our_window`.
pub fn foreground() -> crate::focus::Foreground {
    unsafe {
        let get_id: extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const () as usize);
        let workspace = get_id(class("NSWorkspace"), sel("sharedWorkspace"));
        if workspace.is_null() {
            return crate::focus::Foreground::Unknown;
        }
        let app = get_id(workspace, sel("frontmostApplication"));
        if app.is_null() {
            return crate::focus::Foreground::Unknown;
        }
        let get_pid: extern "C" fn(Id, Sel) -> i32 = std::mem::transmute(objc_msgSend as *const () as usize);
        let pid = get_pid(app, sel("processIdentifier"));
        if pid > 0 {
            crate::focus::Foreground::Pid(pid as u32)
        } else {
            crate::focus::Foreground::Unknown
        }
    }
}

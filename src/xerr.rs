//! Xlib mata el proceso entero ante cualquier error de protocolo X11 (su manejador por defecto llama a
//! `exit`). Las ventanas de los plugins (OpenGL, etc.) viven en este proceso y a veces provocan alguno,
//! así que se instala un manejador que solo lo anota. No arregla la ventana del plugin, pero la aplicación
//! sigue viva. En otros sistemas no hace nada.

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{c_char, c_int, c_void};

    extern "C" fn ignore(_display: *mut c_void, _event: *mut c_void) -> c_int {
        eprintln!("Error X11 ignorado (probablemente de la ventana de un plugin)");
        0
    }

    pub fn install() {
        // SAFETY: solo se resuelve y se llama a XSetErrorHandler de libX11 con un manejador válido.
        unsafe {
            let lib = libc::dlopen(c"libX11.so.6".as_ptr() as *const c_char, libc::RTLD_NOW | libc::RTLD_GLOBAL);
            if lib.is_null() {
                return;
            }
            let symbol = libc::dlsym(lib, c"XSetErrorHandler".as_ptr() as *const c_char);
            if symbol.is_null() {
                return;
            }
            let set: extern "C" fn(extern "C" fn(*mut c_void, *mut c_void) -> c_int) -> *mut c_void =
                std::mem::transmute(symbol);
            set(ignore);
        }
    }

    #[cfg(test)]
    pub fn provoke_error() -> bool {
        // SAFETY: llamadas básicas de Xlib sobre una pantalla propia
        unsafe {
            let lib = libc::dlopen(c"libX11.so.6".as_ptr() as *const c_char, libc::RTLD_NOW | libc::RTLD_GLOBAL);
            if lib.is_null() {
                return false;
            }
            let get = |name: &std::ffi::CStr| libc::dlsym(lib, name.as_ptr() as *const c_char);
            let open: extern "C" fn(*const c_char) -> *mut c_void = std::mem::transmute(get(c"XOpenDisplay"));
            let attributes: extern "C" fn(*mut c_void, u64, *mut c_void) -> c_int =
                std::mem::transmute(get(c"XGetWindowAttributes"));
            let sync: extern "C" fn(*mut c_void, c_int) -> c_int = std::mem::transmute(get(c"XSync"));
            let display = open(std::ptr::null());
            if display.is_null() {
                return false;
            }
            if std::env::var_os("XERR_CONTROL").is_none() {
                install();
            }
            let mut buffer = [0u8; 256];
            attributes(display, 0xdead_beef, buffer.as_mut_ptr() as *mut c_void); // ventana inexistente: BadWindow
            sync(display, 0);
            true
        }
    }
}

pub fn install() {
    #[cfg(target_os = "linux")]
    imp::install();
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn an_x11_protocol_error_does_not_kill_the_process() {
        if crate::tests_features::run_in_own_process("xerr::tests::an_x11_protocol_error_does_not_kill_the_process", &[]) {
            return;
        }
        assert!(super::imp::provoke_error(), "sin pantalla X");
        // si llegamos aquí, el proceso sigue vivo
    }
}

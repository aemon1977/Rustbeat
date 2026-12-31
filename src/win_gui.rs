//! Contenedor Win32 mínimo para editores VST3/CLAP.
use std::ffi::c_void;
use std::sync::OnceLock;

type HWND = *mut c_void;
type HINSTANCE = *mut c_void;
type HICON = *mut c_void;
type HCURSOR = *mut c_void;
type HBRUSH = *mut c_void;
type HMENU = *mut c_void;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;
type WndProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

const CS_HREDRAW: u32 = 0x0002;
const CS_VREDRAW: u32 = 0x0001;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const SW_SHOW: i32 = 5;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const PM_REMOVE: u32 = 0x0001;
const WM_CLOSE: u32 = 0x0010;
const CLASS_NAME: &[u16] = &[
    b'F' as u16,
    b'L' as u16,
    b'R' as u16,
    b'u' as u16,
    b's' as u16,
    b't' as u16,
    b'P' as u16,
    b'l' as u16,
    b'u' as u16,
    b'g' as u16,
    b'i' as u16,
    b'n' as u16,
    b'H' as u16,
    b'o' as u16,
    b's' as u16,
    b't' as u16,
    0,
];

#[repr(C)]
struct WndClassExW {
    size: u32,
    style: u32,
    wnd_proc: Option<WndProc>,
    cls_extra: i32,
    wnd_extra: i32,
    instance: HINSTANCE,
    icon: HICON,
    cursor: HCURSOR,
    background: HBRUSH,
    menu_name: *const u16,
    class_name: *const u16,
    icon_sm: HICON,
}

#[repr(C)]
#[derive(Default)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Default)]
struct Msg {
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    time: u32,
    point: Point,
    lprivate: u32,
}

unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    fn RegisterClassExW(class: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: HWND,
        menu: HMENU,
        instance: HINSTANCE,
        parameter: *mut c_void,
    ) -> HWND;
    fn ShowWindow(hwnd: HWND, command: i32) -> i32;
    fn DefWindowProcW(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    fn PeekMessageW(message: *mut Msg, hwnd: HWND, min: u32, max: u32, remove: u32) -> i32;
    fn TranslateMessage(message: *const Msg) -> i32;
    fn DispatchMessageW(message: *const Msg) -> LRESULT;
    fn DestroyWindow(hwnd: HWND) -> i32;
    fn IsWindow(hwnd: HWND) -> i32;
    fn SetWindowPos(
        hwnd: HWND,
        insert_after: HWND,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> i32;
    fn GetForegroundWindow() -> HWND;
    fn GetWindowThreadProcessId(hwnd: HWND, process_id: *mut u32) -> u32;
}

/// PID dueño de la ventana que tiene el foco real de Windows ahora mismo (ver `crate::focus`):
/// ni nuestra ventana principal (winit) ni la de un editor de plugin pasan por este módulo para
/// abrirse, así que esto es solo para preguntarle al sistema quién tiene el foco de verdad.
/// Windows casi siempre tiene alguna ventana en primer plano, así que aquí `NotOurs` no se usa:
/// o se identifica el PID, o queda como desconocido.
pub fn foreground() -> crate::focus::Foreground {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return crate::focus::Foreground::Unknown;
    }
    let mut pid = 0u32;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if thread != 0 && pid != 0 {
        crate::focus::Foreground::Pid(pid)
    } else {
        crate::focus::Foreground::Unknown
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_CLOSE {
        unsafe { DestroyWindow(hwnd) };
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn register_class() -> Result<(), String> {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    if *REGISTERED.get_or_init(|| unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = WndClassExW {
            size: std::mem::size_of::<WndClassExW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            wnd_proc: Some(window_proc),
            cls_extra: 0,
            wnd_extra: 0,
            instance,
            icon: std::ptr::null_mut(),
            cursor: std::ptr::null_mut(),
            background: std::ptr::null_mut(),
            menu_name: std::ptr::null(),
            class_name: CLASS_NAME.as_ptr(),
            icon_sm: std::ptr::null_mut(),
        };
        RegisterClassExW(&class) != 0
    }) {
        Ok(())
    } else {
        Err("No se pudo registrar la ventana Win32 para plugins".into())
    }
}

pub struct HostWindow {
    hwnd: HWND,
}

impl HostWindow {
    pub fn open(title: &str, width: u32, height: u32) -> Result<Self, String> {
        register_class()?;
        let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                CLASS_NAME.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                100,
                100,
                width.clamp(100, 8192) as i32,
                height.clamp(80, 8192) as i32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null_mut(),
            )
        };
        if hwnd.is_null() {
            return Err("Windows no pudo crear la ventana del plugin".into());
        }
        unsafe { ShowWindow(hwnd, SW_SHOW) };
        Ok(Self { hwnd })
    }

    pub fn handle(&self) -> HWND {
        self.hwnd
    }

    pub fn alive(&mut self) -> bool {
        let mut message = Msg::default();
        unsafe {
            while PeekMessageW(&mut message, self.hwnd, 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            IsWindow(self.hwnd) != 0
        }
    }

    pub fn resize(&self, width: u32, height: u32) {
        unsafe {
            SetWindowPos(
                self.hwnd,
                std::ptr::null_mut(),
                0,
                0,
                width.clamp(100, 8192) as i32,
                height.clamp(80, 8192) as i32,
                SWP_NOMOVE | SWP_NOZORDER,
            );
        }
    }

    pub fn destroy(&self) {
        if unsafe { IsWindow(self.hwnd) } != 0 {
            unsafe { DestroyWindow(self.hwnd) };
        }
    }
}

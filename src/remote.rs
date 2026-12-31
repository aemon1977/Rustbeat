//! Plugins CLAP en un proceso aparte (solo efectos, solo Unix por ahora). Rustbeat se vuelve a lanzar a sí
//! mismo con `--plugin-host`; el hijo carga el plugin y habla con la aplicación por dos socketpair:
//! fd 3 = control (abrir ventana, estado, parámetros cambiados desde la ventana) y fd 4 = audio (un bloque de
//! 64 frames por petición, de forma síncrona: no añade latencia). Si el hijo muere o se cuelga, el efecto
//! deja pasar la señal sin procesar y la aplicación sigue viva.
//! Activado por defecto en Linux; `RUSTBEAT_ISOLATE=0` lo apaga. En Windows usa un socket TCP de bucle local y está desactivado salvo `RUSTBEAT_ISOLATE=1`.

use crate::instrument::PluginTransport;
use crate::model::{PluginParam, PluginRef};
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd};
#[cfg(unix)]
use std::os::unix::net::UnixStream as Stream;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(windows)]
use std::net::TcpStream as Stream;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const BLOCK: usize = 64;
/// Un plugin que tarda más que esto en un bloque (1,45 ms de presupuesto) se da por colgado
const AUDIO_DEADLINE_MS: i32 = 150;
/// Fuera de tiempo real solo se da por colgado un plugin tras este plazo por bloque
const OFFLINE_DEADLINE_MS: i32 = 20_000;
/// Peticiones de control (abrir ventana, guardar estado…)
const CONTROL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

/// Activado por defecto en Linux y Windows; `RUSTBEAT_ISOLATE=0` lo apaga. Los tests lo dejan apagado salvo que lo pidan.
pub fn enabled() -> bool {
    match std::env::var_os("RUSTBEAT_ISOLATE") {
        Some(v) => v == "1",
        None => !cfg!(test),
    }
}

// ---- transporte: socket Unix en Linux, TCP de bucle local en Windows ----

#[derive(PartialEq)]
enum Wait {
    Ready,
    Timeout,
    Closed,
}

/// Espera hasta `ms` a que haya algo que leer (o que el otro lado cierre)
#[cfg(unix)]
fn wait_readable(stream: &Stream, ms: i32) -> Wait {
    let mut fd = libc::pollfd { fd: stream.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    // SAFETY: `fd` es una estructura válida y solo se pasa un descriptor
    let n = unsafe { libc::poll(&mut fd, 1, ms) };
    if n <= 0 {
        Wait::Timeout
    } else if fd.revents & libc::POLLIN != 0 {
        Wait::Ready
    } else {
        Wait::Closed
    }
}

#[cfg(windows)]
fn wait_readable(stream: &Stream, ms: i32) -> Wait {
    stream.set_read_timeout(Some(std::time::Duration::from_millis(ms as u64))).ok();
    match stream.peek(&mut [0u8; 1]) {
        Ok(0) => Wait::Closed,
        Ok(_) => Wait::Ready,
        Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Wait::Timeout,
        Err(_) => Wait::Closed,
    }
}

/// Tras `wait_readable` el mensaje entero se lee sin plazo corto
fn clear_timeout(stream: &Stream) {
    #[cfg(windows)]
    stream.set_read_timeout(None).ok();
    #[cfg(unix)]
    let _ = stream;
}

#[cfg(unix)]
fn connect_child(command: &mut Command) -> Result<(Stream, Stream, Child), String> {
    let (ctl_parent, ctl_child) = Stream::pair().map_err(|e| e.to_string())?;
    let (aud_parent, aud_child) = Stream::pair().map_err(|e| e.to_string())?;
    let (c, a) = (ctl_child.as_raw_fd(), aud_child.as_raw_fd());
    // SAFETY: solo se llama a dup2 entre el fork y el exec
    unsafe {
        command.pre_exec(move || {
            // dup2 a un descriptor distinto quita CLOEXEC; los dos pasan por fds intermedios altos para no pisarse
            let (hc, ha) = (libc::fcntl(c, libc::F_DUPFD, 10), libc::fcntl(a, libc::F_DUPFD, 10));
            if hc < 0 || ha < 0 || libc::dup2(hc, 3) < 0 || libc::dup2(ha, 4) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            libc::close(hc);
            libc::close(ha);
            #[cfg(target_os = "linux")]
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    let child = command.spawn().map_err(|e| format!("No se pudo lanzar el proceso del plugin: {e}"))?;
    Ok((ctl_parent, aud_parent, child))
}

/// En Windows no hay socketpair ni descriptores heredables sencillos: el hijo se conecta dos veces
/// (control y audio) a un puerto de 127.0.0.1 y se identifica con un token que solo conoce el padre.
#[cfg(windows)]
fn connect_child(command: &mut Command) -> Result<(Stream, Stream, Child), String> {
    use std::hash::{BuildHasher, Hasher};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let mut token = String::new();
    for _ in 0..2 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u32(std::process::id());
        token.push_str(&format!("{:016x}", h.finish()));
    }
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.env(ADDR_VAR, format!("{port}:{token}")).creation_flags(CREATE_NO_WINDOW);
    let mut child = command.spawn().map_err(|e| format!("No se pudo lanzar el proceso del plugin: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let started = std::time::Instant::now();
    let (mut ctl, mut aud) = (None, None);
    while ctl.is_none() || aud.is_none() {
        if started.elapsed() > std::time::Duration::from_secs(15) || matches!(child.try_wait(), Ok(Some(_))) {
            let _ = child.kill();
            return Err("El proceso del plugin no llegó a conectarse".into());
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false).ok();
                stream.set_nodelay(true).ok();
                stream.set_read_timeout(Some(std::time::Duration::from_secs(2))).ok();
                let mut hello = [0u8; 33];
                if stream.read_exact(&mut hello).is_err() || hello[..32] != *token.as_bytes() {
                    continue; // otro proceso local que se asomó al puerto: se ignora
                }
                match hello[32] {
                    0 => ctl = Some(stream),
                    1 => aud = Some(stream),
                    _ => {}
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(std::time::Duration::from_millis(2)),
            Err(e) => {
                let _ = child.kill();
                return Err(e.to_string());
            }
        }
    }
    Ok((ctl.unwrap(), aud.unwrap(), child))
}

#[cfg(windows)]
const ADDR_VAR: &str = "RUSTBEAT_PLUGIN_ADDR";

/// Lado del hijo: los dos canales que le dejó la aplicación
fn child_streams() -> Result<(Stream, Stream), String> {
    #[cfg(unix)]
    {
        // SAFETY: la aplicación entrega estos dos descriptores heredados
        Ok(unsafe { (Stream::from_raw_fd(3), Stream::from_raw_fd(4)) })
    }
    #[cfg(windows)]
    {
        let addr = std::env::var(ADDR_VAR).map_err(|_| "falta la dirección de la aplicación")?;
        let (port, token) = addr.split_once(':').ok_or("dirección mal formada")?;
        let connect = |role: u8| -> Result<Stream, String> {
            let mut stream = Stream::connect(("127.0.0.1", port.parse::<u16>().map_err(|e| e.to_string())?)).map_err(|e| e.to_string())?;
            stream.set_nodelay(true).ok();
            let mut hello = token.as_bytes().to_vec();
            hello.push(role);
            stream.write_all(&hello).map_err(|e| e.to_string())?;
            Ok(stream)
        };
        Ok((connect(0)?, connect(1)?))
    }
}

// ---- codificación mínima ----

fn put_str(out: &mut Vec<u8>, s: &str) {
    out.extend((s.len() as u32).to_le_bytes());
    out.extend(s.as_bytes());
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> std::io::Result<&[u8]> {
        if self.0.len() < n {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }
    fn u32(&mut self) -> std::io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f64(&mut self) -> std::io::Result<f64> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn str(&mut self) -> std::io::Result<String> {
        let n = self.u32()? as usize;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

/// Mensaje de control: u32 de longitud + cuerpo (el primer byte es la operación o el estado)
fn send_message(stream: &mut Stream, body: &[u8]) -> std::io::Result<()> {
    let mut frame = (body.len() as u32).to_le_bytes().to_vec();
    frame.extend(body);
    stream.write_all(&frame)
}

fn read_message(stream: &mut Stream) -> std::io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    stream.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > 64 << 20 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0u8; len];
    stream.read_exact(&mut body)?;
    Ok(body)
}

// ---- lado de la aplicación ----

const OP_OPEN_GUI: u8 = 1;
const OP_CLOSE_GUI: u8 = 2;
const OP_TICK: u8 = 3;
const OP_SAVE_STATE: u8 = 4;

const PAIRS: usize = 32;
const MAX_CMDS: usize = 64;
const CMD_BYTES: usize = 12;
const FRAME_LEN: usize = 4 + PAIRS * 12 + 1 + 8 * 4 + 2 + 2 + 4 + 4 + MAX_CMDS * CMD_BYTES + 2 * BLOCK * 4;
const REPLY_LEN: usize = 1 + 4 + 2 * BLOCK * 4;

const KIND_EFFECT: u8 = 0;
const KIND_INSTRUMENT: u8 = 1;

/// Orden para un instrumento remoto (se envía junto al siguiente bloque, en el mismo orden)
#[derive(Clone, Copy)]
pub struct Cmd {
    op: u8,
    data: [u8; 3],
    velocity: f32,
    hold: u32,
}

const CMD_NOTE_ON: u8 = 1;
const CMD_RELEASE_LIVE: u8 = 2;
const CMD_RELEASE_ALL: u8 = 3;
const CMD_MIDI: u8 = 4;
const CMD_NOTE_EXPRESSION: u8 = 5;
const CMD_RESET: u8 = 6;

/// Mitad de audio: vive en el hilo de audio dentro del `Processor` o del instrumento
pub struct RemoteAudio {
    sock: Stream,
    dead: Arc<AtomicBool>,
    sent: Vec<(u32, f64)>,
    cmds: Vec<Cmd>,
    held: u32,
    deadline_ms: i32,
}

impl RemoteAudio {
    /// Para exportar y congelar: no hay tiempo real, un plugin lento puede tardar lo que necesite
    pub fn set_offline(&mut self) {
        self.deadline_ms = OFFLINE_DEADLINE_MS;
    }

    pub fn is_dead(&self) -> bool {
        self.dead.load(Ordering::Relaxed)
    }

    /// Un bloque de efecto de ida y vuelta. `false` si el hijo murió o se pasó del plazo (ya no se volverá a usar).
    /// Los efectos no tocan notas, pero sí pueden tener alguna orden pendiente (p. ej. `reset()`),
    /// así que hay que drenar `self.cmds` igual que hace `render()` para los instrumentos, o si
    /// no nunca llegarían al otro lado. A diferencia de `render()`, aquí no se puede mandar un
    /// marco solo-de-órdenes sin audio real (cada marco lleva un bloque de entrada que hay que
    /// procesar sí o sí): con como mucho un `reset()` a la vez nunca hace falta más de un envío.
    pub fn run(
        &mut self,
        params: &[PluginParam],
        transport: Option<PluginTransport>,
        input: &[[f32; BLOCK]; 2],
        output: &mut [[f32; BLOCK]; 2],
    ) -> bool {
        let n = self.cmds.len().min(MAX_CMDS);
        self.exchange(params, transport, Some(input), BLOCK as u32, n, output).is_some()
    }

    /// Un bloque de instrumento (`frames` ≤ 64) con las órdenes acumuladas. `false` si el hijo ya no está.
    pub fn render(
        &mut self,
        params: &[PluginParam],
        transport: Option<PluginTransport>,
        frames: usize,
        output: &mut [[f32; BLOCK]; 2],
    ) -> bool {
        // más órdenes de las que caben en un marco: se mandan antes, sin generar audio
        let mut scratch = [[0.0f32; BLOCK]; 2];
        while self.cmds.len() > MAX_CMDS {
            if self.exchange(params, transport, None, 0, MAX_CMDS, &mut scratch).is_none() {
                return false;
            }
        }
        let n = self.cmds.len();
        self.exchange(params, transport, None, frames.min(BLOCK) as u32, n, output).is_some()
    }

    pub fn push_cmd(&mut self, op: u8, data: [u8; 3], velocity: f32, hold: u32) {
        if self.cmds.len() < self.cmds.capacity() {
            self.cmds.push(Cmd { op, data, velocity, hold });
        }
    }

    pub fn note_on(&mut self, key: u8, velocity: f32, hold: usize) {
        self.push_cmd(CMD_NOTE_ON, [key, 0, 0], velocity, hold as u32);
        self.held += 1;
    }
    pub fn release_live(&mut self, key: u8) {
        self.push_cmd(CMD_RELEASE_LIVE, [key, 0, 0], 0.0, 0);
    }
    pub fn release_all(&mut self) {
        self.push_cmd(CMD_RELEASE_ALL, [0; 3], 0.0, 0);
    }
    pub fn midi(&mut self, data: [u8; 3]) {
        self.push_cmd(CMD_MIDI, data, 0.0, 0);
    }
    pub fn note_expression(&mut self, key: u8, kind: u8, value: f32) {
        self.push_cmd(CMD_NOTE_EXPRESSION, [key, kind, 0], value, 0);
    }
    /// Reinicia el estado interno del plugin («Reiniciar plugins en transporte»)
    pub fn reset(&mut self) {
        self.push_cmd(CMD_RESET, [0; 3], 0.0, 0);
    }
    /// Notas que el plugin tiene sonando según su última respuesta (más las recién enviadas)
    pub fn held_notes(&self) -> usize {
        self.held as usize
    }

    fn exchange(
        &mut self,
        params: &[PluginParam],
        transport: Option<PluginTransport>,
        input: Option<&[[f32; BLOCK]; 2]>,
        frames: u32,
        ncmds: usize,
        output: &mut [[f32; BLOCK]; 2],
    ) -> Option<()> {
        if self.is_dead() {
            return None;
        }
        // sin reservas en el caso normal: el búfer es fijo salvo cuando cambian parámetros
        let mut changed: [(u32, f64); PAIRS] = [(0, 0.0); PAIRS];
        let mut n = 0;
        for (k, p) in params.iter().enumerate() {
            if self.sent.get(k) == Some(&(p.id, p.value)) {
                continue;
            }
            if n == changed.len() {
                break; // el resto en el siguiente bloque
            }
            changed[n] = (p.id, p.value);
            n += 1;
            if let Some(slot) = self.sent.get_mut(k) {
                *slot = (p.id, p.value);
            } else if self.sent.len() == k {
                self.sent.push((p.id, p.value)); // ponytail: solo asigna al primer envío de cada parámetro
            }
        }
        let mut frame = [0u8; FRAME_LEN];
        let mut at = 0;
        let mut put = |bytes: &[u8]| {
            frame[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len();
        };
        put(&(n as u32).to_le_bytes());
        for (id, value) in &changed {
            put(&id.to_le_bytes());
            put(&value.to_le_bytes());
        }
        put(&[transport.is_some() as u8]);
        let t = transport.unwrap_or(PluginTransport {
            bpm: 120.0,
            beats: 0.0,
            seconds: 0.0,
            sample_rate: 44100.0,
            beats_per_bar: 4,
            playing: false,
            recording: false,
        });
        for v in [t.bpm, t.beats, t.seconds, t.sample_rate] {
            put(&v.to_le_bytes());
        }
        put(&t.beats_per_bar.to_le_bytes());
        put(&[t.playing as u8, t.recording as u8]);
        put(&frames.to_le_bytes());
        put(&(ncmds as u32).to_le_bytes());
        for k in 0..MAX_CMDS {
            let c = self.cmds.get(k).filter(|_| k < ncmds).copied().unwrap_or(Cmd { op: 0, data: [0; 3], velocity: 0.0, hold: 0 });
            put(&[c.op, c.data[0], c.data[1], c.data[2]]);
            put(&c.velocity.to_le_bytes());
            put(&c.hold.to_le_bytes());
        }
        for c in 0..2 {
            for i in 0..BLOCK {
                put(&input.map_or(0.0, |inp| inp[c][i]).to_le_bytes());
            }
        }
        debug_assert_eq!(at, FRAME_LEN);
        self.cmds.drain(..ncmds);
        if self.sock.write_all(&frame).is_err() || !self.wait_readable() {
            self.dead.store(true, Ordering::Relaxed);
            return None;
        }
        let mut reply = [0u8; REPLY_LEN];
        if self.sock.read_exact(&mut reply).is_err() || reply[0] != 0 {
            self.dead.store(true, Ordering::Relaxed);
            return None;
        }
        self.held = u32::from_le_bytes(reply[1..5].try_into().unwrap()) + self.cmds.iter().filter(|c| c.op == CMD_NOTE_ON).count() as u32;
        for (c, channel) in output.iter_mut().enumerate() {
            for (i, v) in channel.iter_mut().enumerate() {
                let o = 5 + (c * BLOCK + i) * 4;
                *v = f32::from_le_bytes(reply[o..o + 4].try_into().unwrap());
            }
        }
        Some(())
    }

    fn wait_readable(&self) -> bool {
        wait_readable(&self.sock, self.deadline_ms) == Wait::Ready
    }
}

/// Mitad de control: vive en el hilo de la interfaz (dentro del `Rack`)
pub struct RemoteControl {
    ctl: Stream,
    child: Option<Child>,
    dead: Arc<AtomicBool>,
    pub name: String,
    pub gui_open: bool,
    /// Parámetros y estado que el plugin declaró al cargarse
    params: Vec<PluginParam>,
    state: Option<String>,
}

/// Qué ha cambiado en la ventana del plugin desde la última vez
pub struct TickResult {
    pub closed: bool,
    pub params: Vec<(u32, f64)>,
}

/// Carga el plugin en un proceso aparte solo para leer sus parámetros y estado (al añadirlo a un proyecto).
/// Si falla al cargarse, el plugin queda bloqueado igual que cuando falla al usarse.
pub fn discover(plugin: &PluginRef, sample_rate: f32, instrument: bool) -> Result<(Vec<PluginParam>, Option<String>), String> {
    let kind = if instrument { KIND_INSTRUMENT } else { KIND_EFFECT };
    let (control, _audio, _) = spawn(plugin, sample_rate, kind)?;
    Ok((control.params.clone(), control.state.clone()))
}

/// Lanza el proceso hijo con el plugin cargado. Devuelve las dos mitades y la latencia propia del plugin.
pub fn spawn_effect(
    plugin: &PluginRef,
    sample_rate: f32,
) -> Result<(RemoteControl, RemoteAudio, usize), String> {
    spawn(plugin, sample_rate, KIND_EFFECT)
}

pub fn spawn_instrument(
    plugin: &PluginRef,
    sample_rate: f32,
) -> Result<(RemoteControl, RemoteAudio, usize), String> {
    spawn(plugin, sample_rate, KIND_INSTRUMENT)
}

fn spawn(
    plugin: &PluginRef,
    sample_rate: f32,
    kind: u8,
) -> Result<(RemoteControl, RemoteAudio, usize), String> {
    let mut exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if cfg!(test) {
        // El ejecutable de pruebas suele estar en target/release/deps y el programa un nivel más arriba;
        // con `build-dir` separado (cargo reciente) no es así, y se busca en target/ del proyecto.
        let name = std::path::Path::new("rustbeat").with_extension(std::env::consts::EXE_EXTENSION);
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        let candidates = [
            exe.parent().and_then(|d| d.parent()).map(|d| d.join(&name)),
            Some(manifest.join("release").join(&name)),
            Some(manifest.join("debug").join(&name)),
        ];
        // ponytail: hace falta haber compilado el programa (`cargo build --release`); `cargo test` solo compila el de pruebas
        exe = candidates.into_iter().flatten().find(|p| p.exists()).ok_or("no se encuentra el ejecutable rustbeat: compílalo con cargo build")?;
    }
    let mut command = Command::new(exe);
    command
        .arg("--plugin-host")
        .env("RUSTBEAT_PLUGIN_HOST", "1")
        .env("RUSTBEAT_CHILD", "1")
        .stdin(Stdio::null());
    let (mut ctl_parent, aud_parent, child) = connect_child(&mut command)?;
    #[cfg(windows)]
    {
        aud_parent.set_nodelay(true).ok();
        ctl_parent.set_nodelay(true).ok();
    }
    ctl_parent.set_read_timeout(Some(CONTROL_TIMEOUT)).ok();
    ctl_parent.set_write_timeout(Some(CONTROL_TIMEOUT)).ok();
    let dead = Arc::new(AtomicBool::new(false));
    let mut control = RemoteControl {
        ctl: ctl_parent.try_clone().map_err(|e| e.to_string())?,
        child: Some(child),
        dead: dead.clone(),
        name: plugin.name.clone(),
        gui_open: false,
        params: Vec::new(),
        state: None,
    };
    let mut init = vec![kind];
    put_str(&mut init, &plugin.path);
    put_str(&mut init, &plugin.id);
    init.extend(sample_rate.to_le_bytes());
    put_str(&mut init, plugin.state.as_deref().unwrap_or(""));
    init.push(plugin.state.is_some() as u8);
    init.extend((plugin.params.len() as u32).to_le_bytes());
    for p in &plugin.params {
        init.extend(p.id.to_le_bytes());
    }
    let reply = send_message(&mut ctl_parent, &init)
        .and_then(|_| read_message(&mut ctl_parent))
        .map_err(|_| {
            // murió o se colgó al cargar: no se vuelve a intentar sola
            control.kill();
            crate::guard::block(&plugin.path);
            format!("{} cerró su proceso al cargarse y queda bloqueado", plugin.name)
        })?;
    let mut r = Reader(&reply);
    let io = |e: std::io::Error| e.to_string();
    if r.take(1).map_err(io)?.first() != Some(&0) {
        return Err(r.str().unwrap_or_else(|_| "error desconocido".into()));
    }
    let latency = r.u32().map_err(io)? as usize;
    let count = r.u32().map_err(io)?;
    for _ in 0..count {
        let id = r.u32().map_err(io)?;
        let name = r.str().map_err(io)?;
        let (min, max, value) = (r.f64().map_err(io)?, r.f64().map_err(io)?, r.f64().map_err(io)?);
        let stepped = r.take(1).map_err(io)?[0] != 0;
        control.params.push(PluginParam { id, name, min, max, value, stepped });
    }
    let has_state = r.take(1).map_err(io)?[0] != 0;
    let state = r.str().map_err(io)?;
    control.state = has_state.then_some(state);
    aud_parent.set_nonblocking(false).ok();
    let audio = RemoteAudio { sock: aud_parent, dead, sent: Vec::new(), cmds: Vec::with_capacity(256), held: 0, deadline_ms: AUDIO_DEADLINE_MS };
    Ok((control, audio, latency))
}

impl RemoteControl {
    pub fn is_dead(&self) -> bool {
        self.dead.load(Ordering::Relaxed)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    fn request(&mut self, body: &[u8]) -> Result<Vec<u8>, String> {
        if self.is_dead() {
            return Err(format!("El proceso de {} ya no existe", self.name));
        }
        send_message(&mut self.ctl, body)
            .and_then(|_| read_message(&mut self.ctl))
            .map_err(|_| {
                self.dead.store(true, Ordering::Relaxed);
                format!("{} dejó de responder", self.name)
            })
    }

    pub fn open_gui(&mut self, title: &str, plugin_id: &str) -> Result<(), String> {
        let mut body = vec![OP_OPEN_GUI];
        put_str(&mut body, title);
        let before = self.is_dead();
        let reply = self.request(&body).inspect_err(|_| {
            if !before {
                crate::guard::block(&format!("id:{plugin_id}"));
            }
        })?;
        let mut r = Reader(&reply);
        if r.take(1).map_err(|e| e.to_string())?.first() != Some(&0) {
            return Err(r.str().unwrap_or_default());
        }
        self.gui_open = true;
        Ok(())
    }

    pub fn close_gui(&mut self) {
        if self.gui_open {
            let _ = self.request(&[OP_CLOSE_GUI]);
            self.gui_open = false;
        }
    }

    pub fn tick(&mut self) -> TickResult {
        let Ok(reply) = self.request(&[OP_TICK]) else {
            return TickResult { closed: true, params: Vec::new() };
        };
        let mut r = Reader(&reply);
        let mut parse = || -> std::io::Result<TickResult> {
            let closed = r.take(1)?[0] != 0;
            let n = r.u32()?;
            let mut params = Vec::new();
            for _ in 0..n {
                params.push((r.u32()?, r.f64()?));
            }
            Ok(TickResult { closed, params })
        };
        parse().unwrap_or(TickResult { closed: true, params: Vec::new() })
    }

    pub fn save_state(&mut self, params: &[PluginParam]) -> Option<String> {
        let mut body = vec![OP_SAVE_STATE];
        body.extend((params.len() as u32).to_le_bytes());
        for p in params {
            body.extend(p.id.to_le_bytes());
            body.extend(p.value.to_le_bytes());
        }
        let reply = self.request(&body).ok()?;
        let mut r = Reader(&reply);
        (r.take(1).ok()?[0] == 1).then(|| r.str().ok()).flatten()
    }

    /// PID real del proceso aparte: para reconocer su ventana de editor como "nuestra" al mirar
    /// el foco real del sistema operativo (ver `Rack::is_our_window` / «cierre automático»).
    pub fn pid(&self) -> u32 {
        self.child.as_ref().map_or(0, |c| c.id())
    }

    #[cfg(test)]
    pub fn kill_for_test(&mut self) {
        self.kill();
    }

    pub fn kill(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for RemoteControl {
    fn drop(&mut self) {
        // al cerrar el socket de control el hijo sale solo; si no lo hace en 2 s, se mata (en otro hilo)
        let Some(mut child) = self.child.take() else { return };
        let _ = self.ctl.shutdown(std::net::Shutdown::Both);
        std::thread::spawn(move || {
            for _ in 0..40 {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
    }
}

// ---- lado del proceso hijo ----

/// Punto de entrada de `rustbeat --plugin-host`. No vuelve.
pub fn host_main() -> ! {
    // lo que el plugin escriba por stdout no debe mezclarse con nada nuestro
    #[cfg(unix)]
    // SAFETY: descriptores estándar válidos
    unsafe {
        libc::dup2(2, 1)
    };
    crate::xerr::install();
    let (mut ctl, aud) = match child_streams() {
        Ok(streams) => streams,
        Err(e) => {
            eprintln!("Proceso de plugin: {e}");
            std::process::exit(1)
        }
    };
    let code = match host_run(&mut ctl, aud) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("Proceso de plugin: {e}");
            1
        }
    };
    std::process::exit(code)
}

/// Lo que el proceso hijo hace con cada bloque de audio, según el tipo de plugin
enum Engine {
    ClapEffect(crate::clap_host::Processor, crate::model::MixerEffect),
    ClapInstrument(crate::clap_instrument::Instrument, PluginRef),
    VstEffect(crate::vst3_fx::Effect, PluginRef),
    VstInstrument(crate::vst3_fx::Instrument, PluginRef),
}

/// Un marco de audio ya leído de la tubería
struct Parsed {
    changed: Vec<(u32, f64)>,
    transport: Option<PluginTransport>,
    frames: usize,
    cmds: Vec<(u8, [u8; 3], f32, u32)>,
    input: [[f32; BLOCK]; 2],
}

fn parse_frame(buf: &[u8]) -> Parsed {
    let u32_at = |o: usize| u32::from_le_bytes(buf[o..o + 4].try_into().unwrap());
    let f64_at = |o: usize| f64::from_le_bytes(buf[o..o + 8].try_into().unwrap());
    let n = (u32_at(0) as usize).min(PAIRS);
    let changed = (0..n).map(|k| (u32_at(4 + k * 12), f64_at(8 + k * 12))).collect();
    let t = 4 + PAIRS * 12;
    let transport = (buf[t] != 0).then(|| PluginTransport {
        bpm: f64_at(t + 1),
        beats: f64_at(t + 9),
        seconds: f64_at(t + 17),
        sample_rate: f64_at(t + 25),
        beats_per_bar: u16::from_le_bytes(buf[t + 33..t + 35].try_into().unwrap()),
        playing: buf[t + 35] != 0,
        recording: buf[t + 36] != 0,
    });
    let frames = u32_at(t + 37) as usize;
    let ncmds = (u32_at(t + 41) as usize).min(MAX_CMDS);
    let cmds_at = t + 45;
    let cmds = (0..ncmds)
        .map(|k| {
            let o = cmds_at + k * CMD_BYTES;
            (
                buf[o],
                [buf[o + 1], buf[o + 2], buf[o + 3]],
                f32::from_le_bytes(buf[o + 4..o + 8].try_into().unwrap()),
                u32_at(o + 8),
            )
        })
        .collect();
    let input_at = cmds_at + MAX_CMDS * CMD_BYTES;
    let mut input = [[0f32; BLOCK]; 2];
    for (c, channel) in input.iter_mut().enumerate() {
        for (i, v) in channel.iter_mut().enumerate() {
            let o = input_at + (c * BLOCK + i) * 4;
            *v = f32::from_le_bytes(buf[o..o + 4].try_into().unwrap());
        }
    }
    Parsed { changed, transport, frames, cmds, input }
}

impl Engine {
    fn params_mut(&mut self) -> Option<&mut Vec<PluginParam>> {
        match self {
            Self::ClapEffect(_, fx) => fx.plugin.as_mut().map(|p| &mut p.params),
            Self::ClapInstrument(_, p) | Self::VstEffect(_, p) | Self::VstInstrument(_, p) => Some(&mut p.params),
        }
    }

    /// Procesa un marco. Devuelve (todo bien, notas sonando, salida).
    fn step(&mut self, frame: &Parsed) -> (bool, u32, [[f32; BLOCK]; 2]) {
        let mut out = [[0f32; BLOCK]; 2];
        let mut held = 0u32;
        let mut ok = true;
        match self {
            Self::ClapEffect(processor, fx) => {
                if let Some(t) = frame.transport {
                    processor.set_transport(t);
                }
                if frame.cmds.iter().any(|c| c.0 == CMD_RESET) {
                    processor.reset();
                }
                match processor.run_block(fx, &frame.input) {
                    Some(o) => out = o,
                    None => ok = false,
                }
            }
            Self::VstEffect(effect, plugin) => {
                if let Some(t) = frame.transport {
                    effect.set_transport(t);
                }
                if frame.cmds.iter().any(|c| c.0 == CMD_RESET) {
                    effect.reset();
                }
                ok = effect.run(Some(plugin), &frame.input, &mut out);
            }
            Self::ClapInstrument(instrument, plugin) => {
                if let Some(t) = frame.transport {
                    instrument.set_transport(t);
                }
                for &(op, data, velocity, hold) in &frame.cmds {
                    match op {
                        CMD_NOTE_ON => instrument.note_on(data[0], velocity, hold as usize),
                        CMD_RELEASE_LIVE => instrument.release_live(data[0]),
                        CMD_RELEASE_ALL => instrument.release_all(),
                        CMD_MIDI => instrument.midi(data),
                        CMD_NOTE_EXPRESSION => instrument.note_expression(data[0], data[1], velocity as f64),
                        CMD_RESET => instrument.reset(),
                        _ => {}
                    }
                }
                if frame.frames > 0 {
                    out = *instrument.render(plugin, frame.frames);
                }
                held = instrument.held_notes() as u32;
            }
            Self::VstInstrument(instrument, plugin) => {
                if let Some(t) = frame.transport {
                    instrument.set_transport(t);
                }
                for &(op, data, velocity, hold) in &frame.cmds {
                    match op {
                        CMD_NOTE_ON => instrument.note_on(data[0], velocity, hold as usize),
                        CMD_RELEASE_LIVE => instrument.release_live(data[0]),
                        CMD_RELEASE_ALL => instrument.release_all(),
                        CMD_MIDI => instrument.midi(data),
                        CMD_RESET => instrument.reset(),
                        _ => {}
                    }
                }
                if frame.frames > 0 {
                    out = *instrument.render(plugin, frame.frames);
                }
                held = instrument.held_notes() as u32;
            }
        }
        (ok, held, out)
    }
}

/// Parte del plugin que vive en el hilo principal del hijo: ventana, estado y parámetros movidos en ella
enum Main {
    Clap {
        instance: clack_host::prelude::PluginInstance<crate::clap_host::Host>,
        window: Option<crate::clap_gui::PluginWindow>,
        seen: std::collections::HashMap<u32, f64>,
        ids: Vec<u32>,
    },
    Vst {
        control: crate::vst3_fx::Control,
        reference: PluginRef,
        window: Option<crate::vst3_gui::PluginWindow>,
        pending: std::collections::HashMap<u32, f64>,
    },
}

impl Main {
    /// Se llama en cada vuelta del bucle (cada ~15 ms)
    fn idle(&mut self) {
        match self {
            Self::Clap { instance, .. } => crate::clap_host::run_timers(instance),
            Self::Vst { control, reference, window, pending } => {
                if window.is_some() {
                    let before: Vec<f64> = reference.params.iter().map(|p| p.value).collect();
                    control.tick(reference);
                    for (p, old) in reference.params.iter().zip(before) {
                        if p.value != old {
                            pending.insert(p.id, p.value);
                        }
                    }
                }
            }
        }
    }

    fn open_gui(&mut self, title: &str) -> Result<(), String> {
        match self {
            Self::Clap { instance, window, seen, .. } => {
                if let Some(old) = window.take() {
                    crate::clap_host::close_gui(old, instance);
                }
                *window = Some(crate::clap_host::open_gui(instance, title)?);
                seen.clear();
            }
            Self::Vst { control, window, pending, .. } => {
                *window = None;
                let target = crate::clap_host::Target::Effect(0, String::new());
                *window = Some(crate::vst3_gui::PluginWindow::open(target, control.clone(), title)?);
                pending.clear();
            }
        }
        Ok(())
    }

    fn close_gui(&mut self) {
        match self {
            Self::Clap { instance, window, .. } => {
                if let Some(w) = window.take() {
                    crate::clap_host::close_gui(w, instance);
                }
            }
            Self::Vst { window, .. } => *window = None,
        }
    }

    /// (ventana cerrada, parámetros que cambiaron en ella)
    fn tick(&mut self) -> (bool, Vec<(u32, f64)>) {
        match self {
            Self::Clap { instance, window, seen, ids } => {
                let mut closed = window.is_none();
                let mut changes = Vec::new();
                if let Some(mut w) = window.take() {
                    let (gui_closed, resize) = crate::clap_host::gui_events(instance);
                    if gui_closed || !w.alive(resize) {
                        crate::clap_host::close_gui(w, instance);
                        closed = true;
                    } else {
                        for (id, value) in crate::clap_host::current_param_values(instance, ids) {
                            if seen.insert(id, value).is_some_and(|old| old != value) {
                                changes.push((id, value));
                            }
                        }
                        *window = Some(w);
                    }
                }
                (closed, changes)
            }
            Self::Vst { window, pending, .. } => {
                let mut closed = window.is_none();
                if let Some(mut w) = window.take() {
                    if w.alive() {
                        *window = Some(w);
                    } else {
                        closed = true;
                    }
                }
                (closed, pending.drain().collect())
            }
        }
    }

    fn save_state(&mut self, params: &[(u32, f64)]) -> Option<String> {
        match self {
            Self::Clap { instance, .. } => crate::clap_host::save_state_of(instance),
            Self::Vst { control, reference, .. } => {
                for (id, value) in params {
                    if let Some(p) = reference.params.iter_mut().find(|p| p.id == *id) {
                        p.value = *value;
                    }
                }
                control.capture(reference).ok()
            }
        }
    }
}

fn host_run(ctl: &mut Stream, mut aud: Stream) -> Result<(), String> {
    use crate::clap_host as host;
    use crate::model::{EffectType, MixerEffect};
    let e2s = |e: std::io::Error| e.to_string();
    let init = read_message(ctl).map_err(e2s)?;
    let mut r = Reader(&init);
    let kind = r.take(1).map_err(e2s)?[0];
    let (path, id) = (r.str().map_err(e2s)?, r.str().map_err(e2s)?);
    let sample_rate = f32::from_le_bytes(r.take(4).map_err(e2s)?.try_into().unwrap());
    let state = r.str().map_err(e2s)?;
    let has_state = r.take(1).map_err(e2s)?[0] != 0;
    let state = has_state.then_some(state.as_str());
    let reference = |params: Vec<PluginParam>| PluginRef {
        path: path.clone(),
        id: id.clone(),
        name: String::new(),
        params,
        state: state.map(String::from),
    };
    let instrument = kind == KIND_INSTRUMENT;
    let vst_main = |control: crate::vst3_fx::Control, plugin: &PluginRef| Main::Vst {
        control,
        reference: plugin.clone(),
        window: None,
        pending: Default::default(),
    };
    let loaded: Result<(Main, Engine, usize, Vec<PluginParam>, Option<String>), String> = if crate::vst3_fx::is_vst3(&path) && instrument {
        crate::vst3_fx::Instrument::load(&reference(Vec::new()), sample_rate).map(|vst| {
            let plugin = reference(vst.params());
            let latency = vst.latency_samples();
            let captured = vst.control().capture(&plugin).ok();
            (vst_main(vst.control(), &plugin), Engine::VstInstrument(vst, plugin.clone()), latency, plugin.params, captured)
        })
    } else if crate::vst3_fx::is_vst3(&path) {
        crate::vst3_fx::Effect::load_state(std::path::Path::new(&path), sample_rate, false, state).map(|effect| {
            let plugin = reference(effect.params());
            let latency = effect.latency_samples();
            (vst_main(effect.control(), &plugin), Engine::VstEffect(effect, plugin.clone()), latency, plugin.params, None)
        })
    } else if kind == KIND_EFFECT {
        host::instantiate(std::path::Path::new(&path), &id, sample_rate, state).map(|(instance, processor, params)| {
            let latency = processor.latency_samples().saturating_sub(BLOCK);
            let ids: Vec<u32> = params.iter().map(|p| p.id).collect();
            let mut fx = MixerEffect::new(0, EffectType::Clap);
            fx.plugin = Some(reference(params.clone()));
            (Main::Clap { instance, window: None, seen: Default::default(), ids }, Engine::ClapEffect(processor, fx), latency, params, None)
        })
    } else {
        host::instantiate_instrument(std::path::Path::new(&path), &id, sample_rate, state).map(|(instance, instrument, params)| {
            let latency = instrument.latency_samples();
            let ids: Vec<u32> = params.iter().map(|p| p.id).collect();
            (
                Main::Clap { instance, window: None, seen: Default::default(), ids },
                Engine::ClapInstrument(instrument, reference(params.clone())),
                latency,
                params,
                None,
            )
        })
    };
    let (mut main, mut engine, intrinsic, found_params, found_state) = match loaded {
        Ok(v) => v,
        Err(e) => {
            let mut body = vec![1];
            put_str(&mut body, &e);
            let _ = send_message(ctl, &body);
            return Err(e);
        }
    };
    let mut ok = vec![0];
    ok.extend((intrinsic as u32).to_le_bytes());
    // lo que la aplicación necesita saber del plugin al añadirlo
    ok.extend((found_params.len() as u32).to_le_bytes());
    for p in &found_params {
        ok.extend(p.id.to_le_bytes());
        put_str(&mut ok, &p.name);
        for v in [p.min, p.max, p.value] {
            ok.extend(v.to_le_bytes());
        }
        ok.push(p.stepped as u8);
    }
    ok.push(found_state.is_some() as u8);
    put_str(&mut ok, found_state.as_deref().unwrap_or(""));
    send_message(ctl, &ok).map_err(e2s)?;

    // el audio va en su propio hilo; el principal atiende ventana y estado
    std::thread::spawn(move || {
        let mut buf = vec![0u8; FRAME_LEN];
        loop {
            if aud.read_exact(&mut buf).is_err() {
                std::process::exit(0);
            }
            let frame = parse_frame(&buf);
            if let Some(params) = engine.params_mut() {
                for &(pid, value) in &frame.changed {
                    if let Some(p) = params.iter_mut().find(|p| p.id == pid) {
                        p.value = value;
                    }
                }
            }
            let (ok, held, out) = engine.step(&frame);
            let mut reply = [0u8; REPLY_LEN];
            reply[0] = !ok as u8;
            reply[1..5].copy_from_slice(&held.to_le_bytes());
            for (c, channel) in out.iter().enumerate() {
                for (i, v) in channel.iter().enumerate() {
                    let o = 5 + (c * BLOCK + i) * 4;
                    reply[o..o + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
            if aud.write_all(&reply).is_err() {
                std::process::exit(0);
            }
        }
    });

    loop {
        let ready = wait_readable(ctl, 15);
        main.idle();
        match ready {
            Wait::Timeout => continue,
            Wait::Closed => return Ok(()), // la aplicación cerró el socket
            Wait::Ready => clear_timeout(ctl),
        }
        let Ok(request) = read_message(ctl) else { return Ok(()) };
        let mut r = Reader(&request[1..]);
        let reply: Vec<u8> = match request.first().copied() {
            Some(OP_OPEN_GUI) => {
                let title = r.str().unwrap_or_default();
                match main.open_gui(&title) {
                    Ok(()) => vec![0],
                    Err(e) => {
                        let mut b = vec![1];
                        put_str(&mut b, &e);
                        b
                    }
                }
            }
            Some(OP_CLOSE_GUI) => {
                main.close_gui();
                vec![0]
            }
            Some(OP_TICK) => {
                let (closed, changes) = main.tick();
                let mut b = vec![closed as u8];
                b.extend((changes.len() as u32).to_le_bytes());
                for (id, value) in changes {
                    b.extend(id.to_le_bytes());
                    b.extend(value.to_le_bytes());
                }
                b
            }
            Some(OP_SAVE_STATE) => {
                let n = r.u32().unwrap_or(0);
                let params: Vec<(u32, f64)> = (0..n).filter_map(|_| Some((r.u32().ok()?, r.f64().ok()?))).collect();
                match main.save_state(&params) {
                    Some(s) => {
                        let mut b = vec![1];
                        put_str(&mut b, &s);
                        b
                    }
                    None => vec![0],
                }
            }
            _ => vec![1],
        };
        if send_message(ctl, &reply).is_err() {
            return Ok(());
        }
    }
}

// ---- diagnóstico: `rustbeat --check-plugin <archivo> <id>` ----

/// Carga el plugin en un proceso aparte, le pasa ruido y mide la ida y vuelta de cada bloque.
/// Sirve para comprobar el aislamiento (también en Windows) sin abrir la aplicación. No vuelve.
pub fn check_main(path: &str, id: &str, extra: Option<&str>) -> ! {
    use crate::model::{EffectType, MixerEffect};
    let reference = PluginRef { path: path.into(), id: id.into(), name: id.into(), params: Vec::new(), state: None };
    let started = std::time::Instant::now();
    let report = (|| -> Result<(), String> {
        let (params, _) = discover(&reference, 44100.0, false)?;
        println!("parámetros: {}", params.len());
        let plugin = PluginRef { params, ..reference.clone() };
        let (mut control, audio, latency) = spawn_effect(&plugin, 44100.0)?;
        println!("cargado en {:?}, latencia propia {latency} muestras", started.elapsed());
        let mut fx = MixerEffect::new(0, EffectType::Clap);
        fx.plugin = Some(plugin);
        let mut processor = crate::clap_host::Processor::remote(id, audio, latency);
        let (mut seed, mut times, mut energy) = (1u32, Vec::new(), 0.0f32);
        for i in 0..64 * 3000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let x = (seed >> 8) as f32 / (1u32 << 24) as f32 * 0.6 - 0.3;
            let t = std::time::Instant::now();
            let out = processor.process(x, x, &fx);
            if i % 64 == 63 {
                times.push(t.elapsed().as_micros() as u64);
            }
            if i > 64 * 100 {
                energy += out.0 * out.0;
            }
        }
        times.sort_unstable();
        let at = |q: f64| times[((times.len() - 1) as f64 * q) as usize];
        println!("bloques: {}; ida y vuelta (µs): p50 {} p99 {} máx {} (presupuesto de un bloque: 1450)", times.len(), at(0.5), at(0.99), times[times.len() - 1]);
        if processor.latency_samples() == 64 && latency != 0 {
            return Err("el proceso del plugin dejó de responder".into());
        }
        if !(energy > 0.0) {
            return Err("el plugin no produjo señal".into());
        }
        println!("señal producida: sí");
        match extra {
            // matar el proceso del plugin: la señal debe seguir pasando sin romper nada
            Some("crash") => {
                control.kill();
                for _ in 0..64 * 8 {
                    let out = processor.process(0.25, 0.25, &fx);
                    if !(out.0.is_finite() && out.1.is_finite()) {
                        return Err("tras la caída salió un valor no válido".into());
                    }
                }
                if processor.latency_samples() != 64 || !control.is_dead() {
                    return Err("tras la caída el efecto debería quedar en modo paso".into());
                }
                println!("caída del plugin: la aplicación sigue y el efecto pasa la señal");
            }
            // abre el editor del plugin en el proceso aislado y sigue procesando audio con él abierto
            Some("gui") => {
                control.open_gui("Prueba del editor", id)?;
                println!("editor abierto");
                let (mut energy, mut ticks) = (0.0f32, 0);
                let end = std::time::Instant::now() + std::time::Duration::from_secs(4);
                while std::time::Instant::now() < end {
                    let tick = control.tick();
                    if tick.closed {
                        return Err("el editor se cerró solo".into());
                    }
                    ticks += 1;
                    for _ in 0..64 * 8 {
                        let out = processor.process(0.2, 0.2, &fx);
                        energy += out.0 * out.0;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(30));
                }
                if processor.latency_samples() == 64 && latency != 0 {
                    return Err("con el editor abierto el plugin dejó de responder".into());
                }
                if !(energy > 0.0) {
                    return Err("con el editor abierto el plugin no produjo señal".into());
                }
                control.close_gui();
                if control.tick().closed && control.is_dead() {
                    return Err("el proceso del plugin murió al cerrar el editor".into());
                }
                println!("editor: {ticks} ciclos con audio, cierre correcto");
            }
            // para comprobar desde fuera que el hijo muere si se mata a la aplicación
            Some("hold") => {
                println!("esperando 25 s…");
                std::thread::sleep(std::time::Duration::from_secs(25));
            }
            _ => {}
        }
        Ok(())
    })();
    match report {
        Ok(()) => {
            println!("RESULTADO: correcto");
            std::process::exit(0)
        }
        Err(e) => {
            println!("RESULTADO: falló: {e}");
            std::process::exit(1)
        }
    }
}

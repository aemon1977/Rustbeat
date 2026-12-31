//! Gestión de plugins CLAP y VST3, incluyendo sus parámetros, estado y ventanas.
//! Reglas de hilos de CLAP: la instancia se crea y activa en un hilo "principal"; solo el
//! procesador viaja al hilo de audio.
// Los efectos CLAP usan un puerto estéreo de entrada y salida; los instrumentos, una salida mono/estéreo.
use crate::clap_gui::PluginWindow;
use crate::clap_instrument::Instrument;
use crate::model::{Channel, ChannelInstrument, MixerEffect, PluginParam, PluginRef};
use base64::{Engine, engine::general_purpose::STANDARD};
use clack_extensions::audio_ports::{AudioPortInfoBuffer, PluginAudioPorts};
use clack_extensions::gui::{GuiSize, HostGui, HostGuiImpl, PluginGui};
use clack_extensions::note_ports::{NoteDialect, NotePortInfoBuffer, PluginNotePorts};
use clack_extensions::params::{ParamInfoBuffer, ParamInfoFlags, PluginParams};
use clack_extensions::state::PluginState;
use clack_extensions::timer::{HostTimer, HostTimerImpl, PluginTimer, TimerId};
use clack_host::events::event_types::ParamValueEvent;
use clack_host::host::{HostError, MainThreadHandler};
use clack_host::prelude::*;
use clack_host::utils::ClapId;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub struct Host;

#[derive(Default)]
pub struct HostShared {
    /// tamaño que pide la ventana del plugin (ancho << 32 | alto); 0 = nada pendiente
    resize: std::sync::atomic::AtomicU64,
    gui_closed: std::sync::atomic::AtomicBool,
}

impl HostGuiImpl for HostShared {
    fn resize_hints_changed(&self) {}
    fn request_resize(&self, size: GuiSize) -> Result<(), HostError> {
        self.resize.store(
            ((size.width as u64) << 32) | size.height as u64,
            Ordering::Relaxed,
        );
        Ok(())
    }
    fn request_show(&self) -> Result<(), HostError> {
        Ok(())
    }
    fn request_hide(&self) -> Result<(), HostError> {
        Ok(())
    }
    fn closed(&self, _was_destroyed: bool) {
        self.gui_closed.store(true, Ordering::Relaxed);
    }
}

/// Temporizadores que piden los plugins (los usan para dibujar su ventana)
#[derive(Default)]
pub struct HostMain {
    /// (id, periodo, último aviso)
    timers: RefCell<Vec<(TimerId, Duration, Instant)>>,
    next_timer: Cell<u32>,
}

impl MainThreadHandler<'_> for HostMain {}

impl HostTimerImpl for HostMain {
    fn register_timer(&self, period_ms: u32) -> Result<TimerId, HostError> {
        let id = TimerId(self.next_timer.get());
        self.next_timer.set(id.0 + 1);
        self.timers.borrow_mut().push((
            id,
            Duration::from_millis(period_ms.max(15) as u64),
            Instant::now(),
        ));
        Ok(id)
    }
    fn unregister_timer(&self, timer_id: TimerId) -> Result<(), HostError> {
        self.timers.borrow_mut().retain(|t| t.0 != timer_id);
        Ok(())
    }
}

impl HostMain {
    fn due(&self) -> Vec<TimerId> {
        let now = Instant::now();
        let mut due = Vec::new();
        for (id, period, last) in self.timers.borrow_mut().iter_mut() {
            if now.duration_since(*last) >= *period {
                *last = now;
                due.push(*id);
            }
        }
        due
    }
}

/// Los plugins probados no dan de baja su temporizador al destruir la ventana: sin esto
/// seguirían llamándose sobre una interfaz que ya no existe.
pub(crate) fn close_gui(window: PluginWindow, instance: &mut PluginInstance<Host>) {
    window.close(instance);
    instance.access_handler(|main: &HostMain| main.timers.borrow_mut().clear());
}

pub(crate) fn run_timers(instance: &mut PluginInstance<Host>) {
    let due = instance.access_handler(|main: &HostMain| main.due());
    if due.is_empty() {
        return;
    }
    let handle = instance.plugin_handle();
    if let Some(timer) = handle.get_extension::<PluginTimer>() {
        for id in due {
            timer.on_timer(&handle, id);
        }
    }
}

/// Abre la ventana del plugin (para el proceso aparte)
pub(crate) fn open_gui(instance: &mut PluginInstance<Host>, title: &str) -> Result<PluginWindow, String> {
    crate::xerr::install();
    instance.access_shared_handler(|s: &HostShared| s.gui_closed.store(false, Ordering::Relaxed));
    PluginWindow::open(instance, title)
}

/// (el plugin cerró su ventana, nuevo tamaño pedido)
pub(crate) fn gui_events(instance: &mut PluginInstance<Host>) -> (bool, Option<(u32, u32)>) {
    let (closed, resize) = instance.access_shared_handler(|s: &HostShared| {
        (s.gui_closed.load(Ordering::Relaxed), s.resize.swap(0, Ordering::Relaxed))
    });
    (closed, (resize != 0).then(|| ((resize >> 32) as u32, resize as u32)))
}

/// Valor actual, según el propio plugin, de cada parámetro indicado
pub(crate) fn current_param_values(instance: &mut PluginInstance<Host>, ids: &[u32]) -> Vec<(u32, f64)> {
    let handle = instance.plugin_handle();
    let Some(extension) = handle.get_extension::<PluginParams>() else {
        return Vec::new();
    };
    ids.iter()
        .filter_map(|&id| Some((id, extension.get_value(&handle, ClapId::from_raw(id)?)?)))
        .collect()
}

pub(crate) fn save_state_of(instance: &mut PluginInstance<Host>) -> Option<String> {
    save_state(instance)
}

impl SharedHandler<'_> for HostShared {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {}
}

impl HostHandlers for Host {
    type Shared<'a> = HostShared;
    type MainThread<'a> = HostMain;
    type AudioProcessor<'a> = ();

    fn declare_extensions(builder: &mut HostExtensions<Self>, _shared: &Self::Shared<'_>) {
        builder.register::<HostTimer>().register::<HostGui>();
    }
}

const BLOCK: usize = 64;

#[derive(Clone, Debug)]
pub struct PluginInfo {
    pub path: PathBuf,
    pub id: String,
    pub name: String,
    pub instrument: bool,
}

/// Carpetas estándar de CLAP en Linux y Windows, más las de la variable CLAP_PATH
fn plugin_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("CLAP_PATH")
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".clap"));
    }
    dirs.extend(
        [
            "/usr/lib/clap",
            "/usr/local/lib/clap",
            "/usr/lib/x86_64-linux-gnu/clap",
        ]
        .map(PathBuf::from),
    );
    // Windows: carpetas comunes de CLAP (por equipo y por usuario)
    if let Some(common) = std::env::var_os("COMMONPROGRAMFILES") {
        dirs.push(PathBuf::from(common).join("CLAP"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("Programs/Common/CLAP"));
    }
    dirs
}

fn load_entry(path: &Path) -> Result<PluginEntry, String> {
    // Cargar un plugin ejecuta su código nativo: solo se hace con los de las carpetas de plugins
    unsafe { PluginEntry::load(path) }
        .map_err(|e| format!("No se pudo cargar {}: {e}", path.display()))
}

pub fn plugins_in(file: &Path) -> Vec<PluginInfo> {
    let Ok(entry) = load_entry(file) else {
        return Vec::new();
    };
    let Some(factory) = entry.get_plugin_factory() else {
        return Vec::new();
    };
    factory
        .plugin_descriptors()
        .filter_map(|d| {
            let id = d.id()?.to_string_lossy().into_owned();
            let name = d
                .name()
                .map_or_else(|| id.clone(), |n| n.to_string_lossy().into_owned());
            let instrument = d.features().any(|f| f.to_bytes() == b"instrument");
            Some(PluginInfo {
                path: file.to_path_buf(),
                id,
                name,
                instrument,
            })
        })
        .collect()
}

pub fn scan() -> Vec<PluginInfo> {
    let mut found: Vec<PluginInfo> = plugin_dirs()
        .iter()
        .flat_map(|dir| {
            std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
        })
        .filter(|p| p.extension().is_some_and(|e| e == "clap"))
        .flat_map(|file| plugins_in(&file))
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found.dedup_by(|a, b| a.id == b.id);
    found
}

/// Envía al plugin solo los parámetros que han cambiado (la primera vez, todos)
#[derive(Default)]
pub struct ParamSender {
    sent: Vec<(u32, f64)>,
}

impl ParamSender {
    pub fn push_changes(&mut self, plugin: &PluginRef, events: &mut EventBuffer) {
        for (k, param) in plugin.params.iter().enumerate() {
            if self.sent.get(k) == Some(&(param.id, param.value)) {
                continue;
            }
            if let Some(id) = ClapId::from_raw(param.id) {
                events.push(&ParamValueEvent::new(0, id, Pckn::match_all(), param.value));
            }
            match self.sent.get_mut(k) {
                Some(slot) => *slot = (param.id, param.value),
                None => self.sent.push((param.id, param.value)),
            }
        }
    }
}

fn create(path: &Path, id: &str) -> Result<PluginInstance<Host>, String> {
    let entry = load_entry(path)?;
    let host = HostInfo::new(
        "Rustbeat",
        "Rustbeat",
        "https://localhost",
        env!("CARGO_PKG_VERSION"),
    )
    .map_err(|e| e.to_string())?;
    let c_id = std::ffi::CString::new(id).map_err(|e| e.to_string())?;
    PluginInstance::<Host>::new(
        |_| HostShared::default(),
        |_| HostMain::default(),
        &entry,
        &c_id,
        &host,
    )
    .map_err(|e| format!("No se pudo crear el plugin: {e}"))
}

fn read_params(instance: &mut PluginInstance<Host>) -> Vec<PluginParam> {
    let handle = instance.plugin_handle();
    let mut params = Vec::new();
    if let Some(extension) = handle.get_extension::<PluginParams>() {
        let mut buffer = ParamInfoBuffer::new();
        for index in 0..extension.count(&handle).min(512) {
            let Some(info) = extension.get_info(&handle, index, &mut buffer) else {
                continue;
            };
            if info
                .flags
                .intersects(ParamInfoFlags::IS_HIDDEN | ParamInfoFlags::IS_READONLY)
            {
                continue;
            }
            let name = String::from_utf8_lossy(info.name)
                .trim_end_matches('\0')
                .to_string();
            let (id, min, max, default) = (
                info.id.get(),
                info.min_value,
                info.max_value,
                info.default_value,
            );
            params.push(PluginParam {
                id,
                name,
                min,
                max,
                value: default,
                stepped: info.flags.contains(ParamInfoFlags::IS_STEPPED),
            });
        }
    }
    params
}

fn load_state(instance: &mut PluginInstance<Host>, state: Option<&str>) -> Result<(), String> {
    let Some(state) = state else { return Ok(()) };
    let bytes = STANDARD
        .decode(state)
        .map_err(|e| format!("Estado del plugin dañado: {e}"))?;
    let handle = instance.plugin_handle();
    let Some(extension) = handle.get_extension::<PluginState>() else {
        return Ok(());
    };
    extension
        .load(&handle, &mut bytes.as_slice())
        .map_err(|e| format!("El plugin rechazó el estado guardado: {e}"))
}

fn save_state(instance: &mut PluginInstance<Host>) -> Option<String> {
    let handle = instance.plugin_handle();
    let extension = handle.get_extension::<PluginState>()?;
    let mut bytes = Vec::new();
    extension.save(&handle, &mut bytes).ok()?;
    Some(STANDARD.encode(bytes))
}

fn activate(
    instance: &mut PluginInstance<Host>,
    sample_rate: f32,
) -> Result<PluginAudioProcessor<Host>, String> {
    // el último trozo de una exportación puede ser más corto que un bloque
    let configuration = PluginAudioConfiguration {
        sample_rate: sample_rate as f64,
        min_frames_count: 1,
        max_frames_count: BLOCK as u32,
    };
    instance
        .activate(|_, _| (), configuration)
        .map(Into::into)
        .map_err(|e| format!("No se pudo activar: {e}"))
}

fn deactivate(instance: &mut PluginInstance<Host>, audio: PluginAudioProcessor<Host>) {
    match audio {
        PluginAudioProcessor::Stopped(stopped) => instance.deactivate(stopped),
        PluginAudioProcessor::Started(started) => instance.deactivate(started.stop_processing()),
    }
}

/// Instancia de efecto (se queda en el hilo que la creó) y su procesador (va al audio)
pub fn instantiate(
    path: &Path,
    id: &str,
    sample_rate: f32,
    state: Option<&str>,
) -> Result<(PluginInstance<Host>, Processor, Vec<PluginParam>), String> {
    if crate::guard::id_is_blocked(id) {
        return Err("Plugin bloqueado: provocó un cierre inesperado. Desbloquéalo en HERRAMIENTAS > Desbloquear plugins".into());
    }
    let _guard = crate::guard::LoadGuard::enter(&path.to_string_lossy())?;
    let mut instance = create(path, id)?;
    load_state(&mut instance, state)?;
    let handle = instance.plugin_handle();
    if let Some(ports) = handle.get_extension::<PluginAudioPorts>() {
        let (inputs, outputs) = (ports.count(&handle, true), ports.count(&handle, false));
        if inputs != 1 || outputs != 1 {
            return Err(format!(
                "Solo se admiten efectos con una entrada y una salida (tiene {inputs} y {outputs})"
            ));
        }
        let mut buffer = AudioPortInfoBuffer::new();
        for is_input in [true, false] {
            let channels = ports
                .get(&handle, 0, is_input, &mut buffer)
                .map_or(2, |p| p.channel_count);
            if channels != 2 {
                return Err(format!(
                    "Solo se admiten efectos estéreo (este usa {channels} canal)"
                ));
            }
        }
    }
    let params = read_params(&mut instance);
    let audio = activate(&mut instance, sample_rate)?;
    let handle = instance.plugin_handle();
    let latency = handle
        .get_extension::<clack_extensions::latency::PluginLatency>()
        .map_or(0, |p| p.get(&handle)) as usize;
    let processor = Processor {
        intrinsic_latency: latency,
        dry_delay: Default::default(),
        transport: None,
        raw_transport: None,
        plugin_id: id.to_string(),
        engine: Backend::Clap(audio),
        input: [[0.0; BLOCK]; 2],
        output: [[0.0; BLOCK]; 2],
        dry: [[0.0; BLOCK]; 2],
        position: 0,
        params: Default::default(),
        events: EventBuffer::with_capacity(1024),
        output_events: EventBuffer::with_capacity(1024),
        input_ports: AudioPorts::with_capacity(2, 1),
        output_ports: AudioPorts::with_capacity(2, 1),
        failed: false,
    };
    Ok((instance, processor, params))
}

pub fn instantiate_instrument(
    path: &Path,
    id: &str,
    sample_rate: f32,
    state: Option<&str>,
) -> Result<(PluginInstance<Host>, Instrument, Vec<PluginParam>), String> {
    if crate::guard::id_is_blocked(id) {
        return Err("Plugin bloqueado: provocó un cierre inesperado. Desbloquéalo en HERRAMIENTAS > Desbloquear plugins".into());
    }
    let _guard = crate::guard::LoadGuard::enter(&path.to_string_lossy())?;
    let mut instance = create(path, id)?;
    load_state(&mut instance, state)?;
    let handle = instance.plugin_handle();

    let notes = handle
        .get_extension::<PluginNotePorts>()
        .ok_or("El plugin no admite notas")?;
    let mut note_buffer = NotePortInfoBuffer::new();
    let port = notes
        .get(&handle, 0, true, &mut note_buffer)
        .ok_or("El plugin no tiene entrada de notas")?;
    let clap_notes = port.supported_dialects.supports(NoteDialect::Clap);
    if !clap_notes && !port.supported_dialects.supports(NoteDialect::Midi) {
        return Err("El plugin no entiende notas CLAP ni MIDI".into());
    }

    let mut channels = 2;
    if let Some(ports) = handle.get_extension::<PluginAudioPorts>() {
        let (inputs, outputs) = (ports.count(&handle, true), ports.count(&handle, false));
        if inputs != 0 || outputs != 1 {
            return Err(format!(
                "Solo se admiten instrumentos sin entrada de audio y con una salida (tiene {inputs} y {outputs})"
            ));
        }
        let mut buffer = AudioPortInfoBuffer::new();
        channels = ports
            .get(&handle, 0, false, &mut buffer)
            .map_or(2, |p| p.channel_count);
        if !(1..=2).contains(&channels) {
            return Err(format!(
                "La salida del instrumento tiene {channels} canales"
            ));
        }
    }
    let params = read_params(&mut instance);
    let audio = activate(&mut instance, sample_rate)?;
    let handle = instance.plugin_handle();
    let latency = handle
        .get_extension::<clack_extensions::latency::PluginLatency>()
        .map_or(0, |p| p.get(&handle)) as usize;
    Ok((
        instance,
        Instrument::new(id, audio, clap_notes, channels as usize, latency),
        params,
    ))
}

enum Backend {
    Remote(crate::remote::RemoteAudio),
    Clap(PluginAudioProcessor<Host>),
    Vst3(Box<crate::vst3_fx::Effect>),
}

impl Processor {
    pub fn vst3(plugin_id: &str, effect: crate::vst3_fx::Effect) -> Self {
        Self {
            intrinsic_latency: effect.latency_samples(),
            dry_delay: Default::default(),
            transport: None,
            raw_transport: None,
            plugin_id: plugin_id.to_string(),
            engine: Backend::Vst3(Box::new(effect)),
            input: [[0.0; BLOCK]; 2],
            output: [[0.0; BLOCK]; 2],
            dry: [[0.0; BLOCK]; 2],
            position: 0,
            params: Default::default(),
            events: EventBuffer::with_capacity(1),
            output_events: EventBuffer::with_capacity(1),
            input_ports: AudioPorts::with_capacity(2, 1),
            output_ports: AudioPorts::with_capacity(2, 1),
            failed: false,
        }
    }

    /// Efecto cuyo plugin vive en otro proceso
    pub fn remote(plugin_id: &str, audio: crate::remote::RemoteAudio, latency: usize) -> Self {
        Self {
            intrinsic_latency: latency,
            dry_delay: Default::default(),
            transport: None,
            raw_transport: None,
            plugin_id: plugin_id.to_string(),
            engine: Backend::Remote(audio),
            input: [[0.0; BLOCK]; 2],
            output: [[0.0; BLOCK]; 2],
            dry: [[0.0; BLOCK]; 2],
            position: 0,
            params: Default::default(),
            events: EventBuffer::with_capacity(1),
            output_events: EventBuffer::with_capacity(1),
            input_ports: AudioPorts::with_capacity(2, 1),
            output_ports: AudioPorts::with_capacity(2, 1),
            failed: false,
        }
    }

    /// Solo para descargar un procesador CLAP en el hilo que lo creó
    fn into_clap(self) -> Option<PluginAudioProcessor<Host>> {
        match self.engine {
            Backend::Clap(audio) => Some(audio),
            _ => None,
        }
    }

    /// Un bloque completo sin retardo añadido (lo usa el proceso del plugin). `None` si el plugin falló.
    pub(crate) fn run_block(&mut self, fx: &MixerEffect, input: &[[f32; BLOCK]; 2]) -> Option<[[f32; BLOCK]; 2]> {
        self.input = *input;
        self.run(fx);
        (!self.failed).then_some(self.output)
    }

    /// Reinicia envolventes, LFOs, filtros y voces del plugin («Reiniciar plugins en transporte»).
    pub fn reset(&mut self) {
        self.dry_delay.reset();
        self.input = [[0.0; BLOCK]; 2];
        self.output = [[0.0; BLOCK]; 2];
        self.dry = [[0.0; BLOCK]; 2];
        self.position = 0;
        match &mut self.engine {
            Backend::Clap(audio) => audio.reset(),
            Backend::Vst3(effect) => effect.reset(),
            Backend::Remote(remote) => remote.reset(),
        }
    }
}

/// Procesa muestra a muestra acumulando bloques: añade 64 muestras de retardo (~1,3 ms)
pub struct Processor {
    intrinsic_latency: usize,
    dry_delay: crate::routing::StereoDelay,
    transport: Option<clack_host::events::event_types::TransportEvent>,
    raw_transport: Option<crate::instrument::PluginTransport>,
    pub plugin_id: String,
    engine: Backend,
    input: [[f32; BLOCK]; 2],
    output: [[f32; BLOCK]; 2],
    /// entrada del bloque que corresponde a `output`, para mezclar sin desfase
    dry: [[f32; BLOCK]; 2],
    position: usize,
    params: ParamSender,
    events: EventBuffer,
    output_events: EventBuffer,
    input_ports: AudioPorts,
    output_ports: AudioPorts,
    failed: bool,
}

impl Processor {
    pub fn set_transport(&mut self, transport: crate::instrument::PluginTransport) {
        self.transport = Some(transport.clap());
        self.raw_transport = Some(transport);
        if let Backend::Vst3(effect) = &mut self.engine {
            effect.set_transport(transport);
        }
    }

    /// `true` si corre en un proceso aparte: solo esos son seguros de llamar desde un hilo que no
    /// sea el de audio (los CLAP/VST3 en este mismo proceso no dan esa garantía).
    pub fn is_remote(&self) -> bool {
        matches!(self.engine, Backend::Remote(_))
    }

    pub fn latency_samples(&self) -> usize {
        if self.failed {
            return BLOCK;
        }
        BLOCK
            + match &self.engine {
                Backend::Clap(_) => self.intrinsic_latency,
                Backend::Remote(_) => self.intrinsic_latency,
                Backend::Vst3(effect) => effect.latency_samples(),
            }
    }

    pub fn process(&mut self, left: f32, right: f32, fx: &MixerEffect) -> (f32, f32) {
        let i = self.position;
        let mix = fx.mix.clamp(0.0, 1.0);
        self.dry_delay
            .set_length(self.latency_samples().saturating_sub(BLOCK).min(1_000_000));
        let dry = self.dry_delay.process([self.dry[0][i], self.dry[1][i]]);
        let out = (
            dry[0] * (1.0 - mix) + self.output[0][i] * mix,
            dry[1] * (1.0 - mix) + self.output[1][i] * mix,
        );
        self.input[0][i] = left;
        self.input[1][i] = right;
        self.position += 1;
        if self.position == BLOCK {
            self.position = 0;
            self.run(fx);
        }
        out
    }

    fn run(&mut self, fx: &MixerEffect) {
        self.dry = self.input;
        if let Backend::Remote(remote) = &mut self.engine {
            let params = fx.plugin.as_ref().map_or(&[][..], |p| &p.params[..]);
            if self.failed
                || !remote.run(params, self.raw_transport, &self.input, &mut self.output)
                || self.output.iter().flatten().any(|v| !v.is_finite())
            {
                self.failed = true;
                self.output = self.dry;
            }
            return;
        }
        if let Backend::Vst3(effect) = &mut self.engine {
            if self.failed
                || !effect.run(fx.plugin.as_ref(), &self.input, &mut self.output)
                || self.output.iter().flatten().any(|v| !v.is_finite())
            {
                self.failed = true;
                self.output = self.dry;
            }
            return;
        }
        if !self.failed {
            self.events.clear();
            if let Some(plugin) = &fx.plugin {
                self.params.push_changes(plugin, &mut self.events);
            }
        }
        let ok = !self.failed && self.run_plugin().is_ok();
        if !ok {
            // si el plugin falla, la señal pasa sin procesar
            self.failed = true;
            self.output = self.dry;
        }
    }

    fn run_plugin(&mut self) -> Result<(), PluginInstanceError> {
        let Backend::Clap(audio) = &mut self.engine else {
            return Ok(());
        };
        let processor = audio.ensure_processing_started()?;
        let mut input = self.input;
        let inputs = self.input_ports.with_input_buffers([AudioPortBuffer {
            latency: 0,
            channels: AudioPortBufferType::f32_input_only(
                input.iter_mut().map(|c| InputChannel::variable(c)),
            ),
        }]);
        let mut outputs = self.output_ports.with_output_buffers([AudioPortBuffer {
            latency: 0,
            channels: AudioPortBufferType::f32_output_only(
                self.output.iter_mut().map(|c| c.as_mut_slice()),
            ),
        }]);
        self.output_events.clear();
        processor.process(
            &inputs,
            &mut outputs,
            &InputEvents::from_buffer(&self.events),
            &mut OutputEvents::from_buffer(&mut self.output_events),
            None,
            self.transport.as_ref(),
        )?;
        if self.output.iter().flatten().any(|v| !v.is_finite()) {
            self.output = self.dry;
        }
        Ok(())
    }
}

/// Instancias vivas del hilo de la interfaz. No se descargan hasta cerrar: así el hilo de audio
/// nunca destruye un plugin.
#[derive(Default)]
pub struct Rack {
    /// Exportar o congelar: los plugins en proceso aparte no tienen plazo de tiempo real
    pub offline: bool,
    effects: std::collections::HashMap<(u64, String), PluginInstance<Host>>,
    instruments: std::collections::HashMap<(String, String), PluginInstance<Host>>,
    window: Option<OpenWindow>,
    vst_controls: std::collections::HashMap<Target, crate::vst3_fx::Control>,
    retired_vst: Vec<crate::vst3_fx::Control>,
    vst_window: Option<crate::vst3_gui::PluginWindow>,
    /// De proyectos anteriores: su procesador puede seguir en el hilo de audio
    retired: Vec<PluginInstance<Host>>,
    /// (efecto, plugin) ya intentados
    known: std::collections::HashSet<(u64, String)>,
    /// (canal, plugin) ya intentados
    known_instruments: std::collections::HashSet<(String, String)>,
    /// Efectos que viven en un proceso aparte (por defecto en Linux)
    remote: std::collections::HashMap<Target, crate::remote::RemoteControl>,
    /// Ventana abierta en uno de esos procesos
    remote_gui: Option<Target>,
    /// Procesos de plugin cuya caída ya se avisó
    remote_reported: std::collections::HashSet<Target>,
    notices: Vec<String>,
}

impl Rack {
    /// Crea los procesadores que falten para el proyecto. Devuelve también los errores.
    pub fn missing(
        &mut self,
        mixer: &[crate::model::MixerTrack],
        sample_rate: f32,
    ) -> (Vec<(u64, Processor)>, Vec<String>) {
        let (mut ready, mut errors) = (Vec::new(), Vec::new());
        for fx in mixer.iter().flat_map(|t| &t.effects) {
            let Some(plugin) = &fx.plugin else { continue };
            if !self.known.insert((fx.id, plugin.id.clone())) {
                continue;
            }
            if crate::remote::enabled() {
                if crate::guard::blocked().iter().any(|b| *b == plugin.path || *b == format!("id:{}", plugin.id)) {
                    errors.push(format!("{}: plugin bloqueado (HERRAMIENTAS > Desbloquear plugins)", plugin.name));
                    continue;
                }
                match crate::remote::spawn_effect(plugin, sample_rate) {
                    Ok((control, mut audio, latency)) => {
                        if self.offline {
                            audio.set_offline();
                        }
                        let key = Target::Effect(fx.id, plugin.id.clone());
                        self.remote_reported.remove(&key);
                        self.remote.insert(key, control);
                        ready.push((fx.id, Processor::remote(&plugin.id, audio, latency)));
                    }
                    Err(e) => errors.push(format!("{}: {e}", plugin.name)),
                }
                continue;
            }
            if crate::vst3_fx::is_vst3(&plugin.path) {
                match crate::vst3_fx::Effect::load_state(
                    Path::new(&plugin.path),
                    sample_rate,
                    false,
                    plugin.state.as_deref(),
                ) {
                    Ok(effect) => {
                        self.vst_controls
                            .insert(Target::Effect(fx.id, plugin.id.clone()), effect.control());
                        ready.push((fx.id, Processor::vst3(&plugin.id, effect)));
                    }
                    Err(e) => errors.push(format!("{}: {e}", plugin.name)),
                }
                continue;
            }
            match instantiate(
                Path::new(&plugin.path),
                &plugin.id,
                sample_rate,
                plugin.state.as_deref(),
            ) {
                Ok((instance, processor, _)) => {
                    if let Some(old) = self.effects.insert((fx.id, plugin.id.clone()), instance) {
                        self.retired.push(old);
                    }
                    ready.push((fx.id, processor));
                }
                Err(e) => errors.push(format!("{}: {e}", plugin.name)),
            }
        }
        (ready, errors)
    }

    pub fn missing_instruments(
        &mut self,
        channels: &[Channel],
        sample_rate: f32,
    ) -> (
        Vec<(String, crate::instrument::HostedInstrument)>,
        Vec<String>,
    ) {
        let (mut ready, mut errors) = (Vec::new(), Vec::new());
        for channel in channels {
            let ChannelInstrument::Clap(plugin) = &channel.instrument else {
                continue;
            };
            if !self
                .known_instruments
                .insert((channel.id.clone(), plugin.id.clone()))
            {
                continue;
            }
            if crate::remote::enabled() {
                if crate::guard::blocked().iter().any(|b| *b == plugin.path || *b == format!("id:{}", plugin.id)) {
                    errors.push(format!("{}: plugin bloqueado (HERRAMIENTAS > Desbloquear plugins)", plugin.name));
                    continue;
                }
                match crate::remote::spawn_instrument(plugin, sample_rate) {
                    Ok((control, mut audio, latency)) => {
                        if self.offline {
                            audio.set_offline();
                        }
                        let key = Target::Instrument(channel.id.clone(), plugin.id.clone());
                        self.remote_reported.remove(&key);
                        self.remote.insert(key, control);
                        ready.push((
                            channel.id.clone(),
                            crate::instrument::HostedInstrument::Remote(crate::instrument::RemoteInstrument::new(&plugin.id, audio, latency)),
                        ));
                    }
                    Err(e) => errors.push(format!("{}: {e}", plugin.name)),
                }
                continue;
            }
            if crate::vst3_fx::is_vst3(&plugin.path) {
                match crate::vst3_fx::Instrument::load(plugin, sample_rate) {
                    Ok(instrument) => {
                        self.vst_controls.insert(
                            Target::Instrument(channel.id.clone(), plugin.id.clone()),
                            instrument.control(),
                        );
                        ready.push((
                            channel.id.clone(),
                            crate::instrument::HostedInstrument::Vst3(instrument),
                        ));
                    }
                    Err(e) => errors.push(format!("{}: {e}", plugin.name)),
                }
                continue;
            }
            match instantiate_instrument(
                Path::new(&plugin.path),
                &plugin.id,
                sample_rate,
                plugin.state.as_deref(),
            ) {
                Ok((instance, instrument, _)) => {
                    if let Some(old) = self
                        .instruments
                        .insert((channel.id.clone(), plugin.id.clone()), instance)
                    {
                        self.retired.push(old);
                    }
                    ready.push((
                        channel.id.clone(),
                        crate::instrument::HostedInstrument::Clap(instrument),
                    ));
                }
                Err(e) => errors.push(format!("{}: {e}", plugin.name)),
            }
        }
        (ready, errors)
    }

    /// Olvida los plugins en proceso aparte que murieron para que `missing*` los lance de nuevo.
    /// Devuelve cuántos eran. Sus parámetros salen del proyecto, no del proceso caído.
    pub fn reload_dead(&mut self) -> usize {
        {
            let dead: Vec<Target> = self.remote.iter().filter(|(_, c)| c.is_dead()).map(|(k, _)| k.clone()).collect();
            for key in &dead {
                if self.remote_gui.as_ref() == Some(key) {
                    self.remote_gui = None;
                }
                self.remote.remove(key);
                self.remote_reported.remove(key);
                match key {
                    Target::Effect(fx, id) => {
                        self.known.remove(&(*fx, id.clone()));
                    }
                    Target::Instrument(channel, id) => {
                        self.known_instruments.remove(&(channel.clone(), id.clone()));
                    }
                }
            }
            dead.len()
        }
    }

    #[cfg(test)]
    pub fn kill_remotes_for_test(&mut self) {
        for c in self.remote.values_mut() {
            c.kill_for_test();
        }
    }

    /// Plugins en proceso aparte que han muerto o dejado de responder
    pub fn dead_plugins(&self) -> Vec<String> {
        self.remote.values().filter(|c| c.is_dead()).map(|c| c.name().to_string()).collect()
    }

    pub fn window_open(&self) -> Option<&Target> {
        if let Some(t) = &self.remote_gui {
            return Some(t);
        }
        self.vst_window
            .as_ref()
            .map(|w| &w.target)
            .or_else(|| self.window.as_ref().map(|w| &w.target))
    }

    #[allow(dead_code)]
    pub fn has_gui(&mut self, target: &Target) -> bool {
        if let Some(control) = self.vst_controls.get(target) {
            return control.plugin.lock().has_editor();
        }
        self.instance(target)
            .is_some_and(|i| i.plugin_handle().get_extension::<PluginGui>().is_some())
    }

    fn instance(&mut self, target: &Target) -> Option<&mut PluginInstance<Host>> {
        match target {
            Target::Effect(id, plugin) => self.effects.get_mut(&(*id, plugin.clone())),
            Target::Instrument(id, plugin) => {
                self.instruments.get_mut(&(id.clone(), plugin.clone()))
            }
        }
    }

    pub fn open_window(&mut self, target: Target, title: &str) -> Result<(), String> {
        self.close_window();
        let plugin_id = match &target {
            Target::Effect(_, plugin) | Target::Instrument(_, plugin) => plugin.clone(),
        };
        {
            if let Some(control) = self.remote.get_mut(&target) {
                control.open_gui(title, &plugin_id)?;
                self.remote_gui = Some(target);
                return Ok(());
            }
        }
        crate::xerr::install();
        let _guard = crate::guard::LoadGuard::enter_gui(&plugin_id)?;
        if let Some(control) = self.vst_controls.get(&target) {
            self.vst_window = Some(crate::vst3_gui::PluginWindow::open(
                target,
                control.clone(),
                title,
            )?);
            return Ok(());
        }
        let instance = self.instance(&target).ok_or("El plugin no está cargado")?;
        instance
            .access_shared_handler(|s: &HostShared| s.gui_closed.store(false, Ordering::Relaxed));
        let window = PluginWindow::open(instance, title)?;
        self.window = Some(OpenWindow {
            target,
            window,
            seen: Default::default(),
        });
        Ok(())
    }

    /// Hay una ventana de edición de algún plugin abierta ahora mismo (local o en proceso aparte):
    /// al abrirla, el foco se va a esa ventana y la principal de Rustbeat lo pierde, así que
    /// «Cierre automático» no debe confundir eso con que el usuario se ha ido a otro programa.
    pub fn has_open_window(&self) -> bool {
        self.window.is_some() || self.vst_window.is_some() || self.remote_gui.is_some()
    }

    /// Para «Cierre automático» (ver `crate::focus::foreground_pid`): si la ventana que tiene el
    /// foco real del sistema operativo ahora mismo pertenece a este proceso o a uno de los
    /// plugins en proceso aparte, el usuario sigue en Rustbeat aunque la principal haya perdido
    /// el foco (p. ej. está en el editor de un plugin).
    pub fn is_our_window(&self, pid: u32) -> bool {
        pid == std::process::id() || self.remote.values().any(|c| c.pid() == pid)
    }

    pub fn close_window(&mut self) {
        self.vst_window = None;
        if let Some(target) = self.remote_gui.take() {
            if let Some(control) = self.remote.get_mut(&target) {
                control.close_gui();
            }
        }
        if let Some(open) = self.window.take() {
            if let Some(instance) = self.instance(&open.target) {
                close_gui(open.window, instance);
            }
        }
    }

    /// Llamar en cada fotograma: temporizadores, cierre de la ventana y cambios hechos en ella.
    /// Devuelve `true` si algún parámetro del proyecto cambió desde la ventana del plugin.
    pub fn tick(&mut self, project: &mut crate::model::ProjectState) -> bool {
        let remote_changed = self.tick_remote(project);
        for instance in self
            .effects
            .values_mut()
            .chain(self.instruments.values_mut())
        {
            run_timers(instance);
        }
        if let Some(mut open) = self.vst_window.take() {
            if plugin_of(project, &open.target).is_some() && open.alive() {
                self.vst_window = Some(open);
            }
        }
        let mut vst_changed = remote_changed;
        for (target, control) in &self.vst_controls {
            if let Some(plugin) = plugin_of(project, target) {
                vst_changed |= control.tick(plugin);
            }
        }
        let Some(mut open) = self.window.take() else {
            return vst_changed;
        };
        // el efecto o canal pudo borrarse con la ventana abierta
        let exists = plugin_of(project, &open.target).is_some();
        let Some(instance) = self.instance(&open.target) else {
            return false;
        };
        let (closed, resize) = instance.access_shared_handler(|s: &HostShared| {
            (
                s.gui_closed.load(Ordering::Relaxed),
                s.resize.swap(0, Ordering::Relaxed),
            )
        });
        let resize = (resize != 0).then(|| ((resize >> 32) as u32, resize as u32));
        if !exists || closed || !open.window.alive(resize) {
            close_gui(open.window, instance);
            return false;
        }
        let mut changed = vst_changed;
        if let Some(plugin) = plugin_of(project, &open.target) {
            let handle = instance.plugin_handle();
            if let Some(extension) = handle.get_extension::<PluginParams>() {
                for param in &mut plugin.params {
                    let Some(value) =
                        ClapId::from_raw(param.id).and_then(|id| extension.get_value(&handle, id))
                    else {
                        continue;
                    };
                    // solo lo que cambia en el plugin: así no se pisa lo que se mueve en el DAW
                    if open
                        .seen
                        .insert(param.id, value)
                        .is_some_and(|old| old != value)
                        && param.value != value
                    {
                        param.value = value;
                        changed = true;
                    }
                }
            }
        }
        self.window = Some(open);
        changed
    }

    /// Procesos de plugin: ventana abierta y avisos de caída
    fn tick_remote(&mut self, project: &mut crate::model::ProjectState) -> bool {
        let mut changed = false;
        for (key, control) in &self.remote {
            if control.is_dead() && self.remote_reported.insert(key.clone()) {
                self.notices.push(format!(
                    "El plugin {} se cerró inesperadamente; su efecto deja pasar la señal sin procesar. HERRAMIENTAS > Recargar plugins caídos lo vuelve a lanzar.",
                    control.name
                ));
            }
        }
        let Some(target) = self.remote_gui.clone() else {
            return false;
        };
        let Some(control) = self.remote.get_mut(&target) else {
            self.remote_gui = None;
            return false;
        };
        let result = control.tick();
        let exists = match plugin_of(project, &target) {
            Some(plugin) => {
                for (pid, value) in result.params {
                    if let Some(p) = plugin.params.iter_mut().find(|p| p.id == pid) {
                        if p.value != value {
                            p.value = value;
                            changed = true;
                        }
                    }
                }
                true
            }
            None => false,
        };
        if result.closed || !exists {
            control.close_gui();
            self.remote_gui = None;
        }
        changed
    }

    /// Avisos para mostrar al usuario (p. ej. un plugin aislado que se cayó)
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    /// Copia en el proyecto el estado actual de cada plugin cargado
    pub fn capture_states(&mut self, project: &mut crate::model::ProjectState) {
        for (target, control) in &self.vst_controls {
            if let Some(plugin) = plugin_of(project, target) {
                match control.capture(plugin) {
                    Ok(state) => plugin.state = Some(state),
                    Err(e) => eprintln!("No se pudo capturar {}: {e}", plugin.name),
                }
            }
        }
        for fx in project.mixer_tracks.iter_mut().flat_map(|t| &mut t.effects) {
            let Some(plugin) = &mut fx.plugin else {
                continue;
            };
            if let Some(instance) = self.effects.get_mut(&(fx.id, plugin.id.clone())) {
                plugin.state = save_state(instance).or(plugin.state.take());
            }
            if let Some(control) = self.remote.get_mut(&Target::Effect(fx.id, plugin.id.clone())) {
                plugin.state = control.save_state(&plugin.params).or(plugin.state.take());
            }
        }
        for channel in &mut project.channels {
            let ChannelInstrument::Clap(plugin) = &mut channel.instrument else {
                continue;
            };
            if let Some(instance) = self
                .instruments
                .get_mut(&(channel.id.clone(), plugin.id.clone()))
            {
                plugin.state = save_state(instance).or(plugin.state.take());
            }
            if let Some(control) = self.remote.get_mut(&Target::Instrument(channel.id.clone(), plugin.id.clone())) {
                plugin.state = control.save_state(&plugin.params).or(plugin.state.take());
            }
        }
    }

    /// Al cambiar de proyecto, los ids pueden repetirse: todo se vuelve a crear con su estado
    pub fn reset(&mut self) {
        self.close_window();
        {
            self.remote.clear();
            self.remote_reported.clear();
        }
        self.retired.extend(self.effects.drain().map(|(_, i)| i));
        self.retired
            .extend(self.instruments.drain().map(|(_, i)| i));
        self.retired_vst
            .extend(self.vst_controls.drain().map(|(_, c)| c));
        self.known.clear();
        self.known_instruments.clear();
    }

    /// Un efecto que se sustituyó por otro plugin debe poder volver a crearse
    pub fn forget_replaced(&mut self, mixer: &[crate::model::MixerTrack], channels: &[Channel]) {
        let instruments: std::collections::HashMap<&str, &str> = channels
            .iter()
            .filter_map(|c| match &c.instrument {
                ChannelInstrument::Clap(p) => Some((c.id.as_str(), p.id.as_str())),
                _ => None,
            })
            .collect();
        self.known_instruments.retain(|(channel, id)| {
            instruments
                .get(channel.as_str())
                .is_none_or(|now| now == id)
        });
        let current: std::collections::HashMap<u64, &str> = mixer
            .iter()
            .flat_map(|t| &t.effects)
            .filter_map(|f| f.plugin.as_ref().map(|p| (f.id, p.id.as_str())))
            .collect();
        self.known
            .retain(|(fx, id)| current.get(fx).is_none_or(|now| now == id));
        // un plugin sustituido por otro libera su proceso (uno borrado se conserva por si se deshace)
        self.remote.retain(|target, _| match target {
            Target::Effect(fx, id) => current.get(fx).is_none_or(|now| now == id),
            Target::Instrument(channel, id) => instruments.get(channel.as_str()).is_none_or(|now| now == id),
        });
    }
}

/// Efecto de Mixer nuevo para un plugin, con sus parámetros por defecto
pub fn new_effect(fx_id: u64, info: &PluginInfo, sample_rate: f32) -> Result<MixerEffect, String> {
    if let Some(found) = discover_remote(info, sample_rate, false) {
        let (params, _) = found?;
        let mut fx = MixerEffect::new(fx_id, crate::model::EffectType::Clap);
        fx.plugin = Some(reference(info, params));
        return Ok(fx);
    }
    if crate::vst3_fx::is_vst3(&info.path.to_string_lossy()) {
        let params = crate::vst3_fx::Effect::load(&info.path, sample_rate)?.params();
        let mut fx = MixerEffect::new(fx_id, crate::model::EffectType::Clap);
        fx.plugin = Some(reference(info, params));
        return Ok(fx);
    }
    // la instancia de consulta se descarta aquí mismo, en el hilo que la creó
    let (mut instance, processor, params) = instantiate(&info.path, &info.id, sample_rate, None)?;
    if let Some(audio) = processor.into_clap() {
        deactivate(&mut instance, audio);
    }
    let mut fx = MixerEffect::new(fx_id, crate::model::EffectType::Clap);
    fx.plugin = Some(reference(info, params));
    Ok(fx)
}

pub fn new_instrument(info: &PluginInfo, sample_rate: f32) -> Result<PluginRef, String> {
    if let Some(found) = discover_remote(info, sample_rate, true) {
        let (params, state) = found?;
        let mut plugin = reference(info, params);
        plugin.state = state;
        return Ok(plugin);
    }
    if crate::vst3_fx::is_vst3(&info.path.to_string_lossy()) {
        let mut reference = reference(info, Vec::new());
        let instrument = crate::vst3_fx::Instrument::load(&reference, sample_rate)?;
        reference.params = instrument.params();
        reference.state = instrument.control().capture(&reference).ok();
        return Ok(reference);
    }
    let (mut instance, instrument, params) =
        instantiate_instrument(&info.path, &info.id, sample_rate, None)?;
    deactivate(&mut instance, instrument.into_audio());
    Ok(reference(info, params))
}

/// Con el aislamiento activado, los parámetros se leen en un proceso aparte (None si no está activado)
fn discover_remote(info: &PluginInfo, sample_rate: f32, instrument: bool) -> Option<Result<(Vec<PluginParam>, Option<String>), String>> {
    if !crate::remote::enabled() {
        return None;
    }
    let plugin = reference(info, Vec::new());
    if crate::guard::blocked().iter().any(|b| *b == plugin.path || *b == format!("id:{}", plugin.id)) {
        return Some(Err("Plugin bloqueado: provocó un cierre inesperado. Desbloquéalo en HERRAMIENTAS > Desbloquear plugins".into()));
    }
    Some(crate::remote::discover(&plugin, sample_rate, instrument))
}

fn reference(info: &PluginInfo, params: Vec<PluginParam>) -> PluginRef {
    PluginRef {
        path: info.path.to_string_lossy().into_owned(),
        id: info.id.clone(),
        name: info.name.clone(),
        params,
        state: None,
    }
}

/// Valores que el propio plugin dice tener (solo para pruebas)
#[cfg(test)]
pub fn current_values(mut instance: PluginInstance<Host>, params: &[PluginParam]) -> Vec<f64> {
    let handle = instance.plugin_handle();
    let extension = handle
        .get_extension::<PluginParams>()
        .expect("sin parámetros");
    params
        .iter()
        .map(|p| {
            ClapId::from_raw(p.id)
                .and_then(|id| extension.get_value(&handle, id))
                .unwrap_or(f64::NAN)
        })
        .collect()
}

/// A qué instancia se refiere una petición de la interfaz: (efecto o canal, plugin)
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Effect(u64, String),
    Instrument(String, String),
}

struct OpenWindow {
    target: Target,
    window: PluginWindow,
    /// último valor leído del plugin por parámetro
    seen: std::collections::HashMap<u32, f64>,
}

fn plugin_of<'a>(
    project: &'a mut crate::model::ProjectState,
    target: &Target,
) -> Option<&'a mut PluginRef> {
    let (plugin, wanted) = match target {
        Target::Effect(id, wanted) => (
            project
                .mixer_tracks
                .iter_mut()
                .flat_map(|t| &mut t.effects)
                .find(|f| f.id == *id)?
                .plugin
                .as_mut()?,
            wanted,
        ),
        Target::Instrument(id, wanted) => match &mut project
            .channels
            .iter_mut()
            .find(|c| &c.id == id)?
            .instrument
        {
            ChannelInstrument::Clap(p) => (p, wanted),
            _ => return None,
        },
    };
    (&plugin.id == wanted).then_some(plugin)
}

impl Drop for Rack {
    fn drop(&mut self) {
        self.close_window();
    }
}

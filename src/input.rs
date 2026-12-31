//! Entradas en vivo: teclado/controlador MIDI y grabación de micrófono o línea.
use crate::audio::AudioCommand;
use crate::model::SampleBuffer;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use crossbeam_channel::{Receiver, Sender, unbounded};
use midir::{Ignore, MidiInput, MidiInputConnection};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MidiNote {
    pub note: i32,
    /// 0.0 = nota soltada
    pub velocity: f32,
    /// Canal MIDI crudo (0..=15), para que la interfaz pueda distinguir notas de control (salto de
    /// marcador, silenciado de generador) de notas musicales normales: ver `App::record_midi_notes`.
    pub channel: u8,
}

/// Mensaje de canal validado. Los datos no pueden contener bytes de estado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MidiMessage {
    pub status: u8,
    pub data1: u8,
    pub data2: u8,
}

pub fn parse_message(msg: &[u8]) -> Option<MidiMessage> {
    let status = *msg.first()?;
    if !(0x80..=0xef).contains(&status) {
        return None;
    }
    let len = if matches!(status & 0xf0, 0xc0 | 0xd0) {
        2
    } else {
        3
    };
    if msg.len() < len || msg[1..len].iter().any(|b| *b >= 128) {
        return None;
    }
    Some(MidiMessage {
        status,
        data1: msg[1],
        data2: if len == 3 { msg[2] } else { 0 },
    })
}

pub fn parse_midi(msg: &[u8]) -> Option<MidiNote> {
    let message = parse_message(msg)?;
    let velocity = match message.status & 0xf0 {
        0x90 => message.data2 as f32 / 127.0,
        0x80 => 0.0,
        _ => return None,
    };
    Some(MidiNote {
        note: message.data1 as i32,
        velocity,
        channel: message.status & 0x0f,
    })
}

/// Mensajes de tiempo real (byte suelto, sin datos): lo único que hace falta para la
/// sincronización externa. `parse_message` los descarta a propósito (no son mensajes de canal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockEvent {
    /// 0xF8: un tick de reloj MIDI (24 por negra).
    Tick,
    /// 0xFA: arrancar desde el principio.
    Start,
    /// 0xFB: continuar desde donde estaba.
    Continue,
    /// 0xFC: parar.
    Stop,
}

/// Manda `item`; si la cola está llena, descarta el elemento más viejo en vez del nuevo y
/// reintenta. Así una ráfaga de eventos frecuentes (ticks de reloj, CCs) no se come un evento
/// más importante y menos frecuente (Start/Continue/Stop) que llega justo cuando está llena.
fn send_dropping_oldest<T>(tx: &Sender<T>, rx: &Receiver<T>, item: T) {
    if let Err(crossbeam_channel::TrySendError::Full(item)) = tx.try_send(item) {
        let _ = rx.try_recv();
        let _ = tx.try_send(item);
    }
}

fn parse_realtime(byte: u8) -> Option<ClockEvent> {
    match byte {
        0xf8 => Some(ClockEvent::Tick),
        0xfa => Some(ClockEvent::Start),
        0xfb => Some(ClockEvent::Continue),
        0xfc => Some(ClockEvent::Stop),
        _ => None,
    }
}

pub struct MidiHub {
    connections: Vec<(String, MidiInputConnection<()>)>,
    /// Puertos detectados a los que sí se pudo conectar.
    pub ports: Vec<String>,
    /// Puertos que el sistema listó pero fallaron al conectar (para el badge "FAIL" del diálogo).
    pub failed_ports: Vec<String>,
    /// Puertos detectados pero desactivados por el usuario, sin ni siquiera intentar conectarlos.
    /// Aparte de `ports`/`failed_ports` para que el diálogo los siga listando (si no, un puerto
    /// desactivado desaparecía de la vista y no había forma de reactivarlo).
    pub disabled_ports: Vec<String>,
    /// Copia de las notas para la interfaz (grabación en Piano Roll).
    pub events: Receiver<MidiNote>,
    events_tx: Sender<MidiNote>,
    pub controls: Receiver<MidiMessage>,
    controls_tx: Sender<MidiMessage>,
    /// Solo llega algo aquí del puerto marcado como fuente de sincronización externa.
    /// El instante va con cada evento porque lo pone el propio hilo de midir, en cuanto llega el
    /// byte: `update()` en `main.rs` solo los drena cada 16-250 ms, y varios ticks a la vez con la
    /// hora de cuando se procesan (no de cuando llegaron) arruinaría la estimación del BPM externo.
    pub clock: Receiver<(std::time::Instant, ClockEvent)>,
    clock_tx: Sender<(std::time::Instant, ClockEvent)>,
}

/// Tamaño de la cola de reloj/transporte (ver `MidiHub::clock`).
const CLOCK_QUEUE_CAPACITY: usize = 256;
/// Hueco que se deja siempre libre para Start/Continue/Stop: por debajo de este margen se dejan
/// de aceptar ticks nuevos (perder alguno no importa, hay otros 23 en el mismo pulso de negra),
/// para que una ráfaga larga de ticks durante un bloqueo de la interfaz (p. ej. un diálogo nativo
/// de archivo) no pueda desalojar un Stop que ya estaba en cola.
const CLOCK_TRANSPORT_RESERVE: usize = 8;

/// Un tick se descarta sin más si la cola está cerca de llenarse; Start/Continue/Stop siempre se
/// intentan mandar (hay hueco reservado para ellos, ver `CLOCK_TRANSPORT_RESERVE`).
fn should_queue_clock_event(event: ClockEvent, queue_len: usize) -> bool {
    event != ClockEvent::Tick || queue_len < CLOCK_QUEUE_CAPACITY - CLOCK_TRANSPORT_RESERVE
}

impl MidiHub {
    pub fn new(audio_tx: Sender<AudioCommand>) -> Self {
        let (events_tx, events) = unbounded();
        let (controls_tx, controls) = crossbeam_channel::bounded(1024);
        let (clock_tx, clock) = crossbeam_channel::bounded(CLOCK_QUEUE_CAPACITY);
        let mut hub = Self {
            connections: Vec::new(),
            ports: Vec::new(),
            failed_ports: Vec::new(),
            disabled_ports: Vec::new(),
            events,
            events_tx,
            controls_tx,
            controls,
            clock_tx,
            clock,
        };
        hub.rescan(audio_tx, &std::collections::BTreeMap::new(), None);
        hub
    }

    /// Para probar lo que depende de `events` sin un controlador MIDI real de por medio.
    #[cfg(test)]
    pub fn push_note_for_test(&self, note: MidiNote) {
        let _ = self.events_tx.send(note);
    }

    /// Para probar lo que depende de `clock` sin un controlador MIDI real de por medio.
    #[cfg(test)]
    pub fn push_clock_for_test(&self, event: ClockEvent) {
        let _ = self.clock_tx.send((std::time::Instant::now(), event));
    }

    /// Conecta las entradas MIDI detectadas, salvo las que `enabled` marca explícitamente como
    /// desactivadas (un puerto que no está en el mapa se trata como activado, para que un
    /// controlador recién enchufado funcione sin tener que ir a activarlo a mano). El puerto
    /// `sync_source`, si lo hay, recibe también los mensajes de tiempo real (reloj/transporte)
    /// que los demás descartan con `Ignore::All` (ruido para ellos, y la mayoría de controladores
    /// no los manda nunca de todos modos).
    pub fn rescan(
        &mut self,
        audio_tx: Sender<AudioCommand>,
        enabled: &std::collections::BTreeMap<String, bool>,
        sync_source: Option<&str>,
    ) {
        self.connections.clear();
        self.ports.clear();
        self.failed_ports.clear();
        self.disabled_ports.clear();
        let Ok(probe) = MidiInput::new("Rustbeat") else {
            return;
        };
        for port in probe.ports() {
            let name = probe
                .port_name(&port)
                .unwrap_or_else(|_| "Entrada MIDI".into());
            // Mismo motivo que en `midi_output_devices`: en ALSA el propio cliente Rustbeat (esta
            // entrada u otra, o la salida de `MasterSyncSender`) puede aparecer en su propia lista
            // de puertos; conectarse a sí mismo sería un bucle de reenvío sin sentido.
            if name.contains("Rustbeat") {
                continue;
            }
            if !enabled.get(&name).copied().unwrap_or(true) {
                self.disabled_ports.push(name);
                continue;
            }
            let Ok(mut input) = MidiInput::new("Rustbeat") else {
                continue;
            };
            let is_sync_source = sync_source == Some(name.as_str());
            // Ignore::None también deja pasar SysEx, pero el único consumidor de este puerto en
            // ese caso es parse_realtime/parse_message, que lo ignoran sin más.
            input.ignore(if is_sync_source { Ignore::None } else { Ignore::All });
            let (audio, ui) = (audio_tx.clone(), self.events_tx.clone());
            let (controls, overflow) = (self.controls_tx.clone(), self.controls.clone());
            let clock = self.clock_tx.clone();
            let connection = input.connect(
                &port,
                "rustbeat-in",
                move |_, msg, _| {
                    if is_sync_source {
                        if let Some(&byte) = msg.first() {
                            if let Some(event) = parse_realtime(byte) {
                                if should_queue_clock_event(event, clock.len()) {
                                    let _ = clock.try_send((std::time::Instant::now(), event));
                                }
                                return;
                            }
                        }
                    }
                    if let Some(message) = parse_message(msg) {
                        let _ = audio.send(AudioCommand::MidiInput(message));
                        if message.status & 0xf0 == 0xb0 {
                            send_dropping_oldest(&controls, &overflow, message);
                        }
                        if let Some(n) = parse_midi(msg) {
                            let _ = ui.send(n);
                        }
                    }
                },
                (),
            );
            match connection {
                Ok(c) => {
                    self.connections.push((name.clone(), c));
                    self.ports.push(name);
                }
                Err(_) => self.failed_ports.push(name),
            }
        }
    }
}

pub fn spanish_device_name(name: &str) -> String {
    match name {
        "Default Audio Device" => "Dispositivo de audio predeterminado".into(),
        other => other.into(),
    }
}

/// Puertos de salida MIDI reales del sistema, para la lista "Salida" del diálogo de ajustes.
pub fn midi_output_devices() -> Vec<String> {
    let Ok(output) = midir::MidiOutput::new("Rustbeat") else {
        return Vec::new();
    };
    output
        .ports()
        .iter()
        .filter_map(|p| output.port_name(p).ok())
        // En ALSA, cualquier cliente con un puerto abierto (incluido el propio Rustbeat, por sus
        // conexiones de entrada en `MidiHub::rescan`) sale en la enumeración de "destinos" de
        // salida. Mandarse el reloj a uno mismo no tiene sentido y además es un bucle.
        .filter(|name| !name.contains("Rustbeat"))
        .collect()
}

#[derive(Clone, Debug)]
pub struct RecordingRoute {
    pub mixer_track: usize,
    pub left: usize,
    pub right: Option<usize>,
}

/// Resolución de la onda en directo
pub const PEAK_FRAMES: usize = 512;

struct CaptureBlock {
    start_frame: usize,
    samples: Vec<f32>,
}

pub struct Recorder {
    _stream: cpal::Stream,
    collector: std::thread::JoinHandle<Vec<f32>>,
    first_capture: std::sync::Arc<parking_lot::Mutex<Option<std::time::Instant>>>,
    /// Pico (bits de f32) del último bloque capturado, para el medidor de la barra superior
    level: std::sync::Arc<std::sync::atomic::AtomicU32>,
    /// Pico por cada `PEAK_FRAMES` muestras grabadas, para dibujar la onda en directo
    peaks: std::sync::Arc<parking_lot::Mutex<Vec<f32>>>,
    dropped: std::sync::Arc<std::sync::atomic::AtomicU64>,
    total: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// Desbordamientos/cortes que reporta el propio driver (distinto de `dropped`, que es la cola
    /// interna de Rustbeat llenándose): esto es un xrun real del dispositivo de entrada.
    xruns: std::sync::Arc<std::sync::atomic::AtomicU32>,
    pub sample_rate: u32,
    pub channels: usize,
    pub device_name: String,
    /// Si el búfer pedido en Configuración de audio no lo admite esta entrada, el motivo por el
    /// que se grabó con el tamaño por defecto en su lugar.
    pub buffer_warning: Option<String>,
}

impl Recorder {
    /// Muestras descartadas por desbordamiento hasta ahora, mientras la toma sigue en curso
    pub fn dropped_now(&self) -> u64 {
        self.dropped.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Xruns reales del driver de entrada hasta ahora (ver el campo `xruns`)
    pub fn xruns_now(&self) -> u32 {
        self.xruns.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg(test)]
    pub fn start() -> Result<Self, String> {
        Self::start_with_monitor(None, true)
    }

    pub fn start_with_monitor(
        monitor: Option<crate::monitor::MonitorSend>,
        capture: bool,
    ) -> Result<Self, String> {
        let settings = crate::audio_settings::Settings::load();
        let host = crate::audio_settings::preferred_host(&settings);
        let device = if let Some(name) = &settings.input_device {
            crate::audio_settings::find_device(true, name, &settings)
                .ok_or_else(|| format!("La entrada seleccionada no está disponible: {name}"))?
        } else {
            host.default_input_device()
                .ok_or("No hay ninguna entrada de audio")?
        };
        let device_name = device
            .description()
            .map(|d| spanish_device_name(d.name()))
            .unwrap_or_else(|_| "Entrada predeterminada".into());
        let (supported, mut buffer_warning) =
            crate::audio_settings::input_config(&device, &settings)?;
        let format = supported.sample_format();
        let sample_rate = supported.sample_rate();
        let channels = supported.channels() as usize;
        if channels == 0 {
            return Err("La entrada no tiene canales".into());
        }
        let mut config: cpal::StreamConfig = supported.into();
        if buffer_warning.is_none() {
            if let Some(frames) = settings.buffer_frames {
                config.buffer_size = cpal::BufferSize::Fixed(frames);
            }
        }
        let (tx, blocks) = crossbeam_channel::bounded::<CaptureBlock>(64);
        let (free_tx, free) = crossbeam_channel::bounded(64);
        for _ in 0..64 {
            free_tx
                .send(Vec::with_capacity(CAPTURE_FRAMES * channels))
                .map_err(|e| e.to_string())?;
        }
        let dropped = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let total = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let xruns = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let first_capture = std::sync::Arc::new(parking_lot::Mutex::new(None));
        // Función en vez de cerrarla sobre `tx`/`free`: si el búfer pedido no arranca de
        // verdad (el chequeo de rangos admitidos no lo detectó antes), hace falta reintentar
        // con el tamaño por defecto, y eso exige volver a llamar con las mismas colas.
        let build = |config: cpal::StreamConfig,
                     tx: Sender<CaptureBlock>,
                     free: Receiver<Vec<f32>>|
         -> Result<cpal::Stream, String> {
            match format {
                SampleFormat::F32 => input_stream::<f32>(
                    &device, config, tx, free, dropped.clone(), total.clone(), xruns.clone(), monitor.clone(),
                    capture, first_capture.clone(),
                ),
                SampleFormat::F64 => input_stream::<f64>(
                    &device, config, tx, free, dropped.clone(), total.clone(), xruns.clone(), monitor.clone(),
                    capture, first_capture.clone(),
                ),
                SampleFormat::I8 => input_stream::<i8>(
                    &device, config, tx, free, dropped.clone(), total.clone(), xruns.clone(), monitor.clone(),
                    capture, first_capture.clone(),
                ),
                SampleFormat::I16 => input_stream::<i16>(
                    &device, config, tx, free, dropped.clone(), total.clone(), xruns.clone(), monitor.clone(),
                    capture, first_capture.clone(),
                ),
                SampleFormat::I24 => input_stream::<cpal::I24>(
                    &device, config, tx, free, dropped.clone(), total.clone(), xruns.clone(), monitor.clone(),
                    capture, first_capture.clone(),
                ),
                SampleFormat::I32 => input_stream::<i32>(
                    &device, config, tx, free, dropped.clone(), total.clone(), xruns.clone(), monitor.clone(),
                    capture, first_capture.clone(),
                ),
                SampleFormat::I64 => input_stream::<i64>(
                    &device, config, tx, free, dropped.clone(), total.clone(), xruns.clone(), monitor.clone(),
                    capture, first_capture.clone(),
                ),
                SampleFormat::U8 => input_stream::<u8>(
                    &device, config, tx, free, dropped.clone(), total.clone(), xruns.clone(), monitor.clone(),
                    capture, first_capture.clone(),
                ),
                SampleFormat::U16 => input_stream::<u16>(
                    &device, config, tx, free, dropped.clone(), total.clone(), xruns.clone(), monitor.clone(),
                    capture, first_capture.clone(),
                ),
                SampleFormat::U24 => input_stream::<cpal::U24>(
                    &device, config, tx, free, dropped.clone(), total.clone(), xruns.clone(), monitor.clone(),
                    capture, first_capture.clone(),
                ),
                SampleFormat::U32 => input_stream::<u32>(
                    &device, config, tx, free, dropped.clone(), total.clone(), xruns.clone(), monitor.clone(),
                    capture, first_capture.clone(),
                ),
                SampleFormat::U64 => input_stream::<u64>(
                    &device, config, tx, free, dropped.clone(), total.clone(), xruns.clone(), monitor.clone(),
                    capture, first_capture.clone(),
                ),
                other => Err(format!("Formato de entrada no compatible: {other}")),
            }
        };
        let fixed_requested = buffer_warning.is_none() && settings.buffer_frames.is_some();
        let stream = match build(config, tx.clone(), free.clone()) {
            Ok(stream) => stream,
            Err(err) if fixed_requested => {
                config.buffer_size = cpal::BufferSize::Default;
                buffer_warning = Some(format!(
                    "El búfer de entrada pedido no lo admite este dispositivo ({err}); se usa el tamaño por defecto."
                ));
                build(config, tx, free)?
            }
            Err(err) => return Err(err),
        };
        let level = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let level_writer = level.clone();
        let peaks = std::sync::Arc::new(parking_lot::Mutex::new(Vec::<f32>::new()));
        let peaks_writer = peaks.clone();
        let collector = std::thread::spawn(move || {
            let mut captured = Vec::new();
            while let Ok(block) = blocks.recv() {
                let peak = block.samples.iter().fold(0.0f32, |m, v| m.max(v.abs()));
                level_writer.store(peak.to_bits(), std::sync::atomic::Ordering::Relaxed);
                {
                    let mut out = peaks_writer.lock();
                    for (n, frame) in block.samples.chunks(channels).enumerate() {
                        let bucket = (block.start_frame + n) / PEAK_FRAMES;
                        if out.len() <= bucket {
                            out.resize(bucket + 1, 0.0);
                        }
                        let v = frame.iter().fold(0.0f32, |m, s| m.max(s.abs()));
                        out[bucket] = out[bucket].max(v);
                    }
                }
                // Si la máquina se saturó, conserva el tiempo de la toma rellenando el hueco.
                let expected = block.start_frame * channels;
                if captured.len() < expected {
                    captured.resize(expected, 0.0);
                }
                captured.extend_from_slice(&block.samples);
                let _ = free_tx.try_send(block.samples);
            }
            captured
        });
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self {
            _stream: stream,
            collector,
            first_capture,
            level,
            peaks,
            dropped,
            total,
            xruns,
            sample_rate,
            channels,
            device_name,
            buffer_warning,
        })
    }

    pub fn peaks(&self) -> std::sync::Arc<parking_lot::Mutex<Vec<f32>>> {
        self.peaks.clone()
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(std::sync::atomic::Ordering::Relaxed))
    }

    pub fn first_capture_time(&self) -> Option<std::time::Instant> {
        *self.first_capture.lock()
    }

    pub fn validate_routes(&self, routes: &[RecordingRoute]) -> Result<(), String> {
        for route in routes {
            if route.left >= self.channels || route.right.is_some_and(|r| r >= self.channels) {
                return Err(format!(
                    "La pista {} pide una entrada inexistente; el dispositivo tiene {} canales",
                    route.mixer_track, self.channels
                ));
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn finish(self, name: String) -> Result<SampleBuffer, String> {
        let route = RecordingRoute {
            mixer_track: 0,
            left: 0,
            right: (self.channels > 1).then_some(1),
        };
        let (mut tracks, _) = self.finish_tracks(name, &[route])?;
        Ok(tracks.remove(0).1)
    }

    pub fn finish_tracks(
        self,
        name: String,
        routes: &[RecordingRoute],
    ) -> Result<(Vec<(usize, SampleBuffer)>, u64), String> {
        self.validate_routes(routes)?;
        let Self {
            _stream,
            collector,
            dropped,
            total,
            sample_rate,
            channels,
            ..
        } = self;
        drop(_stream);
        let mut captured = collector
            .join()
            .map_err(|_| "El hilo de grabación terminó inesperadamente".to_string())?;
        let frames = total.load(std::sync::atomic::Ordering::Relaxed) as usize;
        captured.resize(frames * channels, 0.0);
        if captured.is_empty() {
            return Err("No se ha recibido audio de la entrada".into());
        }
        let tracks = split_recording(&captured, channels, sample_rate, &name, routes)?;
        Ok((tracks, dropped.load(std::sync::atomic::Ordering::Relaxed)))
    }
}

pub fn split_recording(
    data: &[f32],
    channels: usize,
    sample_rate: u32,
    name: &str,
    routes: &[RecordingRoute],
) -> Result<Vec<(usize, SampleBuffer)>, String> {
    if channels == 0 || data.len() % channels != 0 {
        return Err("Datos de grabación incompletos".into());
    }
    let mut tracks = Vec::with_capacity(routes.len());
    for route in routes {
        if route.left >= channels || route.right.is_some_and(|r| r >= channels) {
            return Err("Canal de entrada fuera de rango".into());
        }
        let mut left = Vec::with_capacity(data.len() / channels);
        let mut right = Vec::with_capacity(data.len() / channels);
        for frame in data.chunks_exact(channels) {
            left.push(frame[route.left]);
            right.push(frame[route.right.unwrap_or(route.left)]);
        }
        tracks.push((
            route.mixer_track,
            SampleBuffer {
                name: format!("{name}_pista_{:02}", route.mixer_track),
                sample_rate,
                left,
                right,
            },
        ));
    }
    Ok(tracks)
}

const CAPTURE_FRAMES: usize = 2048;

/// Instante real en que se capturó la muestra en `cursor`, a partir del retardo que cpal reporta
/// entre "captura" y "callback" para este bloque. Pura para poder probarla sin dispositivo real:
/// el resultado debe recuperar el mismo instante de inicio sin importar en qué bloque cuaje el
/// aviso (`first_capture`). No cambiar esta cuenta sin volver a pasar esa prueba.
fn capture_instant(
    now: std::time::Instant,
    callback_to_capture_delay: std::time::Duration,
    cursor: usize,
    input_rate: u32,
) -> Option<std::time::Instant> {
    let elapsed = std::time::Duration::from_secs_f64(cursor as f64 / input_rate as f64);
    now.checked_sub(callback_to_capture_delay + elapsed)
}

fn input_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    tx: Sender<CaptureBlock>,
    free: Receiver<Vec<f32>>,
    dropped: std::sync::Arc<std::sync::atomic::AtomicU64>,
    total: std::sync::Arc<std::sync::atomic::AtomicU64>,
    xruns: std::sync::Arc<std::sync::atomic::AtomicU32>,
    monitor: Option<crate::monitor::MonitorSend>,
    capture: bool,
    first_capture: std::sync::Arc<parking_lot::Mutex<Option<std::time::Instant>>>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let input_rate = config.sample_rate;
    let mut cursor = 0usize;
    let mut stamped = false;
    device
        .build_input_stream(
            config,
            move |data: &[T], info: &cpal::InputCallbackInfo| {
                if capture && !stamped && !data.is_empty() {
                    let stamp = info.timestamp();
                    if let Some(delay) = stamp.callback.checked_duration_since(stamp.capture) {
                        if let Some(time) =
                            capture_instant(std::time::Instant::now(), delay, cursor, input_rate)
                        {
                            if let Some(mut slot) = first_capture.try_lock() {
                                *slot = Some(time);
                                stamped = true;
                            }
                        }
                    }
                }
                if let Some(monitor) = &monitor {
                    monitor.note_input_block(data.len() / channels);
                    monitor.note_input_rate(input_rate);
                    for source in data.chunks_exact(channels) {
                        let mut frame = crate::monitor::InputFrame {
                            samples: [0.0; 64],
                            channels: channels.min(64),
                            sample_rate: input_rate,
                        };
                        for (dst, sample) in frame.samples.iter_mut().zip(source) {
                            *dst = sample.to_sample::<f32>();
                        }
                        monitor.send(frame);
                    }
                }
                if !capture {
                    return;
                }
                for chunk in data.chunks(CAPTURE_FRAMES * channels) {
                    let frames = chunk.len() / channels;
                    if let Ok(mut samples) = free.try_recv() {
                        samples.clear();
                        samples.extend(chunk.iter().map(|v| v.to_sample::<f32>()));
                        if tx
                            .try_send(CaptureBlock {
                                start_frame: cursor,
                                samples,
                            })
                            .is_err()
                        {
                            dropped.fetch_add(frames as u64, std::sync::atomic::Ordering::Relaxed);
                        }
                    } else {
                        dropped.fetch_add(frames as u64, std::sync::atomic::Ordering::Relaxed);
                    }
                    cursor += frames;
                }
                total.store(cursor as u64, std::sync::atomic::Ordering::Relaxed);
            },
            move |error| {
                eprintln!("Error en la entrada de audio: {error}");
                if error.kind() == cpal::ErrorKind::Xrun {
                    xruns.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            },
            None,
        )
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_is_always_queued_even_when_a_tick_flood_fills_the_reserve() {
        // Con la cola llena de ticks (incluso justo hasta el límite del hueco reservado),
        // Start/Continue/Stop siempre deben poder encolarse; un tick nuevo en ese punto, no.
        for len in [0, CLOCK_QUEUE_CAPACITY - CLOCK_TRANSPORT_RESERVE - 1, CLOCK_QUEUE_CAPACITY - 1] {
            assert!(should_queue_clock_event(ClockEvent::Stop, len), "len={len}");
            assert!(should_queue_clock_event(ClockEvent::Start, len), "len={len}");
            assert!(should_queue_clock_event(ClockEvent::Continue, len), "len={len}");
        }
        assert!(should_queue_clock_event(
            ClockEvent::Tick,
            CLOCK_QUEUE_CAPACITY - CLOCK_TRANSPORT_RESERVE - 1
        ));
        assert!(!should_queue_clock_event(
            ClockEvent::Tick,
            CLOCK_QUEUE_CAPACITY - CLOCK_TRANSPORT_RESERVE
        ));
    }

    #[test]
    fn send_dropping_oldest_never_loses_the_newest_item_once_the_queue_is_full() {
        let (tx, rx) = crossbeam_channel::bounded(2);
        send_dropping_oldest(&tx, &rx, 1);
        send_dropping_oldest(&tx, &rx, 2);
        // Llena: el siguiente envío debe descartar el 1 (el más viejo), no el 3 (el que llega).
        send_dropping_oldest(&tx, &rx, 3);
        assert_eq!(rx.try_recv(), Ok(2));
        assert_eq!(rx.try_recv(), Ok(3));
    }

    #[test]
    fn capture_instant_recovers_the_same_real_start_whether_the_stamp_lands_on_the_first_block_or_a_later_one() {
        // t0: instante real en que se capturó la muestra 0 de la toma. Si el aviso cuaja en el
        // primer bloque que llega (lo normal), "ahora" es t0 + delay y cursor = 0. Si se retrasa a
        // un bloque posterior (el primero llegó vacío, o no se pudo bloquear `first_capture`),
        // "ahora" es t0 + cursor/frecuencia + delay: la cuenta debe seguir recuperando el mismo t0,
        // sea cual sea el motivo del retraso (incluido un búfer de entrada mayor).
        let t0 = std::time::Instant::now();
        let rate = 48000u32;
        let delay = std::time::Duration::from_millis(5);
        let stamped_on_first_block = capture_instant(t0 + delay, delay, 0, rate).unwrap();
        let cursor_at_later_stamp = 2048; // un bloque entero ya procesado antes de poder avisar
        let elapsed =
            std::time::Duration::from_secs_f64(cursor_at_later_stamp as f64 / rate as f64);
        let stamped_on_a_later_block =
            capture_instant(t0 + elapsed + delay, delay, cursor_at_later_stamp, rate).unwrap();
        let diff = stamped_on_first_block.max(stamped_on_a_later_block)
            - stamped_on_first_block.min(stamped_on_a_later_block);
        assert!(
            diff < std::time::Duration::from_micros(50),
            "ambos deben recuperar el mismo instante real de inicio: diff={diff:?}"
        );
    }
}

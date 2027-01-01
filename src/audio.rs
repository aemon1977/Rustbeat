use crate::audio_settings::ResamplingQuality;
use crate::dsp::{DrumVoice, EffectDspInstance, MetronomeVoice, SamplerVoice, SynthVoice};
use crate::fm::FmVoice;
use crate::model::{
    Channel, ChannelInstrument, ClipKind, DrumParams, DrumType, LoopMode, MAX_INSERT, MIXER_TRACKS,
    Pattern, ProjectState, SampleBuffer, SynthParams,
};
use crossbeam_channel::{Sender, unbounded};
use parking_lot::Mutex;
#[cfg(test)]
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::time::Instant;

/// Envoltorio para compartir un puntero entre hilos: `*mut T` no es `Sync` por defecto, pero aquí
/// es seguro siempre que cada valor de `i` se entregue a un único hilo una sola vez mientras el
/// puntero esté vivo (lo garantiza quien construye el `SyncPtr`, no el tipo en sí).
struct SyncPtr<T>(*mut T);
// A mano en vez de `#[derive(Clone, Copy)]`: el derive añadiría `T: Copy`, que un `*mut T`
// no necesita (copiar un puntero no copia lo que señala).
impl<T> Clone for SyncPtr<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for SyncPtr<T> {}
unsafe impl<T: Send> Sync for SyncPtr<T> {}
unsafe impl<T: Send> Send for SyncPtr<T> {}
impl<T> SyncPtr<T> {
    // Un método en vez de leer el campo `.0` directamente: así la captura precisa de la clausura
    // (edición 2021) agarra todo `SyncPtr` (que sí es `Sync`) en vez de desenvolverlo hasta el
    // `*mut T` de dentro (que no lo es).
    unsafe fn get(&self, i: usize) -> *mut T {
        unsafe { self.0.add(i) }
    }
}

pub enum AudioCommand {
    /// Instrumento CLAP para el canal indicado
    AddInstrument(String, Box<crate::instrument::HostedInstrument>),
    /// Procesador de un plugin CLAP para el efecto indicado
    AddPlugin(u64, Box<crate::clap_host::Processor>),
    Play,
    Pause,
    Stop,
    Panic,
    SeekStep(f32),
    SyncProject(Box<ProjectState>),
    PreviewChannelNoteOn {
        channel_id: String,
        note: i32,
        velocity: f32,
    },
    PreviewDrum(DrumType),
    PreviewSynthNoteOn {
        params: SynthParams,
        note: i32,
        velocity: f32,
    },
    PreviewNoteOff {
        note: i32,
    },
    /// Nota de un controlador MIDI; suena en el canal seleccionado
    #[cfg(test)]
    MidiNote(crate::input::MidiNote),
    MidiInput(crate::input::MidiMessage),
    /// Escuchar un archivo desde el Explorador (sustituye a la escucha anterior)
    PreviewSample(Arc<SampleBuffer>),
    PreviewStop,
    PreviewVolume(f32),
    /// Mientras se graba, la canción no vuelve al principio del bucle
    SetRecording(bool),
    MarkRecording(u64),
    /// Cuenta atrás antes de reproducir: clics del metrónomo sin avanzar el cabezal (en pasos)
    CountIn(f64),
    /// Metrónomo audible mientras se graba aunque esté apagado en el proyecto
    ClickWhileRecording(bool),
    SetMonitor(Option<Box<crate::monitor::MonitorReader>>),
    /// Oír la entrada en las inserciones armadas para grabar (o en la seleccionada si no hay ninguna)
    MonitorAll(bool),
    /// Ajustes de la pestaña MIDI que afectan al motor, aplicados en caliente al guardar.
    SetMidiBehavior(crate::audio_settings::LiveMidiBehavior),
}

#[derive(Clone, Copy)]
pub struct RecordingMarker {
    pub token: u64,
    pub step: f32,
    pub playback: std::time::Instant,
}

struct BendPlayer {
    channel_id: String,
    note_id: u64,
    note: i32,
    kind: u8,
    curve: Vec<(f32, f32)>,
    age: f32,
    /// último valor enviado al instrumento (para no repetir eventos iguales)
    sent: f32,
}

/// Semitonos de una curva de bend (pasos, semitonos) en el paso `t`: interpola; antes del primer punto vale el primero
pub fn bend_at(curve: &[(f32, f32)], t: f32) -> f32 {
    let Some(first) = curve.first() else { return 0.0 };
    if t <= first.0 {
        return first.1;
    }
    for pair in curve.windows(2) {
        if t <= pair[1].0 {
            let span = (pair[1].0 - pair[0].0).max(f32::EPSILON);
            return pair[0].1 + (pair[1].1 - pair[0].1) * ((t - pair[0].0) / span);
        }
    }
    curve.last().map_or(0.0, |p| p.1)
}

/// Foto coherente del transporte, publicada una vez por buffer de audio y consumida por
/// `MasterSyncSender` (`src/midi_sync.rs`) para decidir qué mandar por MIDI. Todo en pasos
/// (steps), como el resto del motor; el hilo de sincronización los convierte a ticks de 24 ppqn.
#[derive(Clone, Copy)]
pub struct ClockSnapshot {
    /// Transporte realmente sonando (no durante la cuenta atrás: ver `AudioCore::render_block`).
    pub running: bool,
    /// Crece cada vez que arranca una tanda de reproducción nueva (Play, un seek, fin de cuenta
    /// atrás). Un cambio de época con `running` ya a true es un reinicio (p. ej. un seek durante
    /// la reproducción), no una continuación.
    pub epoch: u32,
    /// Paso en el que empezó la tanda actual (la época de arriba).
    pub origin: f64,
    /// Paso actual del cabezal, en el momento de esta foto (no necesariamente el mismo "origin":
    /// puede llevar ya varias vueltas de bucle). Lo usa un sender que arranca a mitad de
    /// reproducción, que no vivió el `origin` real y necesita la posición actual para su SPP.
    pub position: f64,
    /// Pasos avanzados desde `origin`, monótono incluso a través de un bucle.
    pub steps: f64,
    pub steps_per_sec: f64,
    /// Instante (reloj del sistema) al que corresponde este `steps`/`position`: el final del
    /// buffer que se acaba de procesar, no el momento de publicarlo.
    pub end_at: Instant,
}

pub struct AudioTelemetry {
    pub is_playing: AtomicBool,
    pub recording_marker: Mutex<Option<RecordingMarker>>,
    pub playhead_step_bits: AtomicU32,
    pub active_voices: AtomicU32,
    pub cpu_pct_bits: AtomicU32,
    pub xruns: AtomicU32,
    pub stream_errors: AtomicU32,
    pub buffer_frames: AtomicU32,
    /// Veces que se ha invocado el callback de salida desde que arrancó el motor (diagnóstico:
    /// ver `rustbeat --asio-probe`). Se incrementa siempre, independientemente de `is_playing`.
    pub output_callbacks: std::sync::atomic::AtomicU64,
    /// Retardo (en frames de entrada) que de verdad guarda la cola del monitor; 0 si no hay monitor activo
    pub monitor_queue_frames: AtomicU32,
    /// Frames perdidos por desbordamiento del canal del monitor (cola llena) desde que arrancó el motor
    pub monitor_lost_frames: AtomicU32,
    /// Canales de salida del dispositivo abierto (0 = aún no se sabe)
    pub device_channels: AtomicU32,
    pub compensation_frames: AtomicU32,
    pub compensation_limited: AtomicBool,
    pub peaks_l: [AtomicU32; MIXER_TRACKS],
    pub peaks_r: [AtomicU32; MIXER_TRACKS],
    pub scope: Mutex<Vec<f32>>,
    pub audio_device_name: Mutex<String>,
    /// Pista cuyo sonido (tras sus efectos) muestra el analizador del EQ
    pub analyzer_track: AtomicU32,
    pub analyzer: Mutex<Vec<f32>>,
    /// Cambios de expresión por nota (MPE) mientras suena el transporte: (nota, EXPR_*, valor, paso)
    pub expression: Mutex<Vec<(i32, u8, f32, f32)>>,
    /// Foto del transporte para `MasterSyncSender` (ver `ClockSnapshot`). Un `Mutex` normal, no
    /// atómicos sueltos: el hilo de sincronización necesita los campos todos a la vez y coherentes
    /// entre sí (una `epoch` nueva con un `origin` todavía del paso anterior le haría mandar
    /// Start/Continue mal). El callback de audio usa `try_lock` y se salta la publicación si está
    /// ocupado (prioriza el audio real); el hilo de sincronización no es tiempo real y puede esperar.
    pub clock: Mutex<ClockSnapshot>,
    /// Resultado real de pedirle al sistema operativo la prioridad del hilo de audio: ver las
    /// constantes `PRIORITY_*`. Empieza en `PRIORITY_NORMAL` y lo fija el propio hilo en su primer
    /// callback (no se puede saber antes de que el hilo exista de verdad).
    pub priority_status: AtomicU8,
    /// «Safe overloads» está cediendo la prioridad ahora mismo porque el callback iba muy justo
    /// de tiempo varias veces seguidas (ver `output_stream`).
    pub safe_overload_active: AtomicBool,
    /// El motor activo ahora mismo abrió de verdad el host ASIO (no solo lo pide `Settings`: ver
    /// `AudioEngineHandle::start`). Gatea el botón «Mostrar panel ASIO» en el diálogo de ajustes.
    pub using_asio: AtomicBool,
}

/// No se pidió ninguna prioridad especial (nivel 0): comportamiento de siempre.
pub const PRIORITY_NORMAL: u8 = 0;
/// El sistema operativo concedió tiempo real (`SCHED_FIFO`/`SetThreadPriority` alto).
pub const PRIORITY_REALTIME: u8 = 1;
/// Tiempo real denegado; se consiguió al menos bajar el "nice" (más CPU, sin tiempo real).
pub const PRIORITY_NICE_ONLY: u8 = 2;
/// El sistema operativo denegó tanto el tiempo real como el ajuste de "nice": no se consiguió nada.
pub const PRIORITY_DENIED: u8 = 3;

/// Aplica la prioridad pedida (0 normal, 1 alta, 2 máxima) al hilo que la llama, y devuelve lo que
/// de verdad se consiguió: nunca se finge un éxito que el sistema operativo no concedió. Se debe
/// llamar una sola vez, desde dentro del propio hilo de audio (el callback de cpal se ejecuta en
/// un hilo que gestiona la librería, no uno que podamos nombrar desde fuera).
#[cfg(unix)]
fn apply_audio_thread_priority(level: u8) -> u8 {
    if level == 0 {
        // «Overloads seguros» cediendo: hay que devolver de verdad el hilo a SCHED_OTHER/nice 0,
        // si no, como pedir tiempo real pudo haber subido ambos, se quedaría con la prioridad alta
        // de antes y el aviso de "cediendo prioridad" en el diálogo sería mentira.
        unsafe {
            let param: libc::sched_param = std::mem::zeroed();
            let _ = libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_OTHER, &param);
            let _ = libc::setpriority(libc::PRIO_PROCESS, 0, 0);
        }
        return PRIORITY_NORMAL;
    }
    unsafe {
        let mut param: libc::sched_param = std::mem::zeroed();
        param.sched_priority = if level >= 2 { 20 } else { 10 };
        if libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_FIFO, &param) == 0 {
            return PRIORITY_REALTIME;
        }
        let nice = if level >= 2 { -19 } else { -10 };
        if libc::setpriority(libc::PRIO_PROCESS, 0, nice) == 0 {
            return PRIORITY_NICE_ONLY;
        }
    }
    PRIORITY_DENIED
}

/// Sin hardware Windows a mano para probarlo de verdad: usa `SetThreadPriority` directamente por
/// FFI (sin añadir una dependencia nueva solo para esto) porque no hay ninguna API equivalente al
/// SCHED_FIFO de POSIX en Windows, es su propia manera de pedir prioridad alta a un hilo.
#[cfg(windows)]
fn apply_audio_thread_priority(level: u8) -> u8 {
    const THREAD_PRIORITY_NORMAL: i32 = 0;
    const THREAD_PRIORITY_HIGHEST: i32 = 2;
    const THREAD_PRIORITY_TIME_CRITICAL: i32 = 15;
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn SetThreadPriority(thread: isize, priority: i32) -> i32;
    }
    if level == 0 {
        // Igual que en Unix: al ceder hay que devolver de verdad el hilo a la prioridad normal.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_NORMAL) };
        return PRIORITY_NORMAL;
    }
    let want = if level >= 2 { THREAD_PRIORITY_TIME_CRITICAL } else { THREAD_PRIORITY_HIGHEST };
    let ok = unsafe { SetThreadPriority(GetCurrentThread(), want) != 0 };
    if ok { PRIORITY_REALTIME } else { PRIORITY_DENIED }
}

impl AudioTelemetry {
    pub fn new(device_name: String) -> Self {
        Self {
            is_playing: AtomicBool::new(false),
            recording_marker: Mutex::new(None),
            playhead_step_bits: AtomicU32::new(0.0f32.to_bits()),
            active_voices: AtomicU32::new(0),
            cpu_pct_bits: AtomicU32::new(0.0f32.to_bits()),
            xruns: AtomicU32::new(0),
            stream_errors: AtomicU32::new(0),
            buffer_frames: AtomicU32::new(0),
            output_callbacks: std::sync::atomic::AtomicU64::new(0),
            monitor_queue_frames: AtomicU32::new(0),
            monitor_lost_frames: AtomicU32::new(0),
            device_channels: AtomicU32::new(0),
            compensation_frames: AtomicU32::new(0),
            compensation_limited: AtomicBool::new(false),
            peaks_l: std::array::from_fn(|_| AtomicU32::new(0.0f32.to_bits())),
            peaks_r: std::array::from_fn(|_| AtomicU32::new(0.0f32.to_bits())),
            scope: Mutex::new(vec![0.0; 128]),
            audio_device_name: Mutex::new(device_name),
            analyzer_track: AtomicU32::new(0),
            analyzer: Mutex::new(vec![0.0; crate::eq::SPECTRUM_SIZE]),
            expression: Mutex::new(Vec::new()),
            clock: Mutex::new(ClockSnapshot {
                running: false,
                epoch: 0,
                origin: 0.0,
                position: 0.0,
                steps: 0.0,
                steps_per_sec: 0.0,
                end_at: Instant::now(),
            }),
            priority_status: AtomicU8::new(PRIORITY_NORMAL),
            safe_overload_active: AtomicBool::new(false),
            using_asio: AtomicBool::new(false),
        }
    }

    pub fn playhead_step(&self) -> f32 {
        f32::from_bits(self.playhead_step_bits.load(Ordering::Relaxed))
    }

    pub fn cpu_pct(&self) -> f32 {
        f32::from_bits(self.cpu_pct_bits.load(Ordering::Relaxed))
    }

    pub fn peak(&self, mixer_idx: usize) -> (f32, f32) {
        if mixer_idx >= MIXER_TRACKS {
            return (0.0, 0.0);
        }
        (
            f32::from_bits(self.peaks_l[mixer_idx].load(Ordering::Relaxed)),
            f32::from_bits(self.peaks_r[mixer_idx].load(Ordering::Relaxed)),
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MpeRole {
    None,
    Manager,
    Member,
}

pub const DIRECT_PAIRS: usize = 8;

struct LiveMidiRoute {
    channel_id: String,
    plugin_key: u8,
    /// Nota que realmente suena (igual a la tecla física salvo en "Omni Preview", donde siempre
    /// es Do4/60 sin importar qué tecla disparó el canal): hace falta guardarla para poder soltar
    /// la voz correcta, ya que la clave del mapa (`channel`, tecla física) puede no coincidir.
    sounding_note: i32,
}

/// Ver el campo `track_scratch` de `AudioCore`. `peak` y `active` se acumulan en la fase B (una
/// pista por hilo, si no se tocara nunca `peaks_l`/`peaks_r` directamente ahí: eso sí se pisaría
/// entre pistas) y se vuelcan a `peaks_l`/`peaks_r` y a `direct_used` en una pasada final en serie.
#[derive(Clone, Copy)]
struct TrackScratch {
    input: [[f32; 2]; 64],
    main: [[f32; 2]; 64],
    peak: [f32; 2],
    active: bool,
}

impl Default for TrackScratch {
    fn default() -> Self {
        Self {
            input: [[0.0; 2]; 64],
            main: [[0.0; 2]; 64],
            peak: [0.0; 2],
            active: false,
        }
    }
}

pub struct AudioCore {
    pub sample_rate: f32,
    pub playing: bool,
    pub playhead_step: f64,
    pub just_started: bool,
    /// Época del reloj MIDI maestro: crece cada vez que arranca una tanda de reproducción nueva
    /// (Play, un seek, o que termine la cuenta atrás), para que `MasterSyncSender` sepa que debe
    /// reiniciar en vez de seguir sumando ticks a una tanda anterior.
    clock_epoch: u32,
    /// Paso donde empezó la tanda actual (lo que vale `playhead_step` al fijar `clock_epoch`).
    clock_origin: f64,
    /// Pasos avanzados desde `clock_origin`, monotono incluso si el bucle hace que `playhead_step`
    /// retroceda — de ahí que `MasterSyncSender` derive los ticks de esto y no de `playhead_step`.
    clock_steps: f64,
    pub project: ProjectState,
    pub synth_voices: Vec<SynthVoice>,
    pub fm_voices: Vec<FmVoice>,
    pub drum_voices: Vec<DrumVoice>,
    pub sampler_voices: Vec<SamplerVoice>,
    pub metronome_voices: Vec<MetronomeVoice>,
    pub mixer_fx: Vec<Vec<(u64, EffectDspInstance)>>,
    /// Ecualizador integrado de cada pista del Mezclador
    track_eq: Vec<crate::eq::ParamEqDsp>,
    seed_counter: u32,
    recording_audio: bool,
    /// `pub(crate)`: el callback real de cpal lo limpia tras la primera marca de alineación (ver
    /// `start_stream`); las pruebas lo simulan directamente para no depender de ese callback.
    pub(crate) recording_marker: Option<u64>,
    count_in: f64,
    count_in_elapsed: f64,
    click_recording: bool,
    monitor: Option<Box<crate::monitor::MonitorReader>>,
    monitor_all: bool,
    routing: crate::routing::Plan,
    compensation: crate::routing::Compensation,
    /// Retardo elegido por el usuario en cada inserto (`MixerTrack::delay_ms`)
    user_delay: Vec<crate::routing::StereoDelay>,
    /// Lo mismo para la señal que sale por los envíos (una sola línea por inserto)
    user_delay_send: Vec<crate::routing::StereoDelay>,
    /// Retardo global que permite «adelantar» una pista: es lo que se retrasa todo lo demás
    user_delay_bus0: crate::routing::StereoDelay,
    user_extra: usize,
    instrument_delays: std::collections::HashMap<String, crate::routing::StereoDelay>,
    midi_routes: std::collections::HashMap<(u8, i32), LiveMidiRoute>,
    midi_deferred: std::collections::HashSet<(u8, i32)>,
    midi_sustain: [bool; 16],
    /// Ajustes en caliente de la pestaña MIDI que afectan a cómo se interpretan notas/CC aquí.
    midi_behavior: crate::audio_settings::LiveMidiBehavior,
    /// Objetivos de automatización que ya "engancharon" el pickup, con el último valor que se les
    /// escribió (ver `midi_control::apply_binding_with_pickup`, que se rearma solo si ese valor ya
    /// no coincide con el leído): copia independiente de la de `main.rs`, porque el motor de audio
    /// aplica CC/NRPN directamente desde el MIDI crudo, sin pasar por `AudioCommand::SyncProject`
    /// (si no, mover un fader fuera de grabación no sonaría hasta el siguiente sync).
    pickup_caught_up: Vec<(crate::model::AutoTarget, f32)>,
    /// Pitch bend por canal MIDI: normalizado (-1..1) y en semitonos (normalizado × rango RPN 0)
    midi_bend: [f32; 16],
    /// Bend por nota pendiente de pasar a la interfaz (nota, semitonos, paso del cabezal)
    pub(crate) pending_expression: Vec<(i32, u8, f32, f32)>,
    /// Curvas de bend grabadas en reproducción: (canal, id de nota, curva, pasos transcurridos)
    bend_players: Vec<BendPlayer>,
    /// Salidas directas de pistas del Mixer a pares del dispositivo (solo al tocar por el dispositivo)
    pub(crate) direct_out: Vec<[Vec<f32>; 2]>,
    pub(crate) direct_used: [bool; DIRECT_PAIRS],
    direct_enabled: bool,
    /// Canales de salida del dispositivo: una pista dirigida a un par que no existe sale por el Maestro
    device_channels: usize,
    bend_norm: [f32; 16],
    bend_range: [f32; 16],
    /// Canales miembro de las zonas MPE inferior (maestro 1) y superior (maestro 16); 0 = zona apagada
    mpe_lower: u8,
    mpe_upper: u8,
    cc_decoder: crate::midi_control::ControlDecoder,
    param_decoder: crate::midi_control::ParamDecoder,
    /// Segundos acumulados por paso cuando hay clips de tempo
    tempo_map: Option<Vec<f64>>,
    /// Exportación: el cabezal sigue más allá del final en vez de volver al principio
    pub no_loop: bool,
    /// Exportación de pistas separadas: salida de cada inserto, desde `stem_offset`
    pub stems: Option<Vec<Option<(Vec<f32>, Vec<f32>)>>>,
    pub stem_offset: usize,
    pub plugins: std::collections::HashMap<u64, Box<crate::clap_host::Processor>>,
    pub instruments: std::collections::HashMap<String, Box<crate::instrument::HostedInstrument>>,
    retired_instruments: Vec<Box<crate::instrument::HostedInstrument>>,
    /// Salida de cada instrumento en el trozo actual: (pista, ganancia izq/dcha, audio)
    instrument_mix: Vec<(usize, [f32; 2], [[f32; 64]; 2])>,
    /// Sustituidos: se guardan para no destruirlos en el hilo de audio
    retired_plugins: Vec<Box<crate::clap_host::Processor>>,
    preview: Option<SamplerVoice>,
    preview_gain: f32,
    pub analyzer_track: usize,
    analyzer_ring: Vec<f32>,
    analyzer_pos: usize,
    duck_env: [f32; MIXER_TRACKS],
    /// Por pista del Mezclador, en el trozo actual: `input` es lo que entra (generadores propios +
    /// lo que "tira" de sus envíos entrantes, antes de EQ/efectos/pan/volumen) y `main` es lo que
    /// sale ya procesada, lista para que una pasada final la sume al Maestro o a su salida directa.
    /// Cada pista solo escribe su propio `TrackScratch`, nunca el de otra: es lo que permite,
    /// más adelante, repartir pistas entre hilos sin que se pisen entre sí.
    track_scratch: Vec<TrackScratch>,
    /// Copia de `duck_env` en cada muestra del trozo actual: el sidechain lee el valor de la
    /// muestra que le toca, no el último que quedó tras procesar todas las pistas.
    duck_snapshot: Vec<[f32; MIXER_TRACKS]>,
    pub(crate) peaks_l: [f32; MIXER_TRACKS],
    peaks_r: [f32; MIXER_TRACKS],
    scope_buf: Vec<f32>,
    scope_idx: usize,
    idle_silent_samples: usize,
    /// Calidad de interpolación al reproducir una muestra transpuesta (Sampler/Audio Clip).
    /// Por defecto lineal: igual que el comportamiento de siempre, antes de poder elegirse.
    pub resampling_quality: ResamplingQuality,
    /// Si es `false`, nunca salta el procesado del motor entero aunque lleve rato en silencio
    /// (algunos plugins necesitan que se les siga llamando aunque no suenen). Por defecto `true`:
    /// el comportamiento de siempre, antes de poder desactivarse.
    pub smart_disable: bool,
    /// Pista del Mezclador por la que sale la preescucha (0 = Maestro, de siempre).
    pub preview_track: usize,
    /// Pista del Mezclador por la que sale el clic del metrónomo (0 = Maestro, de siempre).
    pub metronome_track: usize,
    /// Al arrancar el transporte desde parado, reinicia envolventes, LFOs, filtros y voces de
    /// todos los plugins e instrumentos con estado (equivalente a «Reset plugins on transport» de
    /// FL). Desactivado por defecto: así se ha comportado siempre Rustbeat, esto solo lo hace activable.
    pub reset_plugins_on_transport: bool,
    /// Al arrancar el transporte o saltar a mitad de una nota que ya estaba sonando, la dispara
    /// igualmente con la duración que le queda, en vez de perdérsela entera. Desactivado por
    /// defecto: así se ha comportado siempre Rustbeat, esto solo lo hace activable.
    pub play_truncated_notes_on_transport: bool,
    /// Pide el bloque a los plugins aislados (CLAP/VST3 en proceso aparte) en paralelo con
    /// `generator_pool` en vez de uno detrás de otro. Por defecto `false`: así se ha comportado
    /// siempre Rustbeat, esto solo lo hace activable.
    pub multithread_generators: bool,
    /// Reparte entre hilos las pistas del Mezclador de una misma tanda (`routing.levels`) que
    /// tengan al menos un plugin aislado (en otro proceso) y en las que todos sus plugins activos
    /// lo sean: esas llamadas se bloquean esperando su propio socket, así que varias a la vez de
    /// verdad solapan esa espera. Los efectos nativos de la misma pista no lo impiden (no hay
    /// nada que esperar ahí). Una pista sin ningún plugin aislado, o que comparta la misma
    /// instancia de plugin con otra de la tanda, se queda en el hilo de audio, igual que toda la
    /// tanda si no llega a haber al menos dos pistas así. Por defecto `false`: así se ha
    /// comportado siempre Rustbeat, esto solo lo hace activable.
    pub multithread_mixer: bool,
    /// `None` fuera del motor de audio real (p. ej. en tests que construyen `AudioCore` a mano):
    /// sin él, `render_instruments` simplemente no reparte nada y procesa en serie. `pub(crate)`
    /// para que los tests puedan activarlo sin pasar por `output_stream`. La reparten tanto
    /// `multithread_generators` como `multithread_mixer`: no hace falta un pool por cada uno.
    pub(crate) generator_pool: Option<crate::parallel::WorkerPool>,
    /// Puntero a cada plugin de efecto en uso (`self.plugins`), para no tener que repartir un
    /// `&mut HashMap` entre hilos. Se vacía y se rellena de nuevo en cada trozo de 64 muestras
    /// (`Vec`/`HashMap::clear` conserva la reserva, así que no hay asignación en el hilo de audio
    /// salvo la primera vez que crece).
    plugin_ptrs: std::collections::HashMap<u64, SyncPtr<crate::clap_host::Processor>>,
    /// Scratch reutilizable de `render_block`, para repartir una tanda (`routing.levels`) entre
    /// las pistas que de verdad se pueden mandar al pool y las que se quedan en el hilo de audio,
    /// sin reservar un `Vec` nuevo en cada tanda de cada trozo.
    pooled_scratch: Vec<usize>,
    local_scratch: Vec<usize>,
    /// Ids de plugin ya vistos en la tanda actual: si el mismo id aparece en dos pistas de la
    /// misma tanda (no debería, cada efecto tiene el suyo, pero un proyecto corrupto podría
    /// lograrlo), las dos se mandan al hilo de audio en vez de arriesgarse a que dos hilos usen el
    /// mismo `Processor` a la vez.
    level_plugin_ids: Vec<u64>,
    /// Solo para pruebas: manda al pool toda pista con al menos dos en su tanda, tenga o no un
    /// plugin aislado, para poder probar el mecanismo de reparto en sí con efectos nativos
    /// (deterministas, sin depender de un plugin de verdad). `pub(crate)` como `generator_pool`.
    pub(crate) force_pool_all: bool,
    /// Solo para pruebas: cuántas veces se ha llegado a llamar de verdad a `WorkerPool::for_each`
    /// para el Mezclador en esta sesión, para comprobar que una prueba de verdad llega al pool en
    /// vez de quedarse siempre en la parte en serie.
    pub(crate) pool_dispatch_count: std::sync::atomic::AtomicUsize,
}

impl AudioCore {
    pub fn new(sample_rate: f32, project: ProjectState) -> Self {
        let mut core = Self {
            sample_rate,
            playing: false,
            playhead_step: 0.0,
            just_started: false,
            clock_epoch: 0,
            clock_origin: 0.0,
            clock_steps: 0.0,
            compensation: Default::default(),
            user_delay: (0..MIXER_TRACKS).map(|_| Default::default()).collect(),
            user_delay_send: (0..MIXER_TRACKS).map(|_| Default::default()).collect(),
            user_delay_bus0: Default::default(),
            user_extra: 0,
            instrument_delays: Default::default(),
            routing: crate::routing::Plan::build(&project.mixer_tracks),
            project,
            synth_voices: Vec::with_capacity(64),
            fm_voices: Vec::with_capacity(32),
            drum_voices: Vec::with_capacity(64),
            sampler_voices: Vec::with_capacity(32),
            metronome_voices: Vec::with_capacity(8),
            mixer_fx: (0..MIXER_TRACKS).map(|_| Vec::new()).collect(),
            track_eq: (0..MIXER_TRACKS).map(|_| Default::default()).collect(),
            seed_counter: 12345,
            recording_audio: false,
            recording_marker: None,
            count_in: 0.0,
            count_in_elapsed: 0.0,
            click_recording: false,
            monitor: None,
            monitor_all: false,
            midi_routes: Default::default(),
            midi_deferred: Default::default(),
            midi_sustain: [false; 16],
            midi_behavior: Default::default(),
            pickup_caught_up: Vec::new(),
            midi_bend: [0.0; 16],
            pending_expression: Vec::new(),
            bend_players: Vec::new(),
            direct_out: Vec::new(),
            direct_used: [false; DIRECT_PAIRS],
            direct_enabled: false,
            device_channels: 0,
            bend_norm: [0.0; 16],
            bend_range: [2.0; 16],
            mpe_lower: 0,
            mpe_upper: 0,
            cc_decoder: Default::default(),
            param_decoder: Default::default(),
            tempo_map: None,
            no_loop: false,
            stems: None,
            stem_offset: 0,
            plugins: Default::default(),
            instruments: Default::default(),
            retired_instruments: Vec::new(),
            instrument_mix: Vec::with_capacity(16),
            retired_plugins: Vec::new(),
            preview: None,
            preview_gain: 0.8,
            analyzer_track: 0,
            analyzer_ring: vec![0.0; crate::eq::SPECTRUM_SIZE],
            analyzer_pos: 0,
            duck_env: [0.0; MIXER_TRACKS],
            track_scratch: vec![TrackScratch::default(); MIXER_TRACKS],
            duck_snapshot: vec![[0.0; MIXER_TRACKS]; 64],
            peaks_l: [0.0; MIXER_TRACKS],
            peaks_r: [0.0; MIXER_TRACKS],
            scope_buf: vec![0.0; 128],
            scope_idx: 0,
            idle_silent_samples: 0,
            resampling_quality: ResamplingQuality::default(),
            smart_disable: true,
            preview_track: 0,
            metronome_track: 0,
            reset_plugins_on_transport: false,
            play_truncated_notes_on_transport: false,
            multithread_generators: false,
            multithread_mixer: false,
            generator_pool: None,
            plugin_ptrs: std::collections::HashMap::new(),
            pooled_scratch: Vec::new(),
            local_scratch: Vec::new(),
            level_plugin_ids: Vec::new(),
            force_pool_all: false,
            pool_dispatch_count: std::sync::atomic::AtomicUsize::new(0),
        };
        core.sync_mixer_fx();
        core.tempo_map = build_tempo_map(&core.project);
        core
    }

    pub fn sync_mixer_fx(&mut self) {
        for (track_idx, track) in self.project.mixer_tracks.iter().enumerate() {
            if track_idx >= self.mixer_fx.len() {
                break;
            }
            let mut existing_map = std::mem::take(&mut self.mixer_fx[track_idx]);
            let mut next_vec = Vec::with_capacity(track.effects.len());
            for fx in &track.effects {
                if let Some(pos) = existing_map
                    .iter()
                    .position(|(id, inst)| *id == fx.id && inst.matches(fx.effect_type))
                {
                    next_vec.push(existing_map.swap_remove(pos));
                } else {
                    next_vec.push((
                        fx.id,
                        EffectDspInstance::new(fx.effect_type, self.sample_rate),
                    ));
                }
            }
            self.mixer_fx[track_idx] = next_vec;
        }
    }

    fn next_seed(&mut self) -> u32 {
        self.seed_counter = self
            .seed_counter
            .wrapping_mul(1664525)
            .wrapping_add(1013904223);
        self.seed_counter
    }

    fn trigger_channel_event(
        &mut self,
        ch: &Channel,
        note: i32,
        velocity: f32,
        pan_offset: f32,
        duration_steps: f32,
        note_id: Option<u64>,
    ) {
        let samples_per_step = self.sample_rate * 60.0 / self.project.bpm.max(30.0) / 4.0;
        let hold_samples = if duration_steps <= 0.0 {
            0
        } else {
            (duration_steps * samples_per_step) as usize
        };
        let pan = (ch.pan + pan_offset).clamp(-1.0, 1.0);

        match &ch.instrument {
            ChannelInstrument::Drum(dp) => {
                let mut d = dp.clone();
                d.pitch += (note - 60) as f32;
                let seed = self.next_seed();
                if self.drum_voices.len() > 64 {
                    self.drum_voices.remove(0);
                }
                self.drum_voices.push(DrumVoice::new(
                    ch.mixer_track.min(MAX_INSERT),
                    d,
                    velocity,
                    pan,
                    ch.volume,
                    seed,
                ));
                let voice = self.drum_voices.last_mut().unwrap();
                voice.channel_id = Some(ch.id.clone());
                voice.pan_offset = pan_offset;
                voice.note_offset = (note - 60) as f32;
            }
            ChannelInstrument::Synth(sp) => {
                if self.synth_voices.len() >= 40 {
                    self.synth_voices.remove(0);
                }
                let pitched_note = (note as f32 + self.project.master_pitch).round() as i32;
                self.synth_voices.push(SynthVoice::new(
                    ch.id.clone(),
                    ch.mixer_track.min(MAX_INSERT),
                    pitched_note,
                    note_id,
                    velocity,
                    pan,
                    ch.volume,
                    sp.clone(),
                    hold_samples,
                ));
                self.synth_voices.last_mut().unwrap().source_note = note;
                self.synth_voices.last_mut().unwrap().pan_offset = pan_offset;
            }
            ChannelInstrument::Fm(params) => {
                if self.fm_voices.len() >= 32 {
                    self.fm_voices.remove(0);
                }
                let pitched = (note as f32 + self.project.master_pitch).round() as i32;
                self.fm_voices.push(FmVoice::new(
                    ch.id.clone(),
                    ch.mixer_track.min(MAX_INSERT),
                    pitched,
                    note_id,
                    velocity,
                    pan,
                    ch.volume,
                    params.clone(),
                    hold_samples,
                ));
                self.fm_voices.last_mut().unwrap().source_note = note;
                self.fm_voices.last_mut().unwrap().pan_offset = pan_offset;
            }
            ChannelInstrument::Clap(plugin) => {
                if let Some(instrument) = self
                    .instruments
                    .get_mut(&ch.id)
                    .filter(|i| i.plugin_id() == plugin.id)
                {
                    let key = (note as f32 + self.project.master_pitch)
                        .round()
                        .clamp(0.0, 127.0) as u8;
                    instrument.note_on(key, velocity, hold_samples);
                }
            }
            ChannelInstrument::Sampler(samp) => {
                if let Some(buf) = self.project.samples.get(&samp.sample_id).cloned() {
                    if self.sampler_voices.len() >= 24 {
                        self.sampler_voices.remove(0);
                    }
                    self.sampler_voices.push(SamplerVoice::new(
                        ch.mixer_track.min(MAX_INSERT),
                        buf,
                        note,
                        samp.pitch + self.project.master_pitch,
                        velocity,
                        pan,
                        ch.volume,
                        samp.attack,
                        samp.release,
                        samp.filter_cutoff,
                        hold_samples,
                        self.sample_rate,
                        self.resampling_quality,
                    ));
                    self.sampler_voices.last_mut().unwrap().channel_id = Some(ch.id.clone());
                    self.sampler_voices.last_mut().unwrap().note_id = note_id;
                    self.sampler_voices.last_mut().unwrap().pan_offset = pan_offset;
                    if samp.slices > 1 {
                        let voice = self.sampler_voices.last_mut().expect("voz recién creada");
                        let index = (note - 60).rem_euclid(samp.slices as i32) as usize;
                        voice.set_slice(
                            index,
                            samp.slices as usize,
                            samp.pitch + self.project.master_pitch,
                            self.sample_rate,
                        );
                        if samp.slice_points.len() == samp.slices as usize {
                            let end = samp
                                .slice_points
                                .get(index + 1)
                                .map_or(voice.sample.left.len(), |&e| e as usize);
                            voice.set_range(samp.slice_points[index] as usize, end);
                        }
                    }
                }
            }
        }
    }

    /// «Reset plugins on transport»: reinicia todos los plugins con estado (insertos del
    /// mezclador e instrumentos) al reproducir, parar o saltar a otro punto (lo que el manual de
    /// FL llama «start/stop, moving the song position marker»). No hace nada si está desactivado
    /// en los ajustes.
    fn reset_all_plugins(&mut self) {
        if !self.reset_plugins_on_transport {
            return;
        }
        for chain in &mut self.mixer_fx {
            for (_, instance) in chain.iter_mut() {
                instance.reset();
            }
        }
        for plugin in self.plugins.values_mut() {
            plugin.reset();
        }
        for instrument in self.instruments.values_mut() {
            instrument.reset();
        }
    }

    pub fn handle_command(&mut self, cmd: AudioCommand) {
        match cmd {
            AudioCommand::AddInstrument(channel, instrument) => {
                if let Some(old) = self.instruments.insert(channel, instrument) {
                    self.retired_instruments.push(old);
                }
            }
            AudioCommand::AddPlugin(fx_id, processor) => {
                if let Some(old) = self.plugins.insert(fx_id, processor) {
                    self.retired_plugins.push(old);
                }
            }
            AudioCommand::CountIn(steps) => {
                self.playing = false;
                self.count_in = steps.max(0.0);
                self.count_in_elapsed = 0.0;
                self.just_started = false;
                if self.count_in <= 0.0 {
                    self.playing = true;
                    self.just_started = true;
                    self.reset_all_plugins();
                }
            }
            AudioCommand::ClickWhileRecording(on) => self.click_recording = on,
            AudioCommand::Play => {
                if !self.playing {
                    self.playing = true;
                    self.just_started = true;
                    self.reset_all_plugins();
                }
            }
            AudioCommand::Pause => {
                self.playing = false;
                self.count_in = 0.0;
                self.release_all();
            }
            AudioCommand::Stop => {
                self.playing = false;
                self.count_in = 0.0;
                self.playhead_step = 0.0;
                self.just_started = false;
                self.release_all();
                self.reset_all_plugins();
            }
            AudioCommand::Panic => {
                self.midi_routes.clear();
                self.midi_deferred.clear();
                self.midi_sustain.fill(false);
                self.instruments.values_mut().for_each(|i| i.release_all());
                self.preview = None;
                self.synth_voices.clear();
                self.fm_voices.clear();
                self.drum_voices.clear();
                self.sampler_voices.clear();
                self.metronome_voices.clear();
            }
            AudioCommand::SeekStep(s) => {
                self.playhead_step = (s as f64).max(0.0);
                self.just_started = self.playing;
                self.reset_all_plugins();
            }
            AudioCommand::SyncProject(proj) => {
                self.project = *proj;
                self.cut_silenced_channels();
                self.routing = crate::routing::Plan::build(&self.project.mixer_tracks);
                self.compensation.invalidate();
                self.sync_mixer_fx();
                self.tempo_map = build_tempo_map(&self.project);
            }
            AudioCommand::PreviewChannelNoteOn {
                channel_id,
                note,
                velocity,
            } => {
                if let Some(ch) = self
                    .project
                    .channels
                    .iter()
                    .find(|c| c.id == channel_id)
                    .cloned()
                {
                    self.trigger_channel_event(&ch, note, velocity, 0.0, 0.0, None);
                    // Note: hold_samples == 0 means hold until PreviewNoteOff for synths/samplers
                    if matches!(ch.instrument, ChannelInstrument::Synth(_)) {
                        if let Some(last) = self.synth_voices.last_mut() {
                            // keep hold_samples = 0
                            let _ = last;
                        }
                    }
                }
            }
            AudioCommand::PreviewDrum(drum) => {
                let seed = self.next_seed();
                self.drum_voices.push(DrumVoice::new(
                    0,
                    DrumParams::default_for(drum),
                    0.9,
                    0.0,
                    0.9,
                    seed,
                ));
            }
            AudioCommand::PreviewSynthNoteOn {
                params,
                note,
                velocity,
            } => {
                if self.synth_voices.len() >= 40 {
                    self.synth_voices.remove(0);
                }
                self.synth_voices.push(SynthVoice::new(
                    "__preview__".into(),
                    0,
                    note,
                    None,
                    velocity,
                    0.0,
                    0.8,
                    params,
                    0,
                ));
            }
            #[cfg(test)]
            AudioCommand::MidiNote(n) => self.handle_midi(crate::input::MidiMessage {
                status: if n.velocity > 0.0 { 0x90 } else { 0x80 },
                data1: n.note.clamp(0, 127) as u8,
                data2: (n.velocity * 127.0).clamp(0.0, 127.0) as u8,
            }),
            AudioCommand::MidiInput(message) => self.handle_midi(message),
            AudioCommand::PreviewStop => self.preview = None,
            AudioCommand::PreviewVolume(v) => self.preview_gain = v.clamp(0.0, 1.0),
            AudioCommand::PreviewSample(buffer) => {
                self.preview = Some(SamplerVoice::new(
                    0,
                    buffer,
                    60,
                    0.0,
                    0.9,
                    0.0,
                    0.9,
                    0.001,
                    0.05,
                    18000.0,
                    0,
                    self.sample_rate,
                    self.resampling_quality,
                ));
            }
            AudioCommand::SetMonitor(reader) => self.monitor = reader,
            AudioCommand::MonitorAll(on) => self.monitor_all = on,
            AudioCommand::SetMidiBehavior(behavior) => {
                // Si se apaga mientras el pedal sigue físicamente pisado, el próximo CC64 de
                // soltarlo ya no pasará por el brazo de abajo que libera `midi_deferred` (una vez
                // apagado, ese CC se reenvía tal cual al instrumento): soltar ya lo que había
                // diferido, o se quedaría sonando para siempre.
                if self.midi_behavior.pedal_controls_note_off && !behavior.pedal_controls_note_off
                {
                    self.midi_sustain.fill(false);
                    while let Some(key) = self.midi_deferred.iter().next().copied() {
                        self.release_midi_key(key.0, key.1);
                    }
                }
                self.midi_behavior = behavior;
            }
            AudioCommand::MarkRecording(token) => self.recording_marker = Some(token),
            AudioCommand::SetRecording(on) => {
                self.recording_audio = on;
                if !on {
                    self.recording_marker = None;
                }
            }
            AudioCommand::PreviewNoteOff { note } => {
                let key = (note as f32 + self.project.master_pitch)
                    .round()
                    .clamp(0.0, 127.0) as u8;
                self.instruments
                    .values_mut()
                    .for_each(|i| i.release_live(key));
                for v in &mut self.sampler_voices {
                    if v.channel_id.is_some() && v.source_note == note && v.live {
                        v.trigger_release();
                    }
                }
                for v in self
                    .fm_voices
                    .iter_mut()
                    .filter(|v| v.source_note == note && v.note_id.is_none())
                {
                    v.trigger_release();
                }
                for v in &mut self.synth_voices {
                    if v.source_note == note && v.note_id.is_none() {
                        v.trigger_release();
                    }
                }
            }
        }
    }

    fn release_midi_key(&mut self, channel: u8, note: i32) {
        self.midi_deferred.remove(&(channel, note));
        let Some(route) = self.midi_routes.remove(&(channel, note)) else {
            return;
        };
        let id = route.channel_id;
        let note = route.sounding_note;
        for v in &mut self.synth_voices {
            if v.channel_id == id && v.source_note == note && v.note_id.is_none() {
                v.trigger_release();
            }
        }
        for v in &mut self.fm_voices {
            if v.channel_id == id && v.source_note == note && v.note_id.is_none() {
                v.trigger_release();
            }
        }
        for v in &mut self.sampler_voices {
            if v.channel_id.as_deref() == Some(&id) && v.source_note == note && v.live {
                v.trigger_release();
            }
        }
        if let Some(instrument) = self.instruments.get_mut(&id) {
            instrument.release_live(route.plugin_key);
        }
    }

    fn set_live_bend(&mut self, id: &str, value: f32) {
        for v in &mut self.synth_voices {
            if v.channel_id == id && v.note_id.is_none() {
                v.midi_bend = value;
            }
        }
        for v in &mut self.fm_voices {
            if v.channel_id == id && v.note_id.is_none() {
                v.midi_bend = value;
            }
        }
        for v in &mut self.sampler_voices {
            if v.channel_id.as_deref() == Some(id) && v.live {
                v.set_midi_bend(value);
            }
        }
    }

    fn mpe_role(&self, channel: u8) -> MpeRole {
        let (lower, upper) = (self.mpe_lower, self.mpe_upper);
        if lower > 0 {
            if channel == 0 {
                return MpeRole::Manager;
            }
            if channel <= lower {
                return MpeRole::Member;
            }
        }
        if upper > 0 {
            if channel == 15 {
                return MpeRole::Manager;
            }
            if (15 - upper..=14).contains(&channel) {
                return MpeRole::Member;
            }
        }
        MpeRole::None
    }

    /// Canal maestro de la zona a la que pertenece un canal miembro
    fn mpe_manager(&self, member: u8) -> u8 {
        if self.mpe_lower > 0 && member <= self.mpe_lower { 0 } else { 15 }
    }

    /// Canales que mueven juntos pedal y "todas las notas fuera": el maestro de una zona MPE manda en toda ella
    fn zone_channels(&self, channel: u8) -> Vec<u8> {
        match (self.mpe_role(channel), channel) {
            (MpeRole::Manager, 0) => (0..=self.mpe_lower).collect(),
            (MpeRole::Manager, _) => (15 - self.mpe_upper..=15).collect(),
            _ => vec![channel],
        }
    }

    /// `channel` es 0-indexado (0..=15); los ajustes de canal MIDI de la pestaña MIDI se guardan
    /// en 1..=16 (0 = desactivado/Omni), como se le muestran al usuario.
    fn on_generator_mute_channel(&self, channel: u8) -> bool {
        self.midi_behavior.generator_mute_channel != 0 && channel + 1 == self.midi_behavior.generator_mute_channel
    }

    fn on_omni_preview_channel(&self, channel: u8) -> bool {
        self.midi_behavior.omni_preview_channel != 0 && channel + 1 == self.midi_behavior.omni_preview_channel
    }

    fn on_marker_channel(&self, channel: u8) -> bool {
        self.midi_behavior.marker_jump_channel != 0 && channel + 1 == self.midi_behavior.marker_jump_channel
    }

    /// Dispara la previsualización en vivo de `id` (un canal del Channel Rack). `note` es la tecla
    /// física recibida (clave de `midi_routes`, para poder soltarla luego); `sounding_note` es el
    /// tono que realmente debe sonar: igual que `note` en la previsualización normal, pero siempre
    /// Do4/60 en "Omni Preview" (cada tecla dispara un canal distinto por índice, no un tono
    /// distinto del mismo canal; ver `handle_midi`).
    fn preview_note_on(&mut self, channel: u8, note: i32, sounding_note: i32, velocity_byte: u8, id: String) {
        let ci = channel as usize;
        self.release_midi_key(channel, note);
        let velocity = self.midi_behavior.velocity_curve.apply(velocity_byte as f32 / 127.0);
        self.handle_command(AudioCommand::PreviewChannelNoteOn {
            channel_id: id.clone(),
            note: sounding_note,
            velocity,
        });
        let member = self.mpe_role(channel) == MpeRole::Member;
        let plugin_key = (sounding_note as f32 + self.project.master_pitch)
            .round()
            .clamp(0.0, 127.0) as u8;
        if member {
            // cada nota MPE lleva su propio bend: no se mueve el resto del instrumento
            let semitones = self.effective_bend(channel);
            self.set_note_bend(&id, sounding_note, semitones);
            if self.playing && semitones != 0.0 && self.pending_expression.len() < 2048 {
                self.pending_expression.push((
                    sounding_note,
                    crate::instrument::EXPR_TUNING,
                    semitones,
                    self.playhead_step as f32,
                ));
            }
            if let Some(instrument) = self.instruments.get_mut(&id) {
                instrument.note_expression(plugin_key, crate::instrument::EXPR_TUNING, semitones);
            }
        } else {
            self.set_live_bend(&id, self.midi_bend[ci]);
            if let Some(instrument) = self.instruments.get_mut(&id) {
                let norm = self.bend_norm[ci];
                let raw = (8192.0 + norm * if norm < 0.0 { 8192.0 } else { 8191.0 }).round() as u16;
                instrument.midi([0xe0, (raw & 127) as u8, (raw >> 7) as u8]);
            }
        }
        self.midi_routes
            .insert((channel, note), LiveMidiRoute { channel_id: id, plugin_key, sounding_note });
    }

    /// Nota del canal de salto de marcador → índice en `project.markers` (en el mismo orden que la
    /// lista del Playlist), empezando en Do4 (nota MIDI 60). Sin marcador en ese índice, no hace nada.
    fn jump_to_marker(&mut self, note: i32) {
        let index = note - 60;
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        let Some(&(at, _)) = self.project.markers.get(index) else {
            return;
        };
        self.playhead_step = (at as f64).max(0.0);
        self.just_started = self.playing;
        self.reset_all_plugins();
    }

    /// Nota del canal de "Generator muting" → índice de canal del Channel Rack, empezando en Do4
    /// (nota MIDI 60), como en FL. Sin canal en ese índice (fuera de rango o Rack vacío), no hace nada.
    fn toggle_generator_mute(&mut self, note: i32) {
        let index = note - 60;
        if let Ok(index) = usize::try_from(index) {
            if let Some(ch) = self.project.channels.get_mut(index) {
                ch.muted = !ch.muted;
            }
        }
    }

    /// Semitonos que suenan en las notas de un canal: en MPE, el bend del miembro más el del maestro
    fn effective_bend(&self, channel: u8) -> f32 {
        let own = self.midi_bend[channel as usize];
        if self.mpe_role(channel) == MpeRole::Member {
            own + self.midi_bend[self.mpe_manager(channel) as usize]
        } else {
            own
        }
    }

    /// Notas sonando por MIDI en un canal: (canal de instrumento, nota, tecla del plugin)
    fn live_notes_on(&self, channel: u8) -> Vec<(String, i32, u8)> {
        self.midi_routes
            .iter()
            .filter(|((ch, _), _)| *ch == channel)
            .map(|(_, route)| (route.channel_id.clone(), route.sounding_note, route.plugin_key))
            .collect()
    }

    /// Bend, presión o "slide" de una sola nota (MPE)
    fn set_note_bend(&mut self, id: &str, note: i32, value: f32) {
        for v in &mut self.synth_voices {
            if v.channel_id == id && v.source_note == note && v.note_id.is_none() {
                v.midi_bend = value;
            }
        }
        for v in &mut self.fm_voices {
            if v.channel_id == id && v.source_note == note && v.note_id.is_none() {
                v.midi_bend = value;
            }
        }
        for v in &mut self.sampler_voices {
            if v.channel_id.as_deref() == Some(id) && v.source_note == note && v.live {
                v.set_midi_bend(value);
            }
        }
    }

    fn apply_member_bend(&mut self, channel: u8) {
        let semitones = self.effective_bend(channel);
        for (id, note, key) in self.live_notes_on(channel) {
            self.set_note_bend(&id, note, semitones);
            if self.playing && self.pending_expression.len() < 2048 {
                self.pending_expression
                    .push((note, crate::instrument::EXPR_TUNING, semitones, self.playhead_step as f32));
            }
            if let Some(instrument) = self.instruments.get_mut(&id) {
                instrument.note_expression(key, crate::instrument::EXPR_TUNING, semitones);
            }
        }
    }

    fn configure_mpe(&mut self, channel: u8, members: u8) {
        match channel {
            0 => self.mpe_lower = members.min(14),
            15 => self.mpe_upper = members.min(14),
            _ => return,
        }
        if self.mpe_lower + self.mpe_upper > 14 {
            if channel == 0 {
                self.mpe_upper = 14 - self.mpe_lower;
            } else {
                self.mpe_lower = 14 - self.mpe_upper;
            }
        }
        // valores de partida de MPE: maestro ±2 semitonos, miembros ±48
        for c in 0..16u8 {
            let range = match self.mpe_role(c) {
                MpeRole::Member => 48.0,
                MpeRole::Manager => 2.0,
                MpeRole::None if members == 0 => 2.0,
                MpeRole::None => continue,
            };
            self.bend_range[c as usize] = range;
            self.bend_norm[c as usize] = 0.0;
            self.midi_bend[c as usize] = 0.0;
        }
    }

    fn handle_midi(&mut self, message: crate::input::MidiMessage) {
        if message.status & 0xf0 == 0xb0 {
            let channel = message.status & 15;
            if let Some(event) = self.param_decoder.feed(channel, message.data1, message.data2) {
                if event.nrpn {
                    self.project.apply_midi_source_with_pickup(
                        channel,
                        crate::midi_control::MidiSource::Nrpn(event.number),
                        event.fraction(),
                        self.midi_behavior.pickup,
                        &mut self.pickup_caught_up,
                    );
                } else if event.number == 0 {
                    // rango del pitch bend: semitonos + centésimas
                    let range = (event.msb as f32 + event.lsb as f32 / 100.0).min(96.0);
                    self.bend_range[channel as usize] = range;
                    self.midi_bend[channel as usize] = self.bend_norm[channel as usize] * range;
                } else if event.number == 6 {
                    self.configure_mpe(channel, event.msb);
                }
            }
            let mut matched = false;
            let updates = self.cc_decoder.feed(channel, message.data1, message.data2);
            for (controller, fraction) in updates.into_iter().flatten() {
                matched |= self.project.apply_midi_source_with_pickup(
                    channel,
                    crate::midi_control::MidiSource::Cc(controller),
                    fraction,
                    self.midi_behavior.pickup,
                    &mut self.pickup_caught_up,
                );
            }
            if matched {
                return;
            }
        }
        let channel = message.status & 0x0f;
        let ci = channel as usize;
        let note = message.data1 as i32;
        match message.status & 0xf0 {
            0x90 if message.data2 > 0 && self.on_marker_channel(channel) => {
                self.jump_to_marker(note);
            }
            0x90 if message.data2 > 0 && self.on_generator_mute_channel(channel) => {
                self.toggle_generator_mute(note);
            }
            0x90 if message.data2 > 0 && self.on_omni_preview_channel(channel) => {
                // "Omni Preview MIDI channel" de FL: en este canal cada tecla dispara el canal del
                // Channel Rack de su mismo índice (empezando en Do4), no el canal seleccionado.
                // Pensado para percusión: una nota por pad, en vez de tener que seleccionar primero
                // el canal que quieres oír.
                if let Some(index) = usize::try_from(note - 60).ok() {
                    if let Some(id) = self.project.channels.get(index).map(|c| c.id.clone()) {
                        self.preview_note_on(channel, note, 60, message.data2, id);
                    }
                }
            }
            0x90 if message.data2 > 0 => {
                let id = self.project.selected_channel_id.clone();
                self.preview_note_on(channel, note, note, message.data2, id);
            }
            0x80 | 0x90 => {
                if self.midi_behavior.toggle_on_release && self.on_generator_mute_channel(channel) {
                    self.toggle_generator_mute(note);
                }
                if self.midi_sustain[ci] {
                    self.midi_deferred.insert((channel, note));
                } else {
                    self.release_midi_key(channel, note);
                }
            }
            0xb0 if message.data1 == 64 && self.midi_behavior.pedal_controls_note_off => {
                for zone in self.zone_channels(channel) {
                    self.midi_sustain[zone as usize] = message.data2 >= 64;
                    if message.data2 < 64 {
                        while let Some(key) = self
                            .midi_deferred
                            .iter()
                            .find(|(ch, _)| *ch == zone)
                            .copied()
                        {
                            self.release_midi_key(key.0, key.1);
                        }
                    }
                }
            }
            0xb0 if matches!(message.data1, 120 | 123) => {
                for zone in self.zone_channels(channel) {
                    self.midi_sustain[zone as usize] = false;
                    while let Some(key) = self
                        .midi_routes
                        .keys()
                        .find(|(ch, _)| *ch == zone)
                        .copied()
                    {
                        self.release_midi_key(key.0, key.1);
                    }
                }
            }
            // MPE: presión y "slide" (CC 74) de un canal miembro pertenecen a su nota
            0xd0 | 0xb0
                if self.mpe_role(channel) == MpeRole::Member
                    && (message.status & 0xf0 == 0xd0 || message.data1 == 74) =>
            {
                let (kind, value) = if message.status & 0xf0 == 0xd0 {
                    (crate::instrument::EXPR_PRESSURE, message.data1)
                } else {
                    (crate::instrument::EXPR_BRIGHTNESS, message.data2)
                };
                for (id, note, key) in self.live_notes_on(channel) {
                    if self.playing && self.pending_expression.len() < 2048 {
                        self.pending_expression
                            .push((note, kind, value as f32 / 127.0, self.playhead_step as f32));
                    }
                    if let Some(instrument) = self.instruments.get_mut(&id) {
                        instrument.note_expression(key, kind, value as f32 / 127.0);
                    }
                }
            }
            0xe0 if self.mpe_role(channel) != MpeRole::None => {
                let raw = (message.data1 as u16) | ((message.data2 as u16) << 7);
                let norm = (raw as f32 - 8192.0) / if raw < 8192 { 8192.0 } else { 8191.0 };
                self.bend_norm[ci] = norm;
                self.midi_bend[ci] = norm * self.bend_range[ci];
                let affected = match self.mpe_role(channel) {
                    MpeRole::Manager => self.zone_channels(channel),
                    _ => vec![channel],
                };
                for c in affected {
                    self.apply_member_bend(c);
                }
            }
            _ => {
                let mut targets: std::collections::HashSet<String> = self
                    .midi_routes
                    .iter()
                    .filter(|((ch, _), _)| *ch == channel)
                    .map(|(_, route)| route.channel_id.clone())
                    .collect();
                targets.insert(self.project.selected_channel_id.clone());
                if message.status & 0xf0 == 0xe0 {
                    let raw = (message.data1 as u16) | ((message.data2 as u16) << 7);
                    let norm = (raw as f32 - 8192.0) / if raw < 8192 { 8192.0 } else { 8191.0 };
                    self.bend_norm[ci] = norm;
                    let value = norm * self.bend_range[ci];
                    self.midi_bend[ci] = value;
                    for id in &targets {
                        self.set_live_bend(id, value);
                    }
                }
                if message.status & 0xf0 == 0xb0 && message.data1 == 121 {
                    self.midi_sustain[ci] = false;
                    self.midi_bend[ci] = 0.0;
                    self.bend_norm[ci] = 0.0;
                    for id in &targets {
                        self.set_live_bend(id, 0.0);
                    }
                    while let Some(key) = self
                        .midi_deferred
                        .iter()
                        .find(|(ch, _)| *ch == channel)
                        .copied()
                    {
                        self.release_midi_key(key.0, key.1);
                    }
                }
                for id in targets {
                    if let Some(instrument) = self.instruments.get_mut(&id) {
                        instrument.midi([message.status & 0xf0, message.data1, message.data2]);
                    }
                }
            }
        }
    }

    fn swing_offset(&self, step: f64) -> f64 {
        let idx = step.floor() as i64;
        if idx % 2 != 0 && (step - idx as f64).abs() < 0.01 {
            self.project.swing as f64 * 0.48
        } else {
            0.0
        }
    }

    fn schedule_pattern_slice(
        &mut self,
        pattern: &Pattern,
        slice_start: f64,
        slice_end: f64,
        include_start: bool,
    ) {
        let any_solo = self.project.channels.iter().any(|c| c.solo);
        let channels = self.project.channels.clone();

        for ch in &channels {
            if ch.muted || (any_solo && !ch.solo) {
                continue;
            }
            let Some(pat_data) = pattern.channels.get(&ch.id) else {
                continue;
            };

            if !pat_data.notes.is_empty() {
                for note in &pat_data.notes {
                    let s = note.start_step as f64 + self.swing_offset(note.start_step as f64);
                    let in_window = if include_start {
                        s >= slice_start && s < slice_end
                    } else {
                        s > slice_start && s < slice_end
                    };
                    if in_window && (s < pattern.length_steps as f64) {
                        if note.slide {
                            let samples = note.duration_steps.max(0.2) * self.sample_rate * 60.0
                                / self.project.bpm.max(30.0)
                                / 4.0;
                            let target = (note.pitch as f32 + self.project.master_pitch).round();
                            for voice in self
                                .synth_voices
                                .iter_mut()
                                .filter(|v| v.channel_id == ch.id)
                            {
                                voice.slide_to(target, samples);
                            }
                            continue;
                        }
                        self.trigger_channel_event(
                            ch,
                            note.pitch,
                            note.velocity,
                            note.pan,
                            note.duration_steps.max(0.2),
                            Some(note.id),
                        );
                        for (kind, curves) in [
                            (crate::instrument::EXPR_TUNING, &pat_data.bend),
                            (crate::instrument::EXPR_PRESSURE, &pat_data.pressure),
                            (crate::instrument::EXPR_BRIGHTNESS, &pat_data.slide),
                        ] {
                            if let Some(curve) = curves.get(&note.id) {
                                self.bend_players.retain(|p| !(p.note_id == note.id && p.kind == kind));
                                self.bend_players.push(BendPlayer {
                                    channel_id: ch.id.clone(),
                                    note_id: note.id,
                                    note: note.pitch,
                                    kind,
                                    curve: curve.clone(),
                                    age: 0.0,
                                    sent: f32::NAN,
                                });
                            }
                        }
                    } else if include_start && self.play_truncated_notes_on_transport && !note.slide {
                        // «Reproducir notas truncadas en transporte»: al arrancar o saltar a mitad
                        // de una nota que ya estaba sonando (su inicio quedó antes de este trozo),
                        // dispárala igualmente con lo que le queda en vez de perdérsela entera.
                        let end = s + note.duration_steps.max(0.2) as f64;
                        if s < slice_start && end > slice_start && s < pattern.length_steps as f64 {
                            let remaining = (end - slice_start).max(0.05) as f32;
                            // Si un salto de transporte (seek) cae a mitad de esta misma nota, la
                            // voz que ya sonaba desde antes del salto sigue viva: soltarla antes de
                            // disparar la nueva, o sonarían dos voces solapadas para la misma nota.
                            for v in &mut self.synth_voices {
                                if v.channel_id == ch.id && v.note_id == Some(note.id) {
                                    v.trigger_release();
                                }
                            }
                            for v in &mut self.fm_voices {
                                if v.channel_id == ch.id && v.note_id == Some(note.id) {
                                    v.trigger_release();
                                }
                            }
                            for v in &mut self.sampler_voices {
                                if v.channel_id.as_deref() == Some(ch.id.as_str())
                                    && v.note_id == Some(note.id)
                                {
                                    v.trigger_release();
                                }
                            }
                            // Los plugins alojados (CLAP/VST3) no distinguen voces por note_id,
                            // solo por tecla MIDI: su propio `note_on` ya suelta cualquier nota
                            // que tuviera sonando en esa misma tecla antes de disparar la nueva
                            // (ver `Instrument::note_on` en `clap_instrument.rs`/`vst3_fx.rs`), así
                            // que nunca llegan a sonar dos voces solapadas para la misma tecla.
                            self.trigger_channel_event(ch, note.pitch, note.velocity, note.pan, remaining, Some(note.id));
                        }
                    }
                }
            } else {
                let len = pattern.length_steps.min(pat_data.steps.len());
                for i in 0..len {
                    let step_data = &pat_data.steps[i];
                    if !step_data.active {
                        continue;
                    }
                    let s = i as f64 + self.swing_offset(i as f64);
                    let in_window = if include_start {
                        s >= slice_start && s < slice_end
                    } else {
                        s > slice_start && s < slice_end
                    };
                    if in_window {
                        self.trigger_channel_event(
                            ch,
                            60 + step_data.pitch_offset as i32,
                            step_data.velocity,
                            step_data.pan,
                            0.85,
                            None,
                        );
                    }
                }
            }
        }
    }

    fn schedule_range(&mut self, from_step: f64, to_step: f64, include_start: bool) {
        // Metronome on beats (steps 0, 4, 8, 12...)
        if self.project.metronome_enabled || (self.recording_audio && self.click_recording) {
            let first_beat = (from_step / 4.0).floor() as i64;
            let last_beat = (to_step / 4.0).ceil() as i64;
            for b in first_beat..=last_beat {
                let bs = (b * 4) as f64;
                let in_win = if include_start {
                    bs >= from_step && bs < to_step
                } else {
                    bs > from_step && bs < to_step
                };
                if in_win && bs >= 0.0 {
                    let accent = b.rem_euclid(self.project.beats_per_bar.max(1) as i64) == 0;
                    self.metronome_voices.push(MetronomeVoice::new(accent));
                }
            }
        }

        match self.project.loop_mode {
            LoopMode::Pattern => {
                if let Some(pat) = self.project.active_pattern().cloned() {
                    self.schedule_pattern_slice(&pat, from_step, to_step, include_start);
                }
            }
            LoopMode::Song => {
                let any_track_solo = self.project.playlist_tracks.iter().any(|t| t.solo);
                let clips = self.project.playlist_clips.clone();
                let tracks = self.project.playlist_tracks.clone();
                let patterns = self.project.patterns.clone();

                for clip in &clips {
                    if let Some(tr) = tracks.get(clip.track_index) {
                        if tr.muted || (any_track_solo && !tr.solo) {
                            continue;
                        }
                    }
                    let c_start = clip.start_step as f64;
                    let c_end = c_start + clip.length_steps as f64;
                    if to_step <= c_start || from_step >= c_end {
                        continue;
                    }
                    if clip.muted || !matches!(clip.kind, ClipKind::Pattern) {
                        continue;
                    }
                    let Some(pat) = patterns.iter().find(|p| p.id == clip.pattern_id) else {
                        continue;
                    };
                    let pat_len = (pat.length_steps as f64).max(1.0);
                    let overlap_start = from_step.max(c_start);
                    let overlap_end = to_step.min(c_end);
                    let local_start = overlap_start - c_start + clip.offset_steps as f64;
                    let local_end = overlap_end - c_start + clip.offset_steps as f64;

                    let first_rep = (local_start / pat_len).floor() as i64;
                    let last_rep = (local_end / pat_len).floor() as i64;
                    for rep in first_rep..=last_rep {
                        let rep_offset = rep as f64 * pat_len;
                        let s0 = (local_start - rep_offset).max(0.0);
                        let s1 = (local_end - rep_offset).min(pat_len);
                        if s1 > s0 || (include_start && (s0 - 0.0).abs() < 1e-6) {
                            let inc =
                                if rep == first_rep && (overlap_start - from_step).abs() < 1e-6 {
                                    include_start
                                } else {
                                    true
                                };
                            self.schedule_pattern_slice(pat, s0, s1, inc);
                        }
                    }
                }
                // Grabando con la Playlist sin patrones colocados: el patrón activo se repite de fondo
                // para poder tocar o cantar encima, como en el modo Patrón
                if self.recording_audio && !clips.iter().any(|c| matches!(c.kind, ClipKind::Pattern)) {
                    if let Some(pat) = self.project.active_pattern().cloned() {
                        let pat_len = (pat.length_steps as f64).max(1.0);
                        let (ls, le) = (from_step.max(0.0), to_step.max(0.0));
                        let first_rep = (ls / pat_len).floor() as i64;
                        let last_rep = (le / pat_len).floor() as i64;
                        for rep in first_rep..=last_rep {
                            let off = rep as f64 * pat_len;
                            let (s0, s1) = ((ls - off).max(0.0), (le - off).min(pat_len));
                            if s1 > s0 || (include_start && s0 == 0.0) {
                                self.schedule_pattern_slice(&pat, s0, s1, rep != first_rep || include_start);
                            }
                        }
                    }
                }
            }
        }
    }

    fn push_analyzer(&mut self, sample: f32) {
        self.analyzer_ring[self.analyzer_pos] = sample;
        self.analyzer_pos = (self.analyzer_pos + 1) % self.analyzer_ring.len();
    }

    /// Las últimas muestras en orden cronológico
    pub fn copy_analyzer(&self, out: &mut [f32]) {
        let (newer, older) = self.analyzer_ring.split_at(self.analyzer_pos);
        out[..older.len()].copy_from_slice(older);
        out[older.len()..].copy_from_slice(newer);
    }

    /// Suelta las notas sostenidas (la cola de cada sintetizador sigue sonando)
    pub fn release_all(&mut self) {
        self.midi_routes.clear();
        self.midi_deferred.clear();
        self.midi_sustain.fill(false);
        self.sampler_voices
            .iter_mut()
            .for_each(|v| v.trigger_release());
        self.synth_voices
            .iter_mut()
            .for_each(|v| v.trigger_release());
        self.fm_voices.iter_mut().for_each(|v| v.trigger_release());
        self.instruments.values_mut().for_each(|i| i.release_all());
    }

    /// Al silenciar un canal (o dejar otro en solo) deja de sonar lo que ya estaba tocando,
    /// no solo las notas nuevas.
    fn cut_silenced_channels(&mut self) {
        let any_solo = self.project.channels.iter().any(|c| c.solo);
        let silent: std::collections::HashSet<&str> = self
            .project
            .channels
            .iter()
            .filter(|c| c.muted || (any_solo && !c.solo))
            .map(|c| c.id.as_str())
            .collect();
        if silent.is_empty() {
            return;
        }
        for v in self.synth_voices.iter_mut().filter(|v| silent.contains(v.channel_id.as_str())) {
            v.trigger_release();
        }
        for v in self.fm_voices.iter_mut().filter(|v| silent.contains(v.channel_id.as_str())) {
            v.trigger_release();
        }
        self.drum_voices.retain(|v| v.channel_id.as_deref().is_none_or(|id| !silent.contains(id)));
        self.sampler_voices.retain(|v| v.channel_id.as_deref().is_none_or(|id| !silent.contains(id)));
        for (id, instrument) in self.instruments.iter_mut() {
            if silent.contains(id.as_str()) {
                instrument.release_all();
            }
        }
    }

    pub fn steps_per_sample(&self) -> f64 {
        self.project.bpm.max(30.0) as f64 / 60.0 * 4.0 / self.sample_rate as f64
    }

    /// Foto del transporte para `MasterSyncSender`, correspondiente al instante `end_at` (el final
    /// del buffer que se acaba de procesar). `running` excluye la cuenta atrás a propósito: durante
    /// ella el cabezal no se mueve, así que el reloj externo no debe arrancar todavía (ver
    /// `AudioTelemetry::is_playing`, que sí incluye la cuenta atrás para la UI/grabación, que es un
    /// uso distinto).
    pub fn clock_snapshot(&self, end_at: Instant) -> ClockSnapshot {
        ClockSnapshot {
            running: self.playing,
            epoch: self.clock_epoch,
            origin: self.clock_origin,
            position: self.playhead_step,
            steps: self.clock_steps,
            steps_per_sec: self.steps_per_sample() * self.sample_rate as f64,
            end_at,
        }
    }

    /// Los instrumentos generan por bloques; volumen, pan, silencio y solo del canal se aplican aquí
    fn render_instruments(&mut self, frames: usize) {
        self.instrument_mix.clear();
        if self.instruments.is_empty() {
            return;
        }
        let any_solo = self.project.channels.iter().any(|c| c.solo);
        let channels = &self.project.channels;

        // Una pasada (barata, sin IPC) sobre `self.instruments.iter_mut()`: es la única forma de
        // sacar varios `&mut HostedInstrument` disjuntos a la vez en Rust estable (repetir
        // `get_mut` por canal, uno a uno, no compila si hay que conservarlos todos para repartirlos
        // después). Emparejar con los metadatos del canal (pan, volumen...) se hace aquí también,
        // en serie, para no tener que volver a buscarlos tras la parte paralela.
        struct Pending<'a> {
            id: &'a str,
            instrument: &'a mut crate::instrument::HostedInstrument,
            plugin: &'a crate::model::PluginRef,
            mixer_track: usize,
            muted: bool,
            solo: bool,
            pan: f32,
            volume: f32,
            output: [[f32; 64]; 2],
        }
        let mut pending: Vec<Pending> = self
            .instruments
            .iter_mut()
            .filter_map(|(id, instrument)| {
                let channel = channels.iter().find(|c| &c.id == id)?;
                let ChannelInstrument::Clap(plugin) = &channel.instrument else {
                    return None;
                };
                if instrument.plugin_id() != plugin.id {
                    return None;
                }
                Some(Pending {
                    id,
                    instrument,
                    plugin,
                    mixer_track: channel.mixer_track.min(MAX_INSERT),
                    muted: channel.muted,
                    solo: channel.solo,
                    pan: channel.pan,
                    volume: channel.volume,
                    output: [[0.0; 64]; 2],
                })
            })
            .collect();

        // Solo los aislados (en otro proceso, de verdad bloqueados esperando el socket) se reparten
        // entre hilos: los que corren en este mismo proceso (Clap/Vst3 en proceso) siguen en el
        // hilo de audio, porque nada garantiza que admitan que se les llame desde otro hilo.
        let is_remote = |i: &crate::instrument::HostedInstrument| {
            matches!(i, crate::instrument::HostedInstrument::Remote(_))
        };
        if self.multithread_generators {
            if let Some(pool) = &self.generator_pool {
                let base = SyncPtr(pending.as_mut_ptr());
                let n = pending.len();
                pool.for_each(n, |idx| {
                    // SAFETY: el pool reparte cada índice de `0..n` a un único hilo, una sola vez,
                    // y `for_each` no vuelve hasta que todos han terminado; `pending` no se toca
                    // desde fuera hasta entonces, así que cada `&mut Pending` es exclusivo.
                    let item = unsafe { &mut *base.get(idx) };
                    if is_remote(item.instrument) {
                        item.output = *item.instrument.render(item.plugin, frames);
                    }
                });
            }
        }
        // Lo que no se tocó arriba (todo si el multihilo está apagado, o los no-aislados si está
        // encendido) se renderiza aquí, en serie, como siempre.
        for item in &mut pending {
            if !self.multithread_generators || self.generator_pool.is_none() || !is_remote(item.instrument) {
                item.output = *item.instrument.render(item.plugin, frames);
            }
        }

        for item in pending {
            let mut audio = item.output;
            let latency = item.instrument.latency_samples();
            let delay = self
                .instrument_delays
                .entry(item.id.to_string())
                .or_default();
            delay.set_length(
                self.compensation.source[item.mixer_track].saturating_sub(latency),
            );
            for i in 0..frames {
                let sample = delay.process([audio[0][i], audio[1][i]]);
                audio[0][i] = sample[0];
                audio[1][i] = sample[1];
            }
            let silent = item.muted || (any_solo && !item.solo);
            let angle = (item.pan.clamp(-1.0, 1.0) + 1.0) * 0.25 * std::f32::consts::PI;
            let volume = if silent {
                0.0
            } else {
                item.volume * std::f32::consts::SQRT_2
            };
            self.instrument_mix.push((
                item.mixer_track,
                [angle.cos() * volume, angle.sin() * volume],
                audio,
            ));
        }
    }

    /// Muestras de retardo global: un retardo negativo en una pista se consigue retrasando todo lo demás
    fn user_extra_frames(&self) -> usize {
        let earliest = self
            .project
            .mixer_tracks
            .iter()
            .skip(1)
            .map(|t| t.delay_ms.clamp(-1000.0, 1000.0))
            .fold(0.0_f32, f32::min);
        (-earliest * 0.001 * self.sample_rate) as usize
    }
    pub fn latency_samples(&self) -> usize {
        self.compensation.output[0] + self.user_extra_frames()
    }
    pub fn stem_latency_samples(&self) -> usize {
        self.compensation.input[0] + self.user_extra_frames()
    }

    pub(crate) fn configure_compensation(&mut self) {
        let mut fx = [0usize; MIXER_TRACKS];
        for (i, track) in self
            .project
            .mixer_tracks
            .iter()
            .enumerate()
            .take(MIXER_TRACKS)
        {
            for effect in &track.effects {
                if effect.enabled {
                    if let Some(reference) = &effect.plugin {
                        if let Some(processor) = self
                            .plugins
                            .get(&effect.id)
                            .filter(|p| p.plugin_id == reference.id)
                        {
                            fx[i] = fx[i].saturating_add(processor.latency_samples());
                        }
                    }
                }
            }
        }
        let mut source = [0usize; MIXER_TRACKS];
        for channel in &self.project.channels {
            if let ChannelInstrument::Clap(plugin) = &channel.instrument {
                if let Some(instrument) = self
                    .instruments
                    .get(&channel.id)
                    .filter(|i| i.plugin_id() == plugin.id)
                {
                    let track = channel.mixer_track.min(MAX_INSERT);
                    source[track] = source[track].max(instrument.latency_samples());
                }
            }
        }
        self.compensation
            .configure(&self.project.mixer_tracks, &self.routing, fx, source);
    }

    /// Aplica a las voces de notas con curva de bend grabada el valor que toca en este trozo
    fn play_bend_curves(&mut self, advance_steps: f64) {
        if self.bend_players.is_empty() {
            return;
        }
        let playing = self.playing;
        let master = self.project.master_pitch;
        let synth = &mut self.synth_voices;
        let fm = &mut self.fm_voices;
        let sampler = &mut self.sampler_voices;
        let instruments = &mut self.instruments;
        self.bend_players.retain_mut(|p| {
            let value = bend_at(&p.curve, p.age);
            let mut found = false;
            if p.kind == crate::instrument::EXPR_TUNING {
                for v in synth.iter_mut().filter(|v| v.channel_id == p.channel_id && v.note_id == Some(p.note_id)) {
                    v.midi_bend = value;
                    found = true;
                }
                for v in fm.iter_mut().filter(|v| v.channel_id == p.channel_id && v.note_id == Some(p.note_id)) {
                    v.midi_bend = value;
                    found = true;
                }
                for v in sampler.iter_mut().filter(|v| {
                    v.channel_id.as_deref() == Some(p.channel_id.as_str()) && v.note_id == Some(p.note_id)
                }) {
                    v.set_midi_bend(value);
                    found = true;
                }
            }
            if let Some(instrument) = instruments.get_mut(&p.channel_id) {
                let key = (p.note as f32 + master).round().clamp(0.0, 127.0) as u8;
                if instrument.held_notes() > 0 {
                    if p.sent != value {
                        instrument.note_expression(key, p.kind, value);
                        p.sent = value;
                    }
                    found = true;
                }
            }
            if playing {
                p.age += advance_steps as f32;
            }
            found
        });
    }

    fn refresh_voice_controls(&mut self) {
        let solo = self.project.channels.iter().any(|c| c.solo);
        let channels = &self.project.channels;
        let master_coarse = self.project.master_pitch.round();
        let master_fine = self.project.master_pitch - master_coarse;
        let volume = |c: &Channel| {
            if c.muted || (solo && !c.solo) {
                0.0
            } else {
                c.volume
            }
        };
        for v in &mut self.synth_voices {
            if let Some(ch) = channels.iter().find(|c| c.id == v.channel_id) {
                v.channel_vol = volume(ch);
                v.pan = (ch.pan + v.pan_offset).clamp(-1.0, 1.0);
                v.mixer_track = ch.mixer_track.min(MAX_INSERT);
                v.note = v.source_note + master_coarse as i32;
                v.master_fine = master_fine;
                if let ChannelInstrument::Synth(params) = &ch.instrument {
                    if &v.params != params {
                        v.params.clone_from(params);
                    }
                }
            }
        }
        for v in &mut self.fm_voices {
            if let Some(ch) = channels.iter().find(|c| c.id == v.channel_id) {
                v.mixer_track = ch.mixer_track.min(MAX_INSERT);
                v.note = v.source_note + master_coarse as i32;
                v.master_fine = master_fine;
                if let ChannelInstrument::Fm(params) = &ch.instrument {
                    v.update_controls(volume(ch), (ch.pan + v.pan_offset).clamp(-1.0, 1.0), params);
                }
            }
        }
        for v in &mut self.drum_voices {
            if let Some(ch) = channels
                .iter()
                .find(|c| Some(&c.id) == v.channel_id.as_ref())
            {
                if let ChannelInstrument::Drum(params) = &ch.instrument {
                    v.params = params.clone();
                    v.params.pitch += v.note_offset + self.project.master_pitch;
                }
                v.channel_vol = volume(ch);
                v.pan = (ch.pan + v.pan_offset).clamp(-1.0, 1.0);
                v.mixer_track = ch.mixer_track.min(MAX_INSERT);
            }
        }
        for v in &mut self.sampler_voices {
            if let Some(ch) = channels
                .iter()
                .find(|c| Some(&c.id) == v.channel_id.as_ref())
            {
                v.channel_vol = volume(ch);
                v.pan = (ch.pan + v.pan_offset).clamp(-1.0, 1.0);
                v.mixer_track = ch.mixer_track.min(MAX_INSERT);
                if let ChannelInstrument::Sampler(params) = &ch.instrument {
                    v.update_pitch(params.pitch + self.project.master_pitch);
                    v.attack = params.attack;
                    v.release = params.release;
                    v.filter_cutoff = params.filter_cutoff;
                }
            }
        }
    }

    /// Activa las salidas directas por pista (solo el motor que toca por el dispositivo): `max_frames`
    /// es el mayor bloque que se pedirá a `render_block`.
    pub fn enable_direct_outputs(&mut self, max_frames: usize, device_channels: usize) {
        self.direct_enabled = true;
        self.device_channels = device_channels;
        self.direct_out = (0..DIRECT_PAIRS).map(|_| [vec![0.0; max_frames], vec![0.0; max_frames]]).collect();
    }

    /// Retardo real de la cola del monitor (en frames de entrada); `None` si no hay monitor activo
    pub fn monitor_queue_frames(&self) -> Option<u32> {
        self.monitor.as_deref().map(|m| m.queued_frames() as u32)
    }

    /// Frames perdidos por desbordamiento del canal del monitor; `None` si no hay monitor activo
    pub fn monitor_lost_frames(&self) -> Option<u32> {
        self.monitor.as_deref().map(|m| m.lost_frames() as u32)
    }

    pub fn render_block(&mut self, out_l: &mut [f32], out_r: &mut [f32]) {
        let frames = out_l.len().min(out_r.len());
        for (pair, used) in self.direct_used.iter_mut().enumerate() {
            if std::mem::take(used) {
                self.direct_out[pair][0].fill(0.0);
                self.direct_out[pair][1].fill(0.0);
            }
        }
        self.user_extra = self.user_extra_frames();
        self.user_delay_bus0.set_length(self.user_extra);
        let has_live_audio = self.playing
            || self.count_in > 0.0
            || self.recording_audio
            || self.monitor.is_some()
            || self.preview.is_some()
            || !self.synth_voices.is_empty()
            || !self.fm_voices.is_empty()
            || !self.drum_voices.is_empty()
            || !self.sampler_voices.is_empty()
            || !self.metronome_voices.is_empty()
            || self.instruments.values().any(|instrument| instrument.held_notes() > 0);
        if has_live_audio {
            self.idle_silent_samples = 0;
        } else {
            self.idle_silent_samples = self.idle_silent_samples.saturating_add(frames);
            if self.smart_disable && self.idle_silent_samples > (self.sample_rate * 4.0) as usize {
                out_l[..frames].fill(0.0);
                out_r[..frames].fill(0.0);
                for i in 0..MIXER_TRACKS {
                    self.peaks_l[i] = 0.0;
                    self.peaks_r[i] = 0.0;
                }
                return;
            }
        }

        self.configure_compensation();
        if let Some(monitor) = &mut self.monitor {
            monitor.prepare(frames, self.sample_rate as u32);
        }

        let (loop_start, mut loop_end) = match self.project.loop_mode {
            LoopMode::Pattern => (
                0.0,
                self.project
                    .active_pattern()
                    .map(|p| p.length_steps as f64)
                    .unwrap_or(16.0)
                    .max(1.0),
            ),
            LoopMode::Song => match (self.project.song_loop_start, self.project.song_loop_end) {
                (Some(s), Some(e)) if e > s + 1.0 => (s as f64, e as f64),
                _ => (0.0, (self.project.song_length_steps() as f64).max(16.0)),
            },
        };
        if self.no_loop || (self.recording_audio && self.project.loop_mode == LoopMode::Song) {
            loop_end = f64::MAX;
        }
        let loop_span = (loop_end - loop_start).max(1.0);

        // Decay peak meters smoothly per block
        let decay = 0.86f32;
        for i in 0..MIXER_TRACKS {
            self.peaks_l[i] *= decay;
            self.peaks_r[i] *= decay;
        }

        // Process in sub-blocks of 64 samples for tight step scheduling accuracy
        let mut offset = 0;
        let any_mixer_solo = self.project.mixer_tracks.iter().skip(1).any(|m| m.solo);

        while offset < frames {
            let chunk = (frames - offset).min(64);
            let block_start = self.playhead_step.max(loop_start);
            if self.playing && self.project.loop_mode == LoopMode::Song {
                self.project.apply_automation(block_start as f32);
            }
            // por trozo: el tempo puede cambiar con la automatización
            let steps_per_sample = self.steps_per_sample();
            if self.count_in > 0.0 {
                // cuenta atrás: un clic por pulso y el cabezal quieto hasta que termine
                let advance = chunk as f64 * steps_per_sample;
                let (from, to) = (self.count_in_elapsed, self.count_in_elapsed + advance);
                let first_beat = (from / 4.0).ceil() as i64;
                let last_beat = (to / 4.0).ceil() as i64;
                for beat in first_beat..last_beat {
                    let accent = beat.rem_euclid(self.project.beats_per_bar.max(1) as i64) == 0;
                    self.metronome_voices.push(MetronomeVoice::new(accent));
                }
                self.count_in_elapsed = to;
                self.count_in -= advance;
                if self.count_in <= 0.0 {
                    self.count_in = 0.0;
                    self.playing = true;
                    self.just_started = true;
                    self.reset_all_plugins();
                }
            }
            if self.playing {
                if self.playhead_step < loop_start {
                    self.playhead_step = loop_start;
                }
                let start_step = self.playhead_step;
                let end_step = start_step + chunk as f64 * steps_per_sample;
                let inc_start = self.just_started;
                self.just_started = false;
                if inc_start {
                    self.clock_epoch = self.clock_epoch.wrapping_add(1);
                    self.clock_origin = start_step;
                    self.clock_steps = 0.0;
                }
                self.clock_steps += end_step - start_step;

                if end_step >= loop_end {
                    self.schedule_range(start_step, loop_end, inc_start);
                    let rem = (end_step - loop_end) % loop_span;
                    self.schedule_range(loop_start, loop_start + rem, true);
                    self.playhead_step = loop_start + rem;
                } else {
                    self.schedule_range(start_step, end_step, inc_start);
                    self.playhead_step = end_step;
                }
            }

            let seconds = match &self.tempo_map {
                Some(map) => seconds_at(map, block_start),
                None => block_start * 15.0 / self.project.bpm.max(30.0) as f64,
            };
            let transport = crate::instrument::PluginTransport {
                bpm: self.project.bpm as f64,
                beats: block_start / 4.0,
                seconds,
                sample_rate: self.sample_rate as f64,
                beats_per_bar: self.project.beats_per_bar as u16,
                playing: self.playing,
                recording: self.recording_audio,
            };
            for plugin in self.plugins.values_mut() {
                plugin.set_transport(transport);
            }
            for instrument in self.instruments.values_mut() {
                instrument.set_transport(transport);
            }
            self.refresh_voice_controls();
            self.play_bend_curves(chunk as f64 * steps_per_sample);
            self.render_instruments(chunk);

            // Fase A: generadores propios (voces, clips, entrada monitorizada) hacia la entrada de
            // cada pista del Mezclador. Usa un array local por muestra (como antes de introducir
            // `track_scratch`), porque `mix_audio_clips` necesita `&mut [f32; MIXER_TRACKS]`
            // completo; al final de cada muestra se copia a `track_scratch[pista].input[frame_i]`.
            for ts in &mut self.track_scratch {
                ts.main[..chunk].fill([0.0; 2]);
                ts.peak = [0.0; 2];
                ts.active = false;
            }
            for row in &mut self.compensation.edges {
                for (_, _, buf) in row.iter_mut() {
                    buf[..chunk].fill([0.0; 2]);
                }
            }

            for frame_i in 0..chunk {
                let mut bus_l = [0.0f32; MIXER_TRACKS];
                let mut bus_r = [0.0f32; MIXER_TRACKS];
                for v in &mut self.synth_voices {
                    let (l, r) = v.next_sample(self.sample_rate);
                    let idx = v.mixer_track.min(MAX_INSERT);
                    bus_l[idx] += l;
                    bus_r[idx] += r;
                }
                for v in &mut self.fm_voices {
                    let (l, r) = v.next_sample(self.sample_rate);
                    let idx = v.mixer_track.min(MAX_INSERT);
                    bus_l[idx] += l;
                    bus_r[idx] += r;
                }
                for v in &mut self.drum_voices {
                    let (l, r) = v.next_sample(self.sample_rate);
                    let idx = v.mixer_track.min(MAX_INSERT);
                    bus_l[idx] += l;
                    bus_r[idx] += r;
                }
                for v in &mut self.sampler_voices {
                    let (l, r) = v.next_sample(self.sample_rate);
                    let idx = v.mixer_track.min(MAX_INSERT);
                    bus_l[idx] += l;
                    bus_r[idx] += r;
                }
                if let Some(v) = &mut self.preview {
                    let (l, r) = v.next_sample(self.sample_rate);
                    let track = self.preview_track.min(MIXER_TRACKS - 1);
                    bus_l[track] += l * self.preview_gain;
                    bus_r[track] += r * self.preview_gain;
                }
                for v in &mut self.metronome_voices {
                    let (l, r) = v.next_sample(self.sample_rate);
                    let track = self.metronome_track.min(MIXER_TRACKS - 1);
                    bus_l[track] += l;
                    bus_r[track] += r;
                }

                if self.playing && self.project.loop_mode == LoopMode::Song {
                    let mut step = block_start + frame_i as f64 * steps_per_sample;
                    if step >= loop_end {
                        step = loop_start + (step - loop_end) % loop_span;
                    }
                    mix_audio_clips(&self.project, &self.tempo_map, step, &mut bus_l, &mut bus_r);
                }

                if let Some(frame) = self
                    .monitor
                    .as_mut()
                    .and_then(|input| input.next(self.sample_rate))
                {
                    // El monitorizado en directo solo suena mientras se graba de verdad: fuera de
                    // una toma, armar o seleccionar una pista para "Escuchar entrada" no debe meter
                    // ruido por los altavoces, solo sirve para comprobar niveles (level() en
                    // input::Recorder, aparte de este bus). Seguimos leyendo `next()` igualmente
                    // para no acumular la cola sin drenar. `recording_marker` no vale para esto:
                    // se consume tras la primera marca de alineación (ver más abajo), así que la
                    // puerta tiene que ser el flag persistente de toda la toma.
                    if self.recording_audio {
                        let selected = self.project.selected_mixer_track;
                        let any_armed = self.project.mixer_tracks.iter().any(|t| t.record_input.is_some());
                        for (i, track) in self
                            .project
                            .mixer_tracks
                            .iter()
                            .enumerate()
                            .take(MIXER_TRACKS)
                        {
                            let global = self.monitor_all
                                && if any_armed { track.record_input.is_some() } else { i == selected };
                            if !track.input_monitor && !global {
                                continue;
                            }
                            let left = track.record_input.unwrap_or(0) as usize;
                            let right = if track.record_stereo { left + 1 } else { left };
                            if left < frame.channels && right < frame.channels {
                                bus_l[i] += frame.samples[left];
                                bus_r[i] += frame.samples[right];
                            }
                        }
                    }
                }

                // Primero se alinean los generadores locales; después, las entradas de cada bus.
                for i in 0..MIXER_TRACKS {
                    let v = self.compensation.native[i].process([bus_l[i], bus_r[i]]);
                    bus_l[i] = v[0];
                    bus_r[i] = v[1];
                }
                for (track, gain, audio) in &self.instrument_mix {
                    bus_l[*track] += audio[0][frame_i] * gain[0];
                    bus_r[*track] += audio[1][frame_i] * gain[1];
                }
                for i in 0..MIXER_TRACKS {
                    let v = self.compensation.direct[i].process([bus_l[i], bus_r[i]]);
                    bus_l[i] = v[0];
                    bus_r[i] = v[1];
                }

                // lo que va directo al Maestro (sin inserto) también espera, como el resto de pistas
                let v = self.user_delay_bus0.process([bus_l[0], bus_r[0]]);
                bus_l[0] = v[0];
                bus_r[0] = v[1];

                // Señal de disparo del sidechain: lo que entra en cada pista, antes de FX y envíos.
                // Se guarda una copia por muestra (`duck_snapshot`): la fase B ya no comparte el
                // mismo paso de muestra que esto, así que no puede leer `duck_env` según se escribe.
                let keys: [f32; MIXER_TRACKS] =
                    std::array::from_fn(|i| bus_l[i].abs().max(bus_r[i].abs()));
                for (env, key) in self.duck_env.iter_mut().zip(keys) {
                    // ataque instantáneo, relajación ~120 ms
                    *env = key.max(*env * (1.0 - 1.0 / (0.12 * self.sample_rate)));
                }
                self.duck_snapshot[frame_i] = self.duck_env;

                for i in 0..MIXER_TRACKS {
                    self.track_scratch[i].input[frame_i] = [bus_l[i], bus_r[i]];
                }
            }

            // Fase B: cada pista del Mezclador, de principio a fin de sus 64 muestras antes de
            // pasar a la siguiente (antes: todas las pistas, muestra a muestra). Cada pista solo
            // escribe su propio `track_scratch[idx]` y sus propios envíos salientes
            // (`compensation.edges[idx]`): "tira" de lo que le entra por envío (en vez de que el
            // origen lo "empuje" a un array compartido entre pistas), recorriendo `routing.order`
            // hasta `idx` para sumar en el mismo orden en que el origen habría empujado antes. Así
            // ninguna pista toca el estado de otra, que es lo que permitiría, más adelante, repartir
            // esta fase entre varios hilos sin que se pisen entre sí.
            // Una única pasada por el mapa de plugins (segura: cada entrada es disjunta de las
            // demás) para sacar un puntero por plugin antes de repartir nada entre pistas: así un
            // hilo del pool puede usar el suyo sin un `&mut HashMap` compartido con los demás.
            // `clear` conserva la reserva: no hay asignación aquí salvo la primera vez que crece.
            self.plugin_ptrs.clear();
            self.plugin_ptrs
                .extend(self.plugins.iter_mut().map(|(&id, p)| (id, SyncPtr(p.as_mut() as *mut _))));
            // Fijos para todo el trozo: ninguno cambia de tanda a tanda dentro de él.
            let stems_base = self.stems.as_mut().map(|v| SyncPtr(v.as_mut_ptr()));
            let analyzer_track = self.analyzer_track;
            let analyzer_ring_ptr = SyncPtr(&mut self.analyzer_ring as *mut Vec<f32>);
            let analyzer_pos_ptr = SyncPtr(&mut self.analyzer_pos as *mut usize);
            for level in 0..self.routing.levels.len() {
                // Se tira de los envíos entrantes de golpe, una vez por pista de la tanda (no en
                // cada una de sus 64 muestras): `incoming[idx]` respeta el mismo orden relativo
                // que `order`, así que la suma da el mismo resultado en coma flotante que
                // recorrerlo muestra a muestra. Una tanda solo recibe de tandas anteriores (ya
                // terminadas), nunca de la suya: por eso es seguro hacerlo antes de repartir nada.
                for &idx in &self.routing.levels[level] {
                    for &from in &self.routing.incoming[idx] {
                        if let Some(buf) = self.compensation.edge_buf(from, idx) {
                            let buf = *buf;
                            for frame_i in 0..chunk {
                                self.track_scratch[idx].input[frame_i][0] += buf[frame_i][0];
                                self.track_scratch[idx].input[frame_i][1] += buf[frame_i][1];
                            }
                        }
                    }
                }

                // Una pista va al pool solo si tiene al menos un plugin activo y todos los que
                // tiene son aislados (en otro proceso, bloqueados esperando su propio socket: por
                // eso merece la pena solaparlos). Con algún efecto nativo o en este mismo proceso,
                // o si su id de plugin se repite en otra pista de la tanda, se queda en el hilo de
                // audio, igual que toda la tanda sin al menos dos pistas así que repartir.
                self.pooled_scratch.clear();
                self.local_scratch.clear();
                self.level_plugin_ids.clear();
                if self.multithread_mixer && self.generator_pool.is_some() && self.stems.is_none() {
                    for &idx in &self.routing.levels[level] {
                        for fx_cfg in &self.project.mixer_tracks[idx].effects {
                            if fx_cfg.enabled
                                && fx_cfg.plugin.is_some()
                                && self.plugin_ptrs.contains_key(&fx_cfg.id)
                            {
                                self.level_plugin_ids.push(fx_cfg.id);
                            }
                        }
                    }
                    for &idx in &self.routing.levels[level] {
                        let track = &self.project.mixer_tracks[idx];
                        let mut has_plugin = false;
                        let mut poolable = true;
                        for fx_cfg in &track.effects {
                            if !fx_cfg.enabled || fx_cfg.plugin.is_none() {
                                continue;
                            }
                            let Some(&SyncPtr(p)) = self.plugin_ptrs.get(&fx_cfg.id) else {
                                continue;
                            };
                            // SAFETY: todavía en serie, antes de repartir nada entre hilos, y solo
                            // se lee (`plugin_id`/`is_remote`): no hay ningún hilo tocando el
                            // plugin a la vez.
                            if unsafe { &(*p).plugin_id } != &fx_cfg.plugin.as_ref().unwrap().id {
                                continue;
                            }
                            has_plugin = true;
                            let unique = self
                                .level_plugin_ids
                                .iter()
                                .filter(|&&id| id == fx_cfg.id)
                                .count()
                                == 1;
                            if !unique || !unsafe { (*p).is_remote() } {
                                poolable = false;
                            }
                        }
                        if self.force_pool_all || (has_plugin && poolable) {
                            self.pooled_scratch.push(idx);
                        } else {
                            self.local_scratch.push(idx);
                        }
                    }
                } else {
                    self.local_scratch.extend_from_slice(&self.routing.levels[level]);
                }
                if self.pooled_scratch.len() < 2 {
                    self.local_scratch.extend(self.pooled_scratch.drain(..));
                }

                // Punteros disjuntos a lo que cada pista toca en exclusiva: permiten llamar a
                // `process_track` desde cualquier hilo del pool sin un `&mut self` compartido.
                let scratch_base = SyncPtr(self.track_scratch.as_mut_ptr());
                let eq_base = SyncPtr(self.track_eq.as_mut_ptr());
                let fx_base = SyncPtr(self.mixer_fx.as_mut_ptr());
                let master_base = SyncPtr(self.compensation.master.as_mut_ptr());
                let user_delay_base = SyncPtr(self.user_delay.as_mut_ptr());
                let user_delay_send_base = SyncPtr(self.user_delay_send.as_mut_ptr());
                let edges_base = SyncPtr(self.compensation.edges.as_mut_ptr());
                let mixer_tracks = &self.project.mixer_tracks;
                let duck_snapshot = &self.duck_snapshot;
                let plugin_ptrs = &self.plugin_ptrs;
                let sample_rate = self.sample_rate;
                let user_extra = self.user_extra;
                let stem_offset = self.stem_offset;
                let run = |idx: usize| {
                    // SAFETY: `idx` solo se entrega una vez por tanda, a un único hilo a la vez
                    // (el pool no vuelve de `for_each` hasta que todos han terminado, y la parte
                    // en serie de abajo solo llama con los índices que no se mandaron al pool):
                    // cada `&mut` de aquí es exclusivo mientras dura esta llamada.
                    let analyzer = if idx == analyzer_track {
                        Some((
                            unsafe { &mut *analyzer_ring_ptr.get(0) },
                            unsafe { &mut *analyzer_pos_ptr.get(0) },
                        ))
                    } else {
                        None
                    };
                    let stem = stems_base.map(|p| unsafe { &mut *p.get(idx) });
                    process_track(
                        idx,
                        &mixer_tracks[idx],
                        any_mixer_solo,
                        sample_rate,
                        user_extra,
                        chunk,
                        offset,
                        stem_offset,
                        duck_snapshot,
                        unsafe { &mut *scratch_base.get(idx) },
                        unsafe { &mut *eq_base.get(idx) },
                        unsafe { &mut *fx_base.get(idx) },
                        plugin_ptrs,
                        unsafe { &mut *master_base.get(idx) },
                        unsafe { &mut *user_delay_base.get(idx) },
                        unsafe { &mut *user_delay_send_base.get(idx) },
                        unsafe { &mut *edges_base.get(idx) },
                        stem,
                        analyzer,
                    );
                };
                if !self.pooled_scratch.is_empty() {
                    // Ya comprobado arriba: solo se llega aquí con pool de verdad y al menos dos
                    // pistas que mandarle.
                    let pool = self.generator_pool.as_ref().unwrap();
                    let pooled = &self.pooled_scratch;
                    self.pool_dispatch_count.fetch_add(1, Ordering::Relaxed);
                    if !pool.for_each(pooled.len(), |i| run(pooled[i])) {
                        // Un plugin aislado entró en pánico: silencia justo lo que esta tanda iba
                        // a dejar a medias (sus salidas y sus envíos salientes), no el resto del
                        // trozo, que ya se procesó o se procesará bien en su propia llamada.
                        for &idx in pooled {
                            self.track_scratch[idx].main[..chunk].fill([0.0; 2]);
                            self.track_scratch[idx].peak = [0.0; 2];
                            self.track_scratch[idx].active = false;
                            for (_, _, buf) in self.compensation.edges[idx].iter_mut() {
                                buf[..chunk].fill([0.0; 2]);
                            }
                        }
                    }
                }
                for &idx in &self.local_scratch {
                    run(idx);
                }
            }

            // Pasada final, en serie: suma lo que cada pista dejó en su `main` al Maestro o a su
            // salida directa, y vuelca picos/`direct_used`. Es la única parte que toca los sumideros
            // compartidos entre pistas, así que hace falta que siga siendo en serie aunque la fase B
            // de arriba se reparta entre hilos.
            for ordered in 0..self.routing.order.len() {
                let idx = self.routing.order[ordered];
                self.peaks_l[idx] = self.peaks_l[idx].max(self.track_scratch[idx].peak[0]);
                self.peaks_r[idx] = self.peaks_r[idx].max(self.track_scratch[idx].peak[1]);
                if !self.track_scratch[idx].active {
                    continue;
                }
                let track = &self.project.mixer_tracks[idx];
                let direct_pair = track
                    .output_pair
                    .map(usize::from)
                    .filter(|&p| self.direct_enabled && p < DIRECT_PAIRS && 2 * p + 1 < self.device_channels);
                let route_to_master = track.route_to_master;
                for frame_i in 0..chunk {
                    let aligned = self.track_scratch[idx].main[frame_i];
                    let direct_slot = direct_pair.filter(|_| offset + frame_i < self.direct_out[0][0].len());
                    if let Some(pair) = direct_slot {
                        // salida directa al dispositivo: no pasa por el Maestro
                        self.direct_used[pair] = true;
                        self.direct_out[pair][0][offset + frame_i] += aligned[0];
                        self.direct_out[pair][1][offset + frame_i] += aligned[1];
                    } else if route_to_master {
                        self.track_scratch[0].input[frame_i][0] += aligned[0];
                        self.track_scratch[0].input[frame_i][1] += aligned[1];
                    }
                }
            }

            // Fase C: bus Maestro, ya con todo lo que le llega de las pistas de la fase B.
            for frame_i in 0..chunk {
                let mut ml = self.track_scratch[0].input[frame_i][0];
                let mut mr = self.track_scratch[0].input[frame_i][1];
                if let Some(master) = self.project.mixer_tracks.first() {
                    if master.eq_bands.iter().any(|b| !b.is_flat()) {
                        (ml, mr) = self.track_eq[0].process(ml, mr, &master.eq_bands, self.sample_rate);
                    }
                    if let Some(fx_list) = self.mixer_fx.first_mut() {
                        for (fx_idx, (_, inst)) in fx_list.iter_mut().enumerate() {
                            if let Some(fx_cfg) = master.effects.get(fx_idx) {
                                let plugin = if fx_cfg.enabled && fx_cfg.plugin.is_some() {
                                    self.plugins.get_mut(&fx_cfg.id).map(|b| &mut **b)
                                } else {
                                    None
                                };
                                (ml, mr) = apply_effect(
                                    inst,
                                    plugin,
                                    ml,
                                    mr,
                                    fx_cfg,
                                    self.sample_rate,
                                );
                            }
                        }
                    }
                    let mid = (ml + mr) * 0.5;
                    let side = (ml - mr) * 0.5 * master.stereo_width.clamp(0.0, 2.0);
                    let phase = if master.invert_phase { -1.0 } else { 1.0 };
                    ml = (mid + side) * phase;
                    mr = (mid - side) * phase;
                    let m_vol = if master.muted {
                        0.0
                    } else {
                        master.volume * self.project.master_volume
                    };
                    ml *= m_vol;
                    mr *= m_vol;
                }

                if self.analyzer_track == 0 {
                    self.push_analyzer((ml + mr) * 0.5);
                }

                // Soft limiter / safety clipper on output
                ml = (ml * 0.95).tanh();
                mr = (mr * 0.95).tanh();

                self.peaks_l[0] = self.peaks_l[0].max(ml.abs());
                self.peaks_r[0] = self.peaks_r[0].max(mr.abs());

                let out_pos = offset + frame_i;
                out_l[out_pos] = ml;
                out_r[out_pos] = mr;

                if out_pos % 4 == 0 {
                    self.scope_buf[self.scope_idx] = (ml + mr) * 0.5;
                    self.scope_idx = (self.scope_idx + 1) % self.scope_buf.len();
                }
            }

            // Reap finished voices
            self.synth_voices.retain(|v| !v.is_done());
            self.fm_voices.retain(|v| !v.is_done());
            self.drum_voices.retain(|v| !v.is_done());
            self.sampler_voices.retain(|v| !v.is_done());
            self.metronome_voices.retain(|v| !v.is_done());

            offset += chunk;
        }
    }
}

pub struct AudioEngineHandle {
    pub tx: Sender<AudioCommand>,
    pub telemetry: Arc<AudioTelemetry>,
    pub sample_rate: f32,
    _stream: Option<cpal::Stream>,
    running: Arc<AtomicBool>,
}

impl AudioEngineHandle {
    /// Para el motor y suelta el dispositivo de salida (para poder abrir otro, o el mismo con otra configuración)
    pub fn stop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        self._stream = None;
    }

    pub fn start(initial_project: ProjectState) -> Self {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

        let (tx, rx) = unbounded::<AudioCommand>();
        let running = Arc::new(AtomicBool::new(true));
        let settings = crate::audio_settings::Settings::load();
        let host = crate::audio_settings::preferred_host(&settings);
        // Un nombre de dispositivo guardado es específico del host (ASIO/WASAPI): si se cambia de
        // host (p. ej. al desactivar "Usar ASIO") el nombre recordado deja de existir y hay que
        // caer a la salida predeterminada en vez de negarse a arrancar el audio.
        let device = match &settings.output_device {
            Some(name) => crate::audio_settings::find_device(false, name, &settings)
                .or_else(|| host.default_output_device()),
            None => host.default_output_device(),
        };

        let mut startup_error =
            "No está disponible el dispositivo de salida seleccionado".to_string();
        if let Some(dev) = device {
            let dev_name = dev
                .description()
                .map(|d| crate::input::spanish_device_name(d.name()))
                .unwrap_or_else(|_| "Salida de audio predeterminada".into());

            match crate::audio_settings::output_config(&dev, &settings) {
                Ok(default_cfg) => {
                    let sr = default_cfg.sample_rate() as f32;
                    let format = default_cfg.sample_format();
                    let mut cfg: cpal::StreamConfig = default_cfg.into();
                    if let Some(frames) = settings.buffer_frames {
                        cfg.buffer_size = cpal::BufferSize::Fixed(frames);
                    }
                    let telemetry = Arc::new(AudioTelemetry::new(format!(
                        "{dev_name} ({sr:.0} Hz, {format:?}, {} canales, {})",
                        cfg.channels,
                        host.id().name()
                    )));
                    // `HostId::Asio` solo existe compilado con la feature `asio` (ver `preferred_host`).
                    #[cfg(all(windows, feature = "asio"))]
                    telemetry
                        .using_asio
                        .store(host.id() == cpal::HostId::Asio, Ordering::Relaxed);
                    let stream_res = match format {
                        cpal::SampleFormat::F32 => output_stream::<f32>(
                            &dev,
                            cfg,
                            initial_project.clone(),
                            rx.clone(),
                            Arc::clone(&telemetry),
                            settings.output_pair as usize * 2,
                            settings.resampling_quality,
                            settings.audio_thread_priority,
                            settings.safe_overloads,
                            settings.smart_disable,
                            settings.preview_track,
                            settings.metronome_track,
                            settings.reset_plugins_on_transport,
                            settings.play_truncated_notes_on_transport,
                            settings.multithread_generators,
                            settings.multithread_mixer,
                        ),
                        cpal::SampleFormat::F64 => output_stream::<f64>(
                            &dev,
                            cfg,
                            initial_project.clone(),
                            rx.clone(),
                            Arc::clone(&telemetry),
                            settings.output_pair as usize * 2,
                            settings.resampling_quality,
                            settings.audio_thread_priority,
                            settings.safe_overloads,
                            settings.smart_disable,
                            settings.preview_track,
                            settings.metronome_track,
                            settings.reset_plugins_on_transport,
                            settings.play_truncated_notes_on_transport,
                            settings.multithread_generators,
                            settings.multithread_mixer,
                        ),
                        cpal::SampleFormat::I8 => output_stream::<i8>(
                            &dev,
                            cfg,
                            initial_project.clone(),
                            rx.clone(),
                            Arc::clone(&telemetry),
                            settings.output_pair as usize * 2,
                            settings.resampling_quality,
                            settings.audio_thread_priority,
                            settings.safe_overloads,
                            settings.smart_disable,
                            settings.preview_track,
                            settings.metronome_track,
                            settings.reset_plugins_on_transport,
                            settings.play_truncated_notes_on_transport,
                            settings.multithread_generators,
                            settings.multithread_mixer,
                        ),
                        cpal::SampleFormat::I16 => output_stream::<i16>(
                            &dev,
                            cfg,
                            initial_project.clone(),
                            rx.clone(),
                            Arc::clone(&telemetry),
                            settings.output_pair as usize * 2,
                            settings.resampling_quality,
                            settings.audio_thread_priority,
                            settings.safe_overloads,
                            settings.smart_disable,
                            settings.preview_track,
                            settings.metronome_track,
                            settings.reset_plugins_on_transport,
                            settings.play_truncated_notes_on_transport,
                            settings.multithread_generators,
                            settings.multithread_mixer,
                        ),
                        cpal::SampleFormat::I24 => output_stream::<cpal::I24>(
                            &dev,
                            cfg,
                            initial_project.clone(),
                            rx.clone(),
                            Arc::clone(&telemetry),
                            settings.output_pair as usize * 2,
                            settings.resampling_quality,
                            settings.audio_thread_priority,
                            settings.safe_overloads,
                            settings.smart_disable,
                            settings.preview_track,
                            settings.metronome_track,
                            settings.reset_plugins_on_transport,
                            settings.play_truncated_notes_on_transport,
                            settings.multithread_generators,
                            settings.multithread_mixer,
                        ),
                        cpal::SampleFormat::I32 => output_stream::<i32>(
                            &dev,
                            cfg,
                            initial_project.clone(),
                            rx.clone(),
                            Arc::clone(&telemetry),
                            settings.output_pair as usize * 2,
                            settings.resampling_quality,
                            settings.audio_thread_priority,
                            settings.safe_overloads,
                            settings.smart_disable,
                            settings.preview_track,
                            settings.metronome_track,
                            settings.reset_plugins_on_transport,
                            settings.play_truncated_notes_on_transport,
                            settings.multithread_generators,
                            settings.multithread_mixer,
                        ),
                        cpal::SampleFormat::I64 => output_stream::<i64>(
                            &dev,
                            cfg,
                            initial_project.clone(),
                            rx.clone(),
                            Arc::clone(&telemetry),
                            settings.output_pair as usize * 2,
                            settings.resampling_quality,
                            settings.audio_thread_priority,
                            settings.safe_overloads,
                            settings.smart_disable,
                            settings.preview_track,
                            settings.metronome_track,
                            settings.reset_plugins_on_transport,
                            settings.play_truncated_notes_on_transport,
                            settings.multithread_generators,
                            settings.multithread_mixer,
                        ),
                        cpal::SampleFormat::U8 => output_stream::<u8>(
                            &dev,
                            cfg,
                            initial_project.clone(),
                            rx.clone(),
                            Arc::clone(&telemetry),
                            settings.output_pair as usize * 2,
                            settings.resampling_quality,
                            settings.audio_thread_priority,
                            settings.safe_overloads,
                            settings.smart_disable,
                            settings.preview_track,
                            settings.metronome_track,
                            settings.reset_plugins_on_transport,
                            settings.play_truncated_notes_on_transport,
                            settings.multithread_generators,
                            settings.multithread_mixer,
                        ),
                        cpal::SampleFormat::U16 => output_stream::<u16>(
                            &dev,
                            cfg,
                            initial_project.clone(),
                            rx.clone(),
                            Arc::clone(&telemetry),
                            settings.output_pair as usize * 2,
                            settings.resampling_quality,
                            settings.audio_thread_priority,
                            settings.safe_overloads,
                            settings.smart_disable,
                            settings.preview_track,
                            settings.metronome_track,
                            settings.reset_plugins_on_transport,
                            settings.play_truncated_notes_on_transport,
                            settings.multithread_generators,
                            settings.multithread_mixer,
                        ),
                        cpal::SampleFormat::U24 => output_stream::<cpal::U24>(
                            &dev,
                            cfg,
                            initial_project.clone(),
                            rx.clone(),
                            Arc::clone(&telemetry),
                            settings.output_pair as usize * 2,
                            settings.resampling_quality,
                            settings.audio_thread_priority,
                            settings.safe_overloads,
                            settings.smart_disable,
                            settings.preview_track,
                            settings.metronome_track,
                            settings.reset_plugins_on_transport,
                            settings.play_truncated_notes_on_transport,
                            settings.multithread_generators,
                            settings.multithread_mixer,
                        ),
                        cpal::SampleFormat::U32 => output_stream::<u32>(
                            &dev,
                            cfg,
                            initial_project.clone(),
                            rx.clone(),
                            Arc::clone(&telemetry),
                            settings.output_pair as usize * 2,
                            settings.resampling_quality,
                            settings.audio_thread_priority,
                            settings.safe_overloads,
                            settings.smart_disable,
                            settings.preview_track,
                            settings.metronome_track,
                            settings.reset_plugins_on_transport,
                            settings.play_truncated_notes_on_transport,
                            settings.multithread_generators,
                            settings.multithread_mixer,
                        ),
                        cpal::SampleFormat::U64 => output_stream::<u64>(
                            &dev,
                            cfg,
                            initial_project.clone(),
                            rx.clone(),
                            Arc::clone(&telemetry),
                            settings.output_pair as usize * 2,
                            settings.resampling_quality,
                            settings.audio_thread_priority,
                            settings.safe_overloads,
                            settings.smart_disable,
                            settings.preview_track,
                            settings.metronome_track,
                            settings.reset_plugins_on_transport,
                            settings.play_truncated_notes_on_transport,
                            settings.multithread_generators,
                            settings.multithread_mixer,
                        ),
                        _ => Err("Formato de salida no compatible".to_string()),
                    };

                    match stream_res {
                        Ok(stream) => match stream.play() {
                            Ok(()) => {
                                return Self {
                                    tx,
                                    telemetry,
                                    sample_rate: sr,
                                    _stream: Some(stream),
                                    running,
                                };
                            }
                            Err(e) => startup_error = e.to_string(),
                        },
                        Err(e) => startup_error = e,
                    }
                }
                Err(e) => startup_error = e,
            }
        }

        // Silent clock when the requested device/configuration is unavailable
        let telemetry = Arc::new(AudioTelemetry::new(format!(
            "Sin salida de audio: {startup_error}. Revisa Opciones → Configuración de audio"
        )));
        let tel_bg = Arc::clone(&telemetry);
        let sr = 44100.0f32;
        let background_running = Arc::clone(&running);
        std::thread::spawn(move || {
            let mut core = AudioCore::new(sr, initial_project);
            let mut out_l = vec![0.0f32; 512];
            let mut out_r = vec![0.0f32; 512];
            let period = std::time::Duration::from_secs_f64(512.0 / sr as f64);
            let mut deadline = std::time::Instant::now();
            while background_running.load(Ordering::Relaxed) {
                while let Ok(cmd) = rx.try_recv() {
                    core.handle_command(cmd);
                }
                core.render_block(&mut out_l, &mut out_r);
                tel_bg.is_playing.store(core.playing || core.count_in > 0.0, Ordering::Relaxed);
                tel_bg
                    .playhead_step_bits
                    .store((core.playhead_step as f32).to_bits(), Ordering::Relaxed);
                if let Some(mut clock) = tel_bg.clock.try_lock() {
                    // `deadline + period`, no `Instant::now()`: ese es el instante al que de
                    // verdad corresponde este bloque (el reloj de este hilo "silencioso" marca el
                    // paso cada `period`, no en cuanto `render_block` termina de calcular).
                    *clock = core.clock_snapshot(deadline + period);
                }
                for i in 0..MIXER_TRACKS {
                    tel_bg.peaks_l[i].store(core.peaks_l[i].to_bits(), Ordering::Relaxed);
                    tel_bg.peaks_r[i].store(core.peaks_r[i].to_bits(), Ordering::Relaxed);
                }
                deadline += period;
                let now = std::time::Instant::now();
                if deadline > now {
                    std::thread::sleep(deadline - now);
                } else {
                    deadline = now;
                }
            }
        });

        Self {
            tx,
            telemetry,
            sample_rate: sr,
            _stream: None,
            running,
        }
    }

    pub fn send(&self, cmd: AudioCommand) {
        let _ = self.tx.send(cmd);
    }
}

#[cfg(test)]
pub fn render_project_to_wav(
    project: &ProjectState,
    path: &Path,
    mode: LoopMode,
) -> Result<(), String> {
    let options = crate::export::Options {
        mode,
        format: crate::export::Format::Wav16,
        sample_rate: 44100,
        stems: false,
        multichannel: false, only: 0,
        resampling_quality: crate::audio_settings::ResamplingQuality::default(),
    };
    crate::export::export(project, path, options).map(|_| ())
}

/// Resolución de un paso: dentro de cada uno el tempo se toma en su punto medio
fn build_tempo_map(project: &ProjectState) -> Option<Vec<f64>> {
    project.bpm_at(0.0)?;
    let steps = project.song_length_steps() as usize + 64;
    let mut total = 0.0;
    let mut map = Vec::with_capacity(steps + 1);
    map.push(0.0);
    for step in 0..steps {
        total += 15.0
            / project
                .bpm_at(step as f32 + 0.5)
                .unwrap_or(project.bpm)
                .max(30.0) as f64;
        map.push(total);
    }
    Some(map)
}

/// Los clips de audio se leen según la posición del cabezal: saltos, bucles y parada funcionan
/// solos. Función libre (no método: necesita escribir en un campo de `AudioCore` -el buffer de
/// entrada de la muestra actual- a la vez que lee `project`/`tempo_map`, otro campo disjunto).
fn mix_audio_clips(
    project: &ProjectState,
    tempo_map: &Option<Vec<f64>>,
    step: f64,
    bus_l: &mut [f32; MIXER_TRACKS],
    bus_r: &mut [f32; MIXER_TRACKS],
) {
    let any_solo = project.playlist_tracks.iter().any(|t| t.solo);
    let seconds_per_step = 60.0 / project.bpm.max(30.0) as f64 / 4.0;
    for clip in &project.playlist_clips {
        let ClipKind::Audio {
            sample_id,
            mixer_track,
        } = &clip.kind
        else {
            continue;
        };
        let local = step - clip.start_step as f64;
        if local < 0.0 || local >= clip.length_steps as f64 {
            continue;
        }
        let muted = project
            .playlist_tracks
            .get(clip.track_index)
            .is_some_and(|t| t.muted || (any_solo && !t.solo));
        if muted || clip.muted {
            continue;
        }
        let Some(buf) = project.samples.get(sample_id) else {
            continue;
        };
        // con tempo variable la posición va por segundos transcurridos: el tono no cambia
        let seconds = match tempo_map {
            Some(map) => {
                seconds_at(map, step) - seconds_at(map, clip.start_step as f64)
                    + clip.offset_steps as f64 * seconds_per_step
            }
            None => (local + clip.offset_steps as f64) * seconds_per_step,
        };
        let pos = seconds * buf.sample_rate as f64;
        let i = pos as usize;
        if i + 1 >= buf.left.len() {
            continue;
        }
        let frac = (pos - i as f64) as f32;
        let routed = project.playlist_tracks.get(clip.track_index).and_then(|t| t.mixer_track);
        let track = routed.unwrap_or(*mixer_track).min(MAX_INSERT);
        let mut gain = if clip.gain_db != 0.0 { 10f32.powf(clip.gain_db / 20.0) } else { 1.0 };
        if clip.fade_in > 0.0 {
            gain *= (local as f32 / clip.fade_in).min(1.0);
        }
        if clip.fade_out > 0.0 {
            gain *= ((clip.length_steps - local as f32) / clip.fade_out).clamp(0.0, 1.0);
        }
        bus_l[track] += (buf.left[i] + (buf.left[i + 1] - buf.left[i]) * frac) * gain;
        bus_r[track] += (buf.right[i] + (buf.right[i + 1] - buf.right[i]) * frac) * gain;
    }
}

fn seconds_at(map: &[f64], step: f64) -> f64 {
    let last = map.len() - 1;
    let index = (step.max(0.0) as usize).min(last - 1);
    map[index] + (map[index + 1] - map[index]) * (step - index as f64)
}

/// `plugin` ya viene resuelto (buscado en el `HashMap` de plugins antes de llamar) para que esta
/// función no necesite acceso directo al mapa: así sirve igual desde el hilo de audio en serie que,
/// más adelante, desde un hilo del pool al que no se le puede dar un `&mut HashMap` compartido.
fn apply_effect(
    instance: &mut EffectDspInstance,
    plugin: Option<&mut crate::clap_host::Processor>,
    l: f32,
    r: f32,
    fx: &crate::model::MixerEffect,
    sample_rate: f32,
) -> (f32, f32) {
    match &fx.plugin {
        Some(wanted) if fx.enabled => match plugin {
            Some(p) if p.plugin_id == wanted.id => p.process(l, r, fx),
            _ => (l, r),
        },
        _ => instance.process(l, r, fx, sample_rate),
    }
}

/// Procesa una pista del Mezclador durante un trozo entero de `chunk` muestras, a partir de lo que
/// ya haya en `scratch.input` (lo propio más lo que le llegó por envío, ya sumado antes de llamar).
/// Deja el resultado en `scratch.main`/`scratch.peak`/`scratch.active` y escribe sus propios envíos
/// salientes en `edges`: no toca nada de otra pista ni del `HashMap` de plugins, así que se puede
/// llamar desde cualquier hilo del pool, una pista a la vez (hoy todavía se llama en serie).
#[allow(clippy::too_many_arguments)]
fn process_track(
    idx: usize,
    track: &crate::model::MixerTrack,
    any_mixer_solo: bool,
    sample_rate: f32,
    user_extra: usize,
    chunk: usize,
    offset: usize,
    stem_offset: usize,
    duck_snapshot: &[[f32; MIXER_TRACKS]],
    scratch: &mut TrackScratch,
    eq: &mut crate::eq::ParamEqDsp,
    fx_list: &mut [(u64, EffectDspInstance)],
    plugin_ptrs: &std::collections::HashMap<u64, SyncPtr<crate::clap_host::Processor>>,
    master_delay: &mut crate::routing::StereoDelay,
    user_delay: &mut crate::routing::StereoDelay,
    user_delay_send: &mut crate::routing::StereoDelay,
    edges: &mut [(usize, crate::routing::StereoDelay, [[f32; 2]; 64])],
    mut stem: Option<&mut Option<(Vec<f32>, Vec<f32>)>>,
    mut analyzer: Option<(&mut Vec<f32>, &mut usize)>,
) {
    for frame_i in 0..chunk {
        let [mut l, mut r] = scratch.input[frame_i];
        if let Some((ring, pos)) = analyzer.as_mut() {
            if l == 0.0 && r == 0.0 && fx_list.is_empty() {
                ring[**pos] = 0.0;
                **pos = (**pos + 1) % ring.len();
            }
        }
        // pista sin señal ni efectos (las colas de reverb/delay necesitan seguir): nada que hacer
        if l == 0.0
            && r == 0.0
            && fx_list.is_empty()
            && !master_delay.has_pending()
            && !user_delay.has_pending()
            && !user_delay_send.has_pending()
            && track.sends.iter().all(|&(to, _)| {
                !edges
                    .iter()
                    .find(|(t, _, _)| *t == to)
                    .is_some_and(|(_, d, _)| d.has_pending())
            })
        {
            continue;
        }
        scratch.active = true;

        if track.eq_bands.iter().any(|b| !b.is_flat()) {
            (l, r) = eq.process(l, r, &track.eq_bands, sample_rate);
        }
        for (fx_idx, (_, inst)) in fx_list.iter_mut().enumerate() {
            if let Some(fx_cfg) = track.effects.get(fx_idx) {
                // Solo se busca en el mapa cuando de verdad hay un plugin que mirar: para un
                // efecto nativo (sin plugin) sería un hash de más en cada muestra.
                let plugin = if fx_cfg.enabled && fx_cfg.plugin.is_some() {
                    // SAFETY: `plugin_ptrs` sale de una única pasada por `self.plugins.iter_mut()`
                    // antes de repartir nada, así que cada puntero es exclusivo de su entrada en
                    // el mapa. En serie (como se llama hoy) nunca hay dos usos a la vez del mismo
                    // id; en el reparto real entre hilos habrá que forzar al hilo principal
                    // cualquier pista cuyo id de plugin se repita en otra del mismo lote.
                    plugin_ptrs.get(&fx_cfg.id).map(|p| unsafe { &mut *p.0 })
                } else {
                    None
                };
                (l, r) = apply_effect(inst, plugin, l, r, fx_cfg, sample_rate);
            }
        }

        if let Some((ring, pos)) = analyzer.as_mut() {
            ring[**pos] = (l + r) * 0.5;
            **pos = (**pos + 1) % ring.len();
        }

        // Stereo Width (Mid/Side) + Phase Invert
        let mid = (l + r) * 0.5;
        let side = (l - r) * 0.5 * track.stereo_width.clamp(0.0, 2.0);
        let phase = if track.invert_phase { -1.0 } else { 1.0 };
        let sl = (mid + side) * phase;
        let sr = (mid - side) * phase;

        let pan_ang = (track.pan.clamp(-1.0, 1.0) + 1.0) * 0.25 * std::f32::consts::PI;
        let gain_l = pan_ang.cos() * std::f32::consts::SQRT_2;
        let gain_r = pan_ang.sin() * std::f32::consts::SQRT_2;
        let muted = track.muted || (any_mixer_solo && !track.solo);
        let mut vol = if muted { 0.0 } else { track.volume };
        if let Some((from, amount)) = track.sidechain {
            if from != idx && from < MIXER_TRACKS {
                vol *= 1.0 - amount.clamp(0.0, 1.0) * (duck_snapshot[frame_i][from] * 2.5).min(1.0);
            }
        }

        let out_tr_l = sl * gain_l * vol;
        let out_tr_r = sr * gain_r * vol;

        scratch.peak[0] = scratch.peak[0].max(out_tr_l.abs().min(1.5));
        scratch.peak[1] = scratch.peak[1].max(out_tr_r.abs().min(1.5));

        let aligned = master_delay.process([out_tr_l, out_tr_r]);
        let user_frames = ((track.delay_ms.clamp(-1000.0, 1000.0) * 0.001 * sample_rate) as i64
            + user_extra as i64)
            .max(0) as usize;
        user_delay.set_length(user_frames);
        let aligned = user_delay.process(aligned);
        user_delay_send.set_length(user_frames);
        let send_out = user_delay_send.process([out_tr_l, out_tr_r]);
        // El destino de `aligned` (salida directa o Maestro) se decide en la pasada final, en
        // serie: aquí solo se guarda, para que esta pista no toque ningún estado compartido.
        scratch.main[frame_i] = aligned;
        if let Some(slot) = stem.as_mut() {
            let at = stem_offset + offset + frame_i;
            if slot.is_some() || out_tr_l != 0.0 || out_tr_r != 0.0 {
                let (left, right) = slot.get_or_insert_with(Default::default);
                left.resize(at + 1, 0.0);
                right.resize(at + 1, 0.0);
                left[at] = aligned[0];
                right[at] = aligned[1];
            }
        }
        // Los envíos siguen el orden topológico y nunca realimentan una pista (`edges` solo tiene
        // entradas para los destinos permitidos). Se escriben en el propio buffer de salida del
        // envío (que esta pista posee en exclusiva); la pista destino lo "tira" en su propio turno.
        for &(to, level) in &track.sends {
            if let Some((_, delay, buf)) = edges.iter_mut().find(|(t, _, _)| *t == to) {
                let aligned = delay.process(send_out);
                buf[frame_i][0] += aligned[0] * level;
                buf[frame_i][1] += aligned[1] * level;
            }
        }
    }
}

impl Drop for AudioEngineHandle {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

/// Escribe el Maestro en el par `first` y las salidas directas de pista en el suyo (si caben en el
/// dispositivo); si el par del Maestro no cabe, vuelve a 1-2.
fn write_output<T: cpal::SizedSample + cpal::FromSample<f32>>(
    data: &mut [T],
    channels: usize,
    first: usize,
    left: &[f32],
    right: &[f32],
    direct: &[[Vec<f32>; 2]],
    used: &[bool],
) {
    const MAX: usize = 64;
    let first = if first + 1 < channels { first } else { 0 };
    for (i, frame) in data.chunks_exact_mut(channels).enumerate() {
        if channels == 1 {
            frame[0] = T::from_sample((left[i] + right[i]) * 0.5);
            continue;
        }
        let mut sums = [0.0f32; MAX];
        if first + 1 < MAX {
            sums[first] = left[i];
            sums[first + 1] = right[i];
        }
        for (pair, buffers) in direct.iter().enumerate() {
            let c = pair * 2;
            if used.get(pair).copied().unwrap_or(false) && c + 1 < channels.min(MAX) {
                sums[c] += buffers[0][i];
                sums[c + 1] += buffers[1][i];
            }
        }
        for (c, slot) in frame.iter_mut().enumerate() {
            *slot = T::from_sample(if c < MAX { sums[c] } else { 0.0 });
        }
    }
}

fn output_stream<T: cpal::SizedSample + cpal::FromSample<f32>>(
    dev: &cpal::Device,
    cfg: cpal::StreamConfig,
    project: ProjectState,
    rx_cb: crossbeam_channel::Receiver<AudioCommand>,
    tel_cb: Arc<AudioTelemetry>,
    first_channel: usize,
    resampling_quality: crate::audio_settings::ResamplingQuality,
    priority_level: u8,
    safe_overloads: bool,
    smart_disable: bool,
    preview_track: usize,
    metronome_track: usize,
    reset_plugins_on_transport: bool,
    play_truncated_notes_on_transport: bool,
    multithread_generators: bool,
    multithread_mixer: bool,
) -> Result<cpal::Stream, String> {
    use cpal::traits::DeviceTrait;
    const SCRATCH: usize = 2048;
    let sr = cfg.sample_rate as f32;
    let channels = cfg.channels as usize;
    let mut core = AudioCore::new(sr, project);
    core.resampling_quality = resampling_quality;
    core.smart_disable = smart_disable;
    core.multithread_generators = multithread_generators;
    core.multithread_mixer = multithread_mixer;
    if multithread_generators || multithread_mixer {
        // 3 hilos: de sobra para los pocos plugins aislados que suele haber a la vez (generadores
        // o pistas del Mezclador), sin pasarse de hilos compitiendo por CPU con el propio hilo de
        // audio. `for_each` despierta todos los hilos del pool en cada tanda aunque haya menos
        // trabajo que hilos (ver `parallel.rs`), así que subir este número sin medirlo con tandas
        // de verdad grandes solo añade despertares de más.
        core.generator_pool = Some(crate::parallel::WorkerPool::new(3, move || {
            apply_audio_thread_priority(priority_level);
        }));
    }
    core.preview_track = preview_track;
    core.metronome_track = metronome_track;
    core.reset_plugins_on_transport = reset_plugins_on_transport;
    core.play_truncated_notes_on_transport = play_truncated_notes_on_transport;
    core.enable_direct_outputs(SCRATCH, channels);
    tel_cb.device_channels.store(channels as u32, Ordering::Relaxed);
    let mut out_l = vec![0.0f32; SCRATCH];
    let mut out_r = vec![0.0f32; SCRATCH];
    let error_telemetry = Arc::clone(&tel_cb);
    let mut priority_applied = false;
    // «Safe overloads»: si el callback va muy justo de tiempo varias veces seguidas, se baja la
    // prioridad pedida de vuelta a la normal del sistema operativo, para no congelar el resto del
    // programa mientras dura la sobrecarga; se restaura en cuanto el CPU respira de nuevo.
    let mut overload_streak: u32 = 0;
    let mut ok_streak: u32 = 0;
    let mut yielding_priority = false;
    dev.build_output_stream(
        cfg,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            tel_cb.output_callbacks.fetch_add(1, Ordering::Relaxed);
            let start_t = std::time::Instant::now();
            if !priority_applied {
                // Con prioridad 0 ("Normal") no se toca nada: `apply_audio_thread_priority(0)`
                // ahora fuerza de verdad SCHED_OTHER/nice 0 (hace falta para que «Overloads
                // seguros» pueda ceder y volver a la normalidad), y llamarlo aquí sin que nadie
                // haya subido antes la prioridad bajaría al hilo de lo que cpal o el driver le
                // hubieran dado por su cuenta, para todo el que use el ajuste por defecto.
                if priority_level > 0 {
                    tel_cb.priority_status.store(apply_audio_thread_priority(priority_level), Ordering::Relaxed);
                } else {
                    tel_cb.priority_status.store(PRIORITY_NORMAL, Ordering::Relaxed);
                }
                priority_applied = true;
            }
            while let Ok(cmd) = rx_cb.try_recv() {
                core.handle_command(cmd);
            }

            // durante la cuenta atrás el paso es virtual (anterior al inicio) y puede ser negativo
            let recording_step = (core.playhead_step - core.count_in) as f32;
            let frames = data.len() / channels.max(1);
            tel_cb.buffer_frames.store(frames as u32, Ordering::Relaxed);

            core.analyzer_track = tel_cb.analyzer_track.load(Ordering::Relaxed) as usize;
            // Scratch storage is allocated once, even when the device changes callback size.
            for chunk in data.chunks_mut(SCRATCH * channels) {
                let count = chunk.len() / channels;
                core.render_block(&mut out_l[..count], &mut out_r[..count]);
                write_output(chunk, channels, first_channel, &out_l[..count], &out_r[..count], &core.direct_out, &core.direct_used);
            }
            if let Some(token) = core.recording_marker {
                let stamp = info.timestamp();
                if let Some(delay) = stamp.playback.checked_duration_since(stamp.callback) {
                    let pdc = std::time::Duration::from_secs_f64(
                        core.latency_samples() as f64 / sr as f64,
                    );
                    if let Some(playback) = start_t.checked_add(delay + pdc) {
                        if let Some(mut marker) = tel_cb.recording_marker.try_lock() {
                            *marker = Some(RecordingMarker {
                                token,
                                step: recording_step,
                                playback,
                            });
                            core.recording_marker = None;
                        }
                    }
                }
            }
            if !core.pending_expression.is_empty() {
                if let Some(mut e) = tel_cb.expression.try_lock() {
                    if e.len() < 4096 {
                        e.append(&mut core.pending_expression);
                    } else {
                        core.pending_expression.clear();
                    }
                }
            }
            if let Some(mut a) = tel_cb.analyzer.try_lock() {
                core.copy_analyzer(&mut a);
            }

            tel_cb
                .compensation_frames
                .store(core.latency_samples() as u32, Ordering::Relaxed);
            tel_cb
                .compensation_limited
                .store(core.compensation.limited, Ordering::Relaxed);
            tel_cb
                .monitor_queue_frames
                .store(core.monitor_queue_frames().unwrap_or(0), Ordering::Relaxed);
            tel_cb
                .monitor_lost_frames
                .store(core.monitor_lost_frames().unwrap_or(0), Ordering::Relaxed);
            tel_cb.is_playing.store(core.playing || core.count_in > 0.0, Ordering::Relaxed);
            tel_cb
                .playhead_step_bits
                .store((core.playhead_step as f32).to_bits(), Ordering::Relaxed);
            if let Some(mut clock) = tel_cb.clock.try_lock() {
                // Dos buffers, no uno: `start_t` es cuando ESTE callback empezó a calcular, pero
                // con doble búfer este audio no se oye hasta que acabe el bloque que ya estaba en
                // cola (uno) más la duración de este (otro) — un solo buffer se quedaba corto.
                let buffer = std::time::Duration::from_secs_f64(frames as f64 / sr as f64);
                *clock = core.clock_snapshot(start_t + buffer * 2);
            }
            let voices = core.fm_voices.len()
                + core.synth_voices.len()
                + core.drum_voices.len()
                + core.sampler_voices.len()
                + core
                    .instruments
                    .values()
                    .map(|i| i.held_notes())
                    .sum::<usize>();
            tel_cb.active_voices.store(voices as u32, Ordering::Relaxed);

            for i in 0..MIXER_TRACKS {
                tel_cb.peaks_l[i].store(core.peaks_l[i].to_bits(), Ordering::Relaxed);
                tel_cb.peaks_r[i].store(core.peaks_r[i].to_bits(), Ordering::Relaxed);
            }
            if let Some(mut s) = tel_cb.scope.try_lock() {
                s.copy_from_slice(&core.scope_buf);
            }
            let budget_s = frames as f32 / sr;
            let pct = start_t.elapsed().as_secs_f32() / budget_s.max(f32::EPSILON) * 100.0;
            tel_cb.cpu_pct_bits.store(pct.to_bits(), Ordering::Relaxed);

            if safe_overloads && priority_level > 0 {
                if pct > 90.0 {
                    overload_streak += 1;
                    ok_streak = 0;
                } else {
                    ok_streak += 1;
                    overload_streak = 0;
                }
                if !yielding_priority && overload_streak >= 3 {
                    tel_cb.priority_status.store(apply_audio_thread_priority(0), Ordering::Relaxed);
                    tel_cb.safe_overload_active.store(true, Ordering::Relaxed);
                    yielding_priority = true;
                } else if yielding_priority && ok_streak >= 30 {
                    tel_cb.priority_status.store(apply_audio_thread_priority(priority_level), Ordering::Relaxed);
                    tel_cb.safe_overload_active.store(false, Ordering::Relaxed);
                    yielding_priority = false;
                }
            }
        },
        move |err| {
            if err.kind() == cpal::ErrorKind::Xrun {
                error_telemetry.xruns.fetch_add(1, Ordering::Relaxed);
            } else {
                error_telemetry
                    .stream_errors
                    .fetch_add(1, Ordering::Relaxed);
            }
        },
        None,
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod output_tests {
    use super::*;

    /// «Overloads seguros» debe devolver de verdad el hilo a prioridad normal al ceder, no solo
    /// dejar de pedir más: si esto no revierte, el hilo se queda con el nice bajo (más prioridad)
    /// para siempre aunque el diálogo diga que está "cediendo".
    #[cfg(unix)]
    #[test]
    fn apply_audio_thread_priority_zero_actually_restores_nice() {
        let set_ok = unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, -10) == 0 };
        if !set_ok {
            eprintln!("SALTADO: este entorno no deja bajar el nice propio (RLIMIT_NICE)");
            return;
        }
        apply_audio_thread_priority(0);
        let after = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
        assert_eq!(after, 0, "ceder prioridad debe devolver el nice a 0");
    }

    #[test]
    fn pcm_output_preserves_stereo_and_silences_extra_channels() {
        let mut output = [1i16; 8];
        write_output(&mut output, 4, 0, &[0.5, -0.5], &[-0.25, 0.25], &[], &[]);
        assert_eq!(output, [16384, -8192, 0, 0, -16384, 8192, 0, 0]);
    }

    #[test]
    fn output_pair_selects_channels_and_falls_back_when_the_device_is_too_small() {
        let mut output = [1.0f32; 8];
        write_output(&mut output, 4, 2, &[0.5, -0.5], &[-0.25, 0.25], &[], &[]);
        assert_eq!(output, [0.0, 0.0, 0.5, -0.25, 0.0, 0.0, -0.5, 0.25]);
        let mut small = [1.0f32; 4];
        write_output(&mut small, 2, 2, &[0.5, -0.5], &[-0.25, 0.25], &[], &[]);
        assert_eq!(small, [0.5, -0.25, -0.5, 0.25], "sin canales suficientes vuelve a 1-2");
    }

    #[test]
    fn direct_track_outputs_go_to_their_own_channels_and_are_ignored_when_they_do_not_fit() {
        let direct = vec![
            [vec![0.0; 1], vec![0.0; 1]],
            [vec![0.5; 1], vec![-0.5; 1]],
        ];
        let mut four = [9.0f32; 4];
        write_output(&mut four, 4, 0, &[0.1], &[0.2], &direct, &[false, true]);
        assert_eq!(four, [0.1, 0.2, 0.5, -0.5]);
        let mut two = [9.0f32; 2];
        write_output(&mut two, 2, 0, &[0.1], &[0.2], &direct, &[false, true]);
        assert_eq!(two, [0.1, 0.2], "un dispositivo estéreo no tiene el par 3-4");
        // el Maestro y una pista directa pueden compartir par: se suman
        let mut shared = [9.0f32; 4];
        write_output(&mut shared, 4, 2, &[0.1], &[0.2], &direct, &[false, true]);
        assert_eq!(shared, [0.0, 0.0, 0.6, -0.3]);
    }

    #[test]
    fn mono_output_averages_channels_and_unsigned_silence_is_centered() {
        let mut mono = [0.0f32; 2];
        write_output(&mut mono, 1, 0, &[1.0, -0.5], &[-1.0, 1.0], &[], &[]);
        assert_eq!(mono, [0.0, 0.25]);
        let mut unsigned = [0u16; 4];
        write_output(&mut unsigned, 4, 0, &[0.0], &[0.0], &[], &[]);
        assert_eq!(unsigned, [32768; 4]);
    }
}

/// `ClockSnapshot`/`clock_*`: lo que `MasterSyncSender` (src/midi_sync.rs) necesita de `AudioCore`.
/// Aquí se prueba la parte "motor" (qué publica); la parte "decisión" (qué manda y cuándo, a
/// partir de esa foto) se prueba a su vez en `midi_sync.rs`, sin necesitar un `AudioCore` de
/// verdad. Sin estas dos capas por separado, unas pruebas de `advance` correctas podrían esconder
/// un cableado real equivocado (una `AudioCore` que publicara los campos que no tocan).
#[cfg(test)]
mod clock_tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn count_in_never_reports_running() {
        let mut p = ProjectState::new_empty();
        p.bpm = 120.0;
        let mut core = AudioCore::new(44100.0, p);
        core.handle_command(AudioCommand::CountIn(8.0));
        let (mut l, mut r) = ([0.0f32; 128], [0.0f32; 128]);
        core.render_block(&mut l, &mut r);
        assert!(core.count_in > 0.0, "la cuenta atrás no debería haber terminado ya con tan pocos frames");
        assert!(!core.playing);
        assert!(!core.clock_snapshot(Instant::now()).running);
    }

    #[test]
    fn loop_wrap_keeps_clock_steps_monotonic() {
        let mut p = ProjectState::new_empty();
        p.bpm = 300.0; // alto a propósito: cruza el bucle de 16 pasos muchas veces en pocos bloques
        let mut core = AudioCore::new(44100.0, p);
        core.handle_command(AudioCommand::Play);
        let (mut l, mut r) = ([0.0f32; 256], [0.0f32; 256]);
        let mut last_steps = 0.0;
        for _ in 0..200 {
            core.render_block(&mut l, &mut r);
            assert!(
                core.clock_steps >= last_steps,
                "clock_steps no debe retroceder nunca, tampoco al volver al principio del bucle"
            );
            last_steps = core.clock_steps;
        }
        assert!(
            last_steps > 16.0,
            "en 200 bloques debe haber acumulado más pasos que un solo bucle de 16, luego ha envuelto al menos una vez"
        );
    }

    #[test]
    fn play_and_seek_each_bump_the_clock_epoch() {
        let p = ProjectState::new_empty();
        let mut core = AudioCore::new(44100.0, p);
        let epoch0 = core.clock_epoch;
        core.handle_command(AudioCommand::Play);
        let (mut l, mut r) = ([0.0f32; 64], [0.0f32; 64]);
        core.render_block(&mut l, &mut r);
        let epoch1 = core.clock_epoch;
        assert_ne!(epoch0, epoch1, "Play debe iniciar una tanda nueva");
        core.handle_command(AudioCommand::SeekStep(4.0));
        core.render_block(&mut l, &mut r);
        let epoch2 = core.clock_epoch;
        assert_ne!(epoch1, epoch2, "un seek durante la reproducción también debe iniciar una tanda nueva");
    }

    #[test]
    fn play_before_loop_start_reports_loop_start_as_origin() {
        let mut p = ProjectState::new_empty();
        p.loop_mode = LoopMode::Song;
        p.song_loop_start = Some(8.0);
        p.song_loop_end = Some(24.0);
        let mut core = AudioCore::new(44100.0, p);
        core.playhead_step = 0.0; // antes del inicio del bucle
        core.handle_command(AudioCommand::Play);
        let (mut l, mut r) = ([0.0f32; 64], [0.0f32; 64]);
        core.render_block(&mut l, &mut r);
        assert_eq!(core.clock_origin, 8.0);
    }
}

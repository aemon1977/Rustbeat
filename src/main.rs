//! Rustbeat — estación de trabajo de audio digital.
//! Copyright (c) 2026 Enrique Lozano. Licencia MIT (ver LICENSE): reutilizar, modificar y
//! redistribuir está permitido, pero conservando este aviso de autoría — no quitarlo ni
//! apropiarse del código como propio.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod audio;
mod audio_settings;
mod clap_gui;
mod clap_host;
mod clap_instrument;
mod dsp;
mod edit;
mod effects;
mod eq;
mod export;
mod files;
mod focus;
mod guard;
mod remote;
mod xerr;
mod flp;
mod flp_export;
mod fm;
mod formats;
mod history;
mod input;
mod latency;
mod license;
mod instrument;
mod midi_control;
mod midi_sync;
mod parallel;
mod model;
mod monitor;
mod native_params;
mod pitch;
mod routing;
#[cfg(test)]
mod tests_features;
#[cfg(test)]
mod tests_midi;
mod ui;
mod updater;
mod vst3_fx;
mod vst3_gui;
mod wav;
#[cfg(target_os = "windows")]
mod win_gui;
#[cfg(target_os = "macos")]
mod mac_gui;

#[cfg(test)]
use audio::render_project_to_wav;
use crate::ui::winbar::WinBarExt;
use audio::{AudioCommand, AudioEngineHandle};
use eframe::egui;
use model::{LoopMode, ProjectState};
use std::collections::HashMap;
use ui::browser::draw_browser;
use ui::channel_rack::{GraphMode, draw_channel_rack};
use ui::mixer::draw_mixer;
use ui::piano_roll::{PianoRollUiState, draw_piano_roll};
use ui::playlist::{PlaylistUiState, draw_playlist};
use ui::plugin_window::draw_plugin_window;
use ui::theme::{BG_DESKTOP, apply_fl_theme};
use ui::toolbar::{ToolbarAction, WindowVisibility, draw_toolbar, handle_global_shortcuts};

/// Transporte pedido por el reloj MIDI externo, diferido por `external_sync_offset_ms`.
#[derive(Clone, Copy)]
enum ExternalSyncAction {
    /// 0xFA: desde el principio.
    Start,
    /// 0xFB: seguir donde estaba.
    Continue,
    /// 0xFC.
    Stop,
}

struct FlRustStudioApp {
    project: ProjectState,
    audio: AudioEngineHandle,
    audio_settings: Option<audio_settings::Dialog>,
    windows: WindowVisibility,
    browser_search: String,
    graph_mode: GraphMode,
    piano_roll_state: PianoRollUiState,
    playlist_state: PlaylistUiState,
    expanded_fx_id: Option<u64>,
    typing_piano: bool,
    recording: bool,
    held_piano_keys: HashMap<i32, f32>,
    history: history::History,
    /// Hay actividad pendiente de convertir en paso de deshacer
    check_changes: bool,
    last_wheel: Option<std::time::Instant>,
    /// Acción que espera respuesta al aviso de cambios sin guardar
    confirm: Option<Pending>,
    /// Acción ya confirmada (o pedida desde otra ventana)
    approved: Option<ToolbarAction>,
    queued: Option<ToolbarAction>,
    allow_close: bool,
    dropped_project: Option<std::path::PathBuf>,
    session: u64,
    export_dialog: Option<export::Options>,
    /// Último .flp importado al que le faltan audios
    flp_missing: Option<std::path::PathBuf>,
    /// Aviso que el usuario debe cerrar
    notice: Option<String>,
    plugins: clap_host::Rack,
    export_job: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    freeze_job: Option<std::sync::mpsc::Receiver<Result<edit::Frozen, String>>>,
    autosave_count: u32,
    last_autosaved: Option<ProjectState>,
    hint: String,
    tap_times: Vec<std::time::Instant>,
    reset_window_layout: bool,
    last_workspace_size: Option<egui::Vec2>,
    theme_applied: bool,
    midi: input::MidiHub,
    held_midi: HashMap<i32, (f32, f32, String, i32)>,
    /// Por nota MIDI sujeta: paso del cabezal al pulsarla y cambios de bend recibidos (paso, semitonos)
    /// Clave: tecla física (`n.note`). El tono que suena de verdad (`sounding_note`, el tercer
    /// campo) puede ser otro — en "Omni Preview" siempre es Do4/60 sea cual sea la tecla física
    /// pulsada (ver más abajo) — y es con el que llegan etiquetados los bends del motor de audio.
    /// Límite conocido: con dos teclas de "Omni Preview" sujetas a la vez (dos canales distintos,
    /// mismo Do4/60), un bend no puede distinguir a cuál de las dos pertenece y se graba en ambas;
    /// el motor de audio (`AudioCore::apply_member_bend`) tampoco distingue la tecla física ahí, así
    /// que no hay más información que aprovechar sin rehacer esa ruta.
    held_bend: HashMap<i32, (f32, [Vec<(f32, f32)>; 3], i32)>,
    recorder: Option<AudioTake>,
    monitor_input: Option<input::Recorder>,
    monitor_feed: Option<monitor::MonitorSend>,
    monitor_failed: bool,
    /// «Escuchar lo que grabo» de la configuración de audio, y si ya se avisó al motor
    monitor_all: bool,
    monitor_all_sent: Option<bool>,
    midi_learn: Option<model::AutoTarget>,
    midi_links_open: bool,
    /// Candidato detectado mientras se "aprende" un vínculo con «Auto aceptar controlador»
    /// desactivado: en vez de vincularlo en cuanto llega, espera a que el usuario lo confirme.
    midi_learn_candidate: Option<(u8, midi_control::MidiSource, f32)>,
    /// Objetivos cuyo control físico ya alcanzó el valor actual del parámetro, con «Pickup»
    /// activado (hasta entonces, moverlo no hace nada: evita el salto brusco al coger un fader
    /// que no está donde quedó el parámetro). Guarda, por objetivo, el último valor normalizado
    /// escrito: en cuanto el valor leído deja de coincidir con ese (automatización, otro control,
    /// un proyecto nuevo), `apply_binding_with_pickup` lo rearma solo sin más que hacer aquí.
    pickup_caught_up: Vec<(model::AutoTarget, f32)>,
    /// Copia en memoria de `audio_settings::Settings::load().midi`, para no leer el disco cada
    /// frame: el diálogo la actualiza aquí cuando cambia algo (`Dialog::take_midi_changed`).
    live_midi: audio_settings::MidiSettings,
    external_sync_last_tick: Option<std::time::Instant>,
    /// Media móvil del intervalo entre ticks de reloj MIDI externo (segundos), para estimar BPM.
    external_sync_interval_ema: Option<f32>,
    /// Último `external_sync_device` visto, para notar cuando cambia de un dispositivo a otro (no
    /// solo cuando se apaga del todo) y no arrastrar su estado ni tiques suyos ya en cola.
    external_sync_source: Option<String>,
    /// Transporte diferido por el desfase de "Sincronización externa" (ver `ExternalSyncAction`).
    external_sync_pending: Vec<(std::time::Instant, ExternalSyncAction)>,
    /// Para el "Estado" de la pestaña MIDI.
    external_sync_status: String,
    /// Hilo que manda reloj/transporte MIDI al dispositivo de salida elegido, mientras
    /// "Enviar master sync" esté activado. Se recrea cuando cambia el dispositivo o el ajuste.
    master_sync: Option<midi_sync::MasterSyncSender>,
    project_info_open: bool,
    guide_open: bool,
    about_open: bool,
    license_open: bool,
    license_input: String,
    license_message: String,
    midi_automation: midi_control::AutomationRecorder,
    cc_decoder: midi_control::ControlDecoder,
    param_decoder: midi_control::ParamDecoder,
    was_playing: bool,
    /// «Cierre automático»: si el dispositivo de audio está soltado ahora mismo porque la ventana
    /// perdió el foco (para que otro programa pueda usarlo mientras tanto); se reabre al recuperarlo.
    audio_released_for_focus: bool,
    /// Cabezal de reproducción en el momento de soltar el audio por «cierre automático»: como
    /// `restart_audio` siempre arranca el motor nuevo con el cabezal a 0, hay que guardarlo aquí
    /// y reenviarlo al recuperar el foco, o un pausado/buscado a mitad de canción se pierde.
    auto_close_resume_step: Option<f32>,
    /// Desde cuándo el foco real está fuera de Rustbeat sin interrupción (ver `handle_auto_close`
    /// / `FOCUS_RELEASE_DEBOUNCE`): se reinicia a `None` en cuanto vuelve a ser nuestro.
    unfocused_since: Option<std::time::Instant>,
    /// Copia en memoria de `Settings::auto_close`, refrescada en cada `restart_audio()`: evita
    /// leer el fichero de preferencias en cada fotograma solo para mirar un booleano.
    auto_close_enabled: bool,
    /// (EQ abierto, nodo que se está arrastrando)
    eq_window: (Option<u64>, Option<usize>),
    last_expanded_fx: Option<u64>,
    project_path: Option<std::path::PathBuf>,
    recent: Vec<std::path::PathBuf>,
    autosaves: Vec<(std::path::PathBuf, std::time::SystemTime)>,
    sound_folders: Vec<std::path::PathBuf>,
    last_autosave: std::time::Instant,
}

struct AudioTake {
    /// `None` cuando esta toma usa el flujo persistente de `self.monitor_input` en vez de abrir
    /// uno propio (ver `asio_shared_input`): en ese caso sus muestras se sacan con
    /// `Recorder::end_take` en vez de con `Recorder::finish_tracks`, que cerraría el flujo.
    recorder: Option<input::Recorder>,
    routes: Vec<input::RecordingRoute>,
    offset_ms: f32,
    alignment_token: Option<u64>,
    start_step: f32,
    /// Pasos de cuenta atrás: la toma empieza ese tiempo antes y se recorta al inicio elegido
    count_in_steps: f32,
    began: std::time::Instant,
}

/// Segundos (con signo) que hay que desplazar `marker.step` para que la toma quede alineada con
/// el instante real en que el dispositivo de entrada capturó su primera muestra, en vez de con
/// cuándo el hilo de la interfaz se enteró de ello. No cambiar esta cuenta sin pasar sus pruebas:
/// es la alineación real con el dispositivo que no hay que romper.
fn alignment_delta_seconds(capture: std::time::Instant, playback: std::time::Instant) -> f32 {
    if capture >= playback {
        capture.duration_since(playback).as_secs_f32()
    } else {
        -playback.duration_since(capture).as_secs_f32()
    }
}

/// Cuánto tiempo seguido fuera de Rustbeat hace falta antes de soltar el audio por «cierre
/// automático» (ver `FlRustStudioApp::handle_auto_close`): abrir el editor de un propio plugin, o
/// un cambio de foco pasajero entre ventanas, también hace que la principal pierda el foco un
/// instante y no debe disparar nada.
const FOCUS_RELEASE_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(500);

/// Bajo ASIO, un único flujo de entrada (guardado en `FlRustStudioApp::monitor_input`, pese al
/// nombre) sirve tanto para «Escuchar lo que grabo» como para todas las tomas de grabación de la
/// sesión, y se queda abierto sin cerrarse entre una cosa y otra. El motivo: ASIO solo admite una
/// sesión de búferes por proceso (`ASIOCreateBuffers` los crea TODOS —entrada y salida— de golpe,
/// y destruye los anteriores); cerrar la entrada y volver a abrirla mientras la salida ya está
/// sonando obliga al driver a recrearlos todos de una vez, y eso deja inválidos los que la salida
/// ya estaba usando — exactamente el motivo por el que, con ASIO, el clic de cuenta atrás dejaba
/// de sonar y la toma se cortaba sola al pulsar Grabar.
///
/// Bajo WASAPI (o en Linux/macOS, donde `cpal` no tiene este límite) cada toma sigue abriendo y
/// cerrando su propio flujo, como siempre: ahí no hace falta nada de esto, y cerrar la entrada
/// cuando no hace falta libera el micrófono para otras aplicaciones.
fn asio_shared_input() -> bool {
    cfg!(all(windows, feature = "asio")) && audio_settings::Settings::load().use_asio
}

/// Diagnóstico de línea de comandos (`rustbeat --asio-probe`), sin ventana: reproduce la secuencia
/// sospechosa (salida ya sonando, luego se abre la entrada) fuera de la GUI, para comprobar si abrir
/// la entrada mientras la salida ya está en marcha la mata bajo ASIO real. Escribe en stdout y en
/// `asio_probe.log` junto al binario.
/// Abre una salida cpal cruda (sin pasar por el motor de Rustbeat), escribiendo silencio, con un
/// contador de cuántas veces entra y cuántas veces termina el callback — para saber si el driver
/// deja de llamarlo (entradas = salidas, estancado) o si se queda bloqueado dentro (entradas =
/// salidas + 1).
type ProbeErrors = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

fn raw_output_probe(sine: bool) -> Result<(cpal::Stream, std::sync::Arc<std::sync::atomic::AtomicU64>, std::sync::Arc<std::sync::atomic::AtomicU64>, ProbeErrors), String> {
    use cpal::traits::{DeviceTrait, StreamTrait};
    let entries = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let exits = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let errors: ProbeErrors = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let settings = audio_settings::Settings::load();
    let device = if let Some(name) = &settings.output_device {
        audio_settings::find_device(false, name, &settings)
    } else {
        None
    }
    .ok_or("sin dispositivo de salida configurado")?;
    let cfg = audio_settings::output_config(&device, &settings)?;
    if cfg.sample_format() != cpal::SampleFormat::F32 {
        return Err(format!("sonda cruda solo admite F32, el dispositivo pidió {:?}", cfg.sample_format()));
    }
    let channels = cfg.channels() as usize;
    let sample_rate = cfg.sample_rate() as f32;
    let (e1, e2) = (entries.clone(), exits.clone());
    let errors_cb = errors.clone();
    // Fase del tono (en muestras, no en frames): si hay tono, se genera un seno de 440Hz a
    // volumen bajo (0.05) para poder reconocerlo sin ambigüedad en la captura por loopback;
    // si no, silencio puro — para ver si el "ruido" aparece incluso sin nada que reproducir.
    let mut phase: f32 = 0.0;
    let stream = device
        .build_output_stream(
            cfg.into(),
            move |data: &mut [f32], _| {
                e1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if sine {
                    for frame in data.chunks_mut(channels) {
                        let s = (phase * 440.0 * std::f32::consts::TAU / sample_rate).sin() * 0.05;
                        phase += 1.0;
                        for ch in frame.iter_mut() {
                            *ch = s;
                        }
                    }
                } else {
                    data.fill(0.0);
                }
                e2.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            },
            // No solo `eprintln!`: en una sesión SSH sin terminal real el búfer de stderr puede no
            // llegar a volcarse nunca. Aquí queda en una lista que la sonda imprime a mano.
            move |err| errors_cb.lock().unwrap().push(err.to_string()),
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, entries, exits, errors))
}

/// Captura, por loopback WASAPI, lo que de verdad sale por el dispositivo de salida por
/// defecto del sistema NO tiene por qué ser el mismo que usa FL Studio ASIO por debajo (su
/// panel de control elige el dispositivo físico real, y `audio_settings` solo guarda el
/// nombre del driver ASIO, "FL Studio ASIO", nunca el dispositivo físico): abre loopback en
/// TODOS los dispositivos de salida WASAPI a la vez y deja que el pico de cada uno diga cuál
/// es el que de verdad está recibiendo el audio.
#[cfg(windows)]
fn wasapi_loopback_probe(line: &mut dyn FnMut(&str), seconds: u64) -> Vec<(String, Vec<f32>)> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    let host = match cpal::host_from_id(cpal::HostId::Wasapi) {
        Ok(h) => h,
        Err(e) => {
            line(&format!("[loopback] ERROR al abrir el host WASAPI: {e}"));
            return Vec::new();
        }
    };
    let devices = match host.output_devices() {
        Ok(d) => d,
        Err(e) => {
            line(&format!("[loopback] ERROR al listar dispositivos: {e}"));
            return Vec::new();
        }
    };

    let mut captures: Vec<(String, Arc<Mutex<Vec<f32>>>, cpal::Stream)> = Vec::new();
    for device in devices {
        let name = device.description().map(|d| d.name().to_string()).unwrap_or_default();
        let config = match device.default_output_config() {
            Ok(c) => c,
            Err(e) => {
                line(&format!("[loopback] {name}: ERROR al pedir la configuración: {e}"));
                continue;
            }
        };
        if config.sample_format() != cpal::SampleFormat::F32 {
            line(&format!("[loopback] {name}: formato {:?} no soportado por esta sonda (solo F32)", config.sample_format()));
            continue;
        }
        let samples: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
        let samples_cb = samples.clone();
        let stream = match device.build_input_stream(
            config.into(),
            move |data: &[f32], _| {
                samples_cb.lock().unwrap().extend_from_slice(data);
            },
            |err| eprintln!("[loopback] error de callback: {err}"),
            None,
        ) {
            Ok(s) => s,
            Err(e) => {
                line(&format!("[loopback] {name}: ERROR al abrir la captura: {e}"));
                continue;
            }
        };
        if let Err(e) = stream.play() {
            line(&format!("[loopback] {name}: ERROR al arrancar la captura: {e}"));
            continue;
        }
        line(&format!("[loopback] capturando: {name}"));
        captures.push((name, samples, stream));
    }

    std::thread::sleep(Duration::from_secs(seconds));

    let mut results = Vec::new();
    for (name, samples, stream) in captures {
        drop(stream);
        let v = samples.lock().unwrap().clone();
        line(&format!("[loopback] {name}: capturadas {} muestras", v.len()));
        results.push((name, v));
    }
    results
}

/// Pico, RMS y el mayor hueco de silencio seguido (para detectar si la mitad de los búferes
/// está saliendo en blanco, lo que explicaría un pitido/zumbido periódico).
fn analyze_samples(line: &mut dyn FnMut(&str), label: &str, samples: &[f32]) {
    if samples.is_empty() {
        line(&format!("[{label}] sin muestras capturadas"));
        return;
    }
    let peak = samples.iter().fold(0f32, |m, v| m.max(v.abs()));
    let rms = (samples.iter().map(|v| v * v).sum::<f32>() / samples.len() as f32).sqrt();
    let threshold = 0.002f32;
    let (mut max_run, mut cur_run) = (0usize, 0usize);
    for &v in samples {
        if v.abs() < threshold {
            cur_run += 1;
            max_run = max_run.max(cur_run);
        } else {
            cur_run = 0;
        }
    }
    line(&format!(
        "[{label}] muestras={} pico={:.5} rms={:.5} hueco_de_silencio_mas_largo={} muestras",
        samples.len(),
        peak,
        rms,
        max_run
    ));
}

/// Vuelca una toma capturada a un WAV junto al ejecutable, para poder bajarla y analizar la
/// forma de onda real (periodicidad, en qué instante exacto cae a silencio, etc.) en vez de
/// fiarse solo del pico/RMS global.
fn dump_captured_wav(line: &mut dyn FnMut(&str), label: &str, interleaved: &[f32], channels: usize, sample_rate: u32) {
    if channels == 0 || interleaved.is_empty() {
        line(&format!("[{label}] sin muestras que volcar a WAV"));
        return;
    }
    let mut per_channel: Vec<Vec<f32>> = vec![Vec::with_capacity(interleaved.len() / channels); channels];
    for frame in interleaved.chunks(channels) {
        for (ch, &s) in frame.iter().enumerate() {
            per_channel[ch].push(s);
        }
    }
    let refs: Vec<&[f32]> = per_channel.iter().map(|v| v.as_slice()).collect();
    let path = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(format!("asio_probe_{label}.wav"))))
        .unwrap_or_else(|| format!("asio_probe_{label}.wav").into());
    match wav::write_wav_channels(&path, sample_rate, &refs, wav::Depth::Float32) {
        Ok(()) => line(&format!("[{label}] WAV escrito en {}", path.display())),
        Err(e) => line(&format!("[{label}] ERROR al escribir el WAV: {e}")),
    }
}

/// Prueba directamente con `asio-sys`, sin pasar por `cpal`: registra el callback de eventos del
/// driver (`add_event_callback`) ANTES de arrancar, para ver si el driver manda un
/// `kAsioResetRequest`/`kAsioResyncRequest` justo al empezar — cpal ignora esos mensajes a
/// propósito mientras el flujo está "Starting" (algunos drivers USB los mandan de forma espuria),
/// así que si FL Studio ASIO manda uno de verdad y espera a que el host reinicie, nunca llegaríamos
/// a verlo por el callback de error de cpal.
/// Abre ENTRADA además de salida por asio-sys directo (sin pasar por cpal, sin nuestro parche
/// del guard de `buffer_index`), y vuelca en crudo los primeros bytes del canal 0 de entrada tal
/// como los entrega el driver, junto con `input_data_type()`. Con esto se responde de forma
/// directa: ¿el driver ya entrega basura en ese formato (entonces no hay nada que arreglar en
/// Rustbeat/cpal, hay que usar WASAPI en esta máquina), o llegan números con pinta de señal
/// normal en el tipo real que declara el driver pero cpal los está interpretando con el tipo
/// equivocado (entonces el fallo es nuestro, en el cpal vendorizado)?
#[cfg(all(windows, feature = "asio"))]
fn raw_asio_input_dump(line: &mut dyn FnMut(&str)) {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    let asio = asio_sys::Asio::new();
    let driver = match asio.load_driver("FL Studio ASIO") {
        Ok(d) => d,
        Err(e) => {
            line(&format!("[D] ERROR al cargar el driver: {e}"));
            return;
        }
    };
    let input_type = driver.input_data_type();
    line(&format!("[D] input_data_type() = {input_type:?}"));
    let output_type = driver.output_data_type();
    line(&format!("[D] output_data_type() = {output_type:?}"));

    let channels = match driver.channels() {
        Ok(c) => c,
        Err(e) => {
            line(&format!("[D] ERROR al pedir canales: {e}"));
            return;
        }
    };
    line(&format!("[D] canales: entradas={}, salidas={}", channels.ins, channels.outs));

    let count = Arc::new(AtomicU64::new(0));
    let count_cb = count.clone();
    let dumped = Arc::new(Mutex::new(false));
    let dumped_cb = dumped.clone();
    let streams_for_cb = driver.streams();
    let lines_for_cb: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let lines_cb = lines_for_cb.clone();
    driver.add_callback(move |info| {
        let n = count_cb.fetch_add(1, Ordering::Relaxed);
        // Esperar unas cuantas vueltas a que el flujo se asiente antes de volcar.
        if n == 20 {
            let mut already = dumped_cb.lock().unwrap();
            if !*already {
                *already = true;
                if let Ok(streams) = streams_for_cb.lock() {
                    if let Some(input) = &streams.input {
                        if let Some(buf_info) = input.buffer_infos.iter().find(|b| b.is_input != 0 && b.channel_num == 0) {
                            let ptr = buf_info.buffers[info.buffer_index as usize] as *const u8;
                            let byte_len = (input.buffer_size as usize) * 4; // 4 bytes por palabra, sea cual sea el tipo
                            let bytes = unsafe { std::slice::from_raw_parts(ptr, byte_len.min(32 * 4)) };
                            let mut out = lines_cb.lock().unwrap();
                            out.push(format!(
                                "[D] buffer_index={} primeras 32 palabras (hex u32 LE): {}",
                                info.buffer_index,
                                bytes
                                    .chunks_exact(4)
                                    .map(|w| format!("{:08X}", u32::from_le_bytes([w[0], w[1], w[2], w[3]])))
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            ));
                            out.push(format!(
                                "[D] mismas palabras interpretadas como f32 LE: {}",
                                bytes
                                    .chunks_exact(4)
                                    .map(|w| format!("{:.5}", f32::from_le_bytes([w[0], w[1], w[2], w[3]])))
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            ));
                            out.push(format!(
                                "[D] mismas palabras interpretadas como i32 LE normalizado: {}",
                                bytes
                                    .chunks_exact(4)
                                    .map(|w| format!("{:.5}", i32::from_le_bytes([w[0], w[1], w[2], w[3]]) as f64 / i32::MAX as f64))
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            ));
                        } else {
                            lines_cb.lock().unwrap().push("[D] no se encontró el canal 0 de entrada en buffer_infos".into());
                        }
                    } else {
                        lines_cb.lock().unwrap().push("[D] streams.input es None en el callback".into());
                    }
                }
            }
        }
    });

    let out_streams = driver.streams();
    match driver.prepare_output_stream(None, 2.min(channels.outs.max(0) as usize).max(1), None) {
        Ok(new_streams) => {
            if let Ok(mut s) = out_streams.lock() {
                *s = new_streams;
            }
        }
        Err(e) => {
            line(&format!("[D] ERROR al preparar la salida: {e}"));
            return;
        }
    }
    let existing_output = out_streams.lock().ok().and_then(|mut s| s.output.take());
    match driver.prepare_input_stream(existing_output, 2.min(channels.ins.max(0) as usize).max(1), None) {
        Ok(new_streams) => {
            if let Ok(mut s) = out_streams.lock() {
                *s = new_streams;
            }
        }
        Err(e) => {
            line(&format!("[D] ERROR al preparar la entrada: {e}"));
            return;
        }
    }
    if let Err(e) = driver.start() {
        line(&format!("[D] ERROR al arrancar: {e}"));
        return;
    }
    line("[D] arrancado, esperando el volcado...");
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(300));
        if *dumped.lock().unwrap() {
            break;
        }
    }
    for l in lines_for_cb.lock().unwrap().drain(..) {
        line(&l);
    }
    line(&format!("[D] callbacks totales vistos: {}", count.load(Ordering::Relaxed)));
}

#[cfg(all(windows, feature = "asio"))]
fn raw_asio_probe(line: &mut dyn FnMut(&str)) {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    let asio = asio_sys::Asio::new();
    let driver = match asio.load_driver("FL Studio ASIO") {
        Ok(d) => d,
        Err(e) => {
            line(&format!("[asio-sys] ERROR al cargar el driver: {e}"));
            return;
        }
    };
    let events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let events_cb = events.clone();
    driver.add_event_callback(move |event| {
        events_cb.lock().unwrap().push(format!("{event:?}"));
        true
    });
    let count = Arc::new(AtomicU64::new(0));
    let count_cb = count.clone();
    // PARCHE DIAGNÓSTICO: cpal (stream.rs:554-566) descarta cualquier llamada cuyo
    // `buffer_index` coincida con el de la anterior, para tolerar drivers que repiten el mismo
    // índice varias veces por ciclo. Si FL Studio ASIO nunca cambia de índice, esa protección
    // bloquearía todo menos la primera llamada para siempre — exactamente nuestro síntoma.
    // Guardamos los primeros valores vistos para comprobarlo directamente.
    // PARCHE DIAGNÓSTICO 2: tras el parche de cpal, el usuario oye un ruido tipo "grillo"
    // constante. Hipótesis: el driver SÍ llama al callback más de una vez por ciclo real de
    // hardware (justo lo que el guard original de cpal intentaba tolerar), siempre con
    // buffer_index=0; al quitar la protección, cada llamada "redundante" ahora también
    // renderiza y escribe audio nuevo sobre el mismo búfer, pisando lo que la llamada anterior
    // del mismo ciclo acababa de escribir. Para comprobarlo sin ambigüedad: si son llamadas
    // realmente redundantes dentro del mismo ciclo, su system_time (reloj real del propio
    // driver/SO) debe quedar prácticamente pegado (un hueco casi 0 ms); si son ciclos nuevos de
    // verdad, el hueco debe ser aprox. constante (tamaño de búfer / frecuencia de muestreo).
    let timings: Arc<Mutex<Vec<(i32, u64)>>> = Arc::new(Mutex::new(Vec::new()));
    let timings_cb = timings.clone();
    driver.add_callback(move |info| {
        count_cb.fetch_add(1, Ordering::Relaxed);
        let mut v = timings_cb.lock().unwrap();
        if v.len() < 20 {
            v.push((info.buffer_index, info.system_time));
        }
    });
    let channels = match driver.channels() {
        Ok(c) => c,
        Err(e) => {
            line(&format!("[asio-sys] ERROR al pedir canales: {e}"));
            return;
        }
    };
    line(&format!("[asio-sys] canales: entradas={}, salidas={}", channels.ins, channels.outs));
    if let Err(e) = driver.prepare_output_stream(None, 2.min(channels.outs.max(0) as usize).max(1), None) {
        line(&format!("[asio-sys] ERROR al preparar el flujo de salida: {e}"));
        return;
    }
    if let Err(e) = driver.start() {
        line(&format!("[asio-sys] ERROR al arrancar: {e}"));
        return;
    }
    line("[asio-sys] arrancado, observando 5s...");
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(500));
        line(&format!("[asio-sys] callbacks={}", count.load(Ordering::Relaxed)));
        for e in events.lock().unwrap().drain(..) {
            line(&format!("[asio-sys] EVENTO: {e}"));
        }
    }
    let captured = timings.lock().unwrap();
    line(&format!("[asio-sys] primeros buffer_index vistos: {:?}", captured.iter().map(|(i, _)| *i).collect::<Vec<_>>()));
    let mut deltas_ms = Vec::new();
    for w in captured.windows(2) {
        let delta_ns = w[1].1.saturating_sub(w[0].1);
        deltas_ms.push(format!("{:.2}", delta_ns as f64 / 1_000_000.0));
    }
    line(&format!("[asio-sys] huecos entre callbacks (ms): {:?}", deltas_ms));
}

/// Lee los contadores crudos del callback real del driver (ver `RAW_CALLBACK_ENTRIES`/`_EXITS` en
/// el `asio-sys` vendorizado) — cuentan TODO lo que el driver dispara, sin que `cpal` ni nada de
/// Rustbeat pueda filtrarlo. En plataformas sin `asio-sys` siempre son `(0, 0)`.
fn raw_driver_counts() -> (u64, u64) {
    #[cfg(all(windows, feature = "asio"))]
    {
        use std::sync::atomic::Ordering;
        (
            asio_sys::bindings::RAW_CALLBACK_ENTRIES.load(Ordering::Relaxed),
            asio_sys::bindings::RAW_CALLBACK_EXITS.load(Ordering::Relaxed),
        )
    }
    #[cfg(not(all(windows, feature = "asio")))]
    (0, 0)
}

/// Cada modo corre SOLO, en su propio proceso (ver `scripts`/tarea programada que lo invoca varias
/// veces seguidas): así ningún resto de un modo anterior (driver ya cargado, callbacks de cpal
/// todavía registrados en el `BUFFER_CALLBACK` global de `asio-sys`) puede contaminar el siguiente.
fn asio_probe(mode: String) {
    use std::io::Write;
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    let log_path = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(format!("asio_probe_{mode}.log"))))
        .unwrap_or_else(|| format!("asio_probe_{mode}.log").into());
    let mut log = std::fs::File::create(&log_path).expect("no se pudo crear el log de la sonda");
    macro_rules! line {
        ($($arg:tt)*) => {{
            let s = format!($($arg)*);
            println!("{s}");
            let _ = writeln!(log, "{s}");
        }};
    }
    line!("=== asio-probe modo={mode} ===");
    line!("asio_shared_input() = {}", asio_shared_input());

    match mode.as_str() {
        // A0: salida cruda sola, con los contadores crudos del driver además del cierre cpal.
        "a0" => match raw_output_probe(false) {
            Ok((_stream, entries, exits, errors)) => {
                for _ in 0..10 {
                    std::thread::sleep(Duration::from_millis(500));
                    let (raw_e, raw_x) = raw_driver_counts();
                    line!(
                        "[A0] cierre_cpal: entradas={} salidas={} | driver_crudo: entradas={} salidas={}",
                        entries.load(Ordering::Relaxed),
                        exits.load(Ordering::Relaxed),
                        raw_e,
                        raw_x
                    );
                    for e in errors.lock().unwrap().drain(..) {
                        line!("[A0] ERROR DE CALLBACK: {e}");
                    }
                }
            }
            Err(e) => line!("[A0] ERROR: {e}"),
        },

        // D: abre entrada y salida por asio-sys directo (sin cpal, sin nuestro parche) y vuelca
        // en crudo los primeros bytes de entrada tal como los entrega el driver — para saber si
        // la basura ya viene así del propio driver/hardware, o si cpal la está decodificando mal.
        "d" => {
            #[cfg(all(windows, feature = "asio"))]
            {
                let mut emit = |s: &str| line!("{s}");
                raw_asio_input_dump(&mut emit);
            }
            #[cfg(not(all(windows, feature = "asio")))]
            line!("[D] esta sonda es solo para Windows con ASIO");
        }

        // E0: asio-sys directo, solo, con los mismos contadores crudos para comparar con A0.
        "e0" => {
            #[cfg(all(windows, feature = "asio"))]
            {
                let mut emit = |s: &str| line!("{s}");
                raw_asio_probe(&mut emit);
            }
            let (raw_e, raw_x) = raw_driver_counts();
            line!("[E0] driver_crudo tras la prueba: entradas={raw_e} salidas={raw_x}");
        }

        // E1: igual que E0, pero tras haber hecho exactamente lo mismo que A0 hace antes de
        // construir el flujo (buscar dispositivo, pedir configuración) y haber soltado ese
        // dispositivo — para ver si ESE paso, no cpal en sí, es lo que deja algo en mal estado.
        "e1" => {
            let settings = audio_settings::Settings::load();
            if let Some(name) = &settings.output_device {
                match audio_settings::find_device(false, name, &settings) {
                    Some(device) => match audio_settings::output_config(&device, &settings) {
                        Ok(cfg) => line!("[E1] find_device+output_config ok: {cfg:?}"),
                        Err(e) => line!("[E1] output_config ERROR: {e}"),
                    },
                    None => line!("[E1] find_device no encontró el dispositivo"),
                }
            }
            line!("[E1] dispositivo cpal soltado, lanzando asio-sys directo...");
            #[cfg(all(windows, feature = "asio"))]
            {
                let mut emit = |s: &str| line!("{s}");
                raw_asio_probe(&mut emit);
            }
            let (raw_e, raw_x) = raw_driver_counts();
            line!("[E1] driver_crudo tras la prueba: entradas={raw_e} salidas={raw_x}");
        }

        // W: captura el MISMO micrófono pero por WASAPI, sin tocar ASIO en absoluto, para saber
        // si la señal rara (pico~0.5 constante, histograma con dos bultos en vez de una campana
        // centrada en 0) es del propio hardware/controlador de Windows o de nuestra capa ASIO
        // (cpal/asio-sys vendorizados). Si WASAPI sale limpio (silencio/ruido de fondo normal) y
        // ASIO sigue dando esa señal rara, el fallo está en nuestra capa ASIO. Si WASAPI también
        // la da, el fallo es del hardware/Windows y no se puede arreglar desde aquí.
        "w" => {
            #[cfg(windows)]
            {
                use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
                line!("-- W: captura del micrófono por WASAPI (sin ASIO) durante 3s --");
                match cpal::host_from_id(cpal::HostId::Wasapi) {
                    Ok(host) => {
                        let mut chosen = None;
                        if let Ok(devices) = host.input_devices() {
                            for d in devices {
                                if let Ok(desc) = d.description() {
                                    let name = desc.name().to_string();
                                    line!("[W] dispositivo de entrada WASAPI visto: {name}");
                                    if chosen.is_none()
                                        && (name.to_lowercase().contains("g435")
                                            || name.to_lowercase().contains("micr"))
                                    {
                                        chosen = Some(d);
                                    }
                                }
                            }
                        }
                        let device = chosen.or_else(|| host.default_input_device());
                        match device {
                            None => line!("[W] ERROR: no hay ningún dispositivo de entrada WASAPI"),
                            Some(device) => {
                                let name = device
                                    .description()
                                    .map(|d| d.name().to_string())
                                    .unwrap_or_else(|_| "?".into());
                                match device.default_input_config() {
                                    Ok(supported) => {
                                        line!(
                                            "[W] usando: {name} ({} Hz, {:?}, {} canales)",
                                            supported.sample_rate(),
                                            supported.sample_format(),
                                            supported.channels()
                                        );
                                        let channels = supported.channels() as usize;
                                        let sample_rate = supported.sample_rate();
                                        let format = supported.sample_format();
                                        let config: cpal::StreamConfig = supported.into();
                                        let captured: std::sync::Arc<std::sync::Mutex<Vec<f32>>> =
                                            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
                                        let captured_cb = captured.clone();
                                        let err_fn = |e| eprintln!("[W] error de flujo: {e}");
                                        let stream_result = match format {
                                            cpal::SampleFormat::F32 => Some(device.build_input_stream(
                                                config,
                                                move |data: &[f32], _| {
                                                    captured_cb.lock().unwrap().extend_from_slice(data);
                                                },
                                                err_fn,
                                                None,
                                            )),
                                            cpal::SampleFormat::I16 => Some(device.build_input_stream(
                                                config,
                                                move |data: &[i16], _| {
                                                    let mut c = captured_cb.lock().unwrap();
                                                    c.extend(data.iter().map(|s| *s as f32 / 32768.0));
                                                },
                                                err_fn,
                                                None,
                                            )),
                                            other => {
                                                line!("[W] ERROR: formato no manejado por la sonda: {other:?}");
                                                None
                                            }
                                        };
                                        match stream_result {
                                            None => {}
                                            Some(Ok(stream)) => {
                                                if let Err(e) = stream.play() {
                                                    line!("[W] ERROR al arrancar el flujo: {e}");
                                                } else {
                                                    std::thread::sleep(Duration::from_millis(3000));
                                                    let data = captured.lock().unwrap().clone();
                                                    let peak = data.iter().fold(0f32, |m, v| m.max(v.abs()));
                                                    let rms = if data.is_empty() {
                                                        0.0
                                                    } else {
                                                        (data.iter().map(|v| v * v).sum::<f32>() / data.len() as f32).sqrt()
                                                    };
                                                    line!("[W] muestras={} pico={:.5} rms={:.5}", data.len(), peak, rms);
                                                    dump_captured_wav(&mut |s: &str| line!("{s}"), "w_wasapi", &data, channels, sample_rate);
                                                }
                                            }
                                            Some(Err(e)) => line!("[W] ERROR al construir el flujo: {e}"),
                                        }
                                    }
                                    Err(e) => line!("[W] ERROR default_input_config: {e}"),
                                }
                            }
                        }
                    }
                    Err(e) => line!("[W] ERROR host WASAPI: {e}"),
                }
            }
            #[cfg(not(windows))]
            line!("[W] esta sonda es solo para Windows");
        }

        // L: mide de verdad lo que sale por el altavoz (loopback WASAPI) mientras ASIO
        // reproduce primero un tono de 440Hz a volumen bajo (control positivo: si el loopback
        // no recoge el tono, el problema es el propio método de medida, no ASIO) y luego
        // silencio puro (para ver si el "ruido tipo grillo" aparece incluso sin nada que
        // reproducir, lo que apuntaría a que solo se rellena una de las dos mitades del búfer
        // ASIO y la otra suena con lo que hubiera antes en esa memoria).
        "l" => {
            line!("-- L: ASIO con tono de 440Hz (vol. 0.05) + captura por loopback en TODOS los dispositivos WASAPI --");
            match raw_output_probe(true) {
                Ok((_stream, _entries, _exits, errors)) => {
                    std::thread::sleep(Duration::from_millis(300));
                    #[cfg(windows)]
                    {
                        let mut emit = |s: &str| line!("{s}");
                        let por_dispositivo = wasapi_loopback_probe(&mut emit, 3);
                        for (name, samples) in &por_dispositivo {
                            let mut emit2 = |s: &str| line!("{s}");
                            analyze_samples(&mut emit2, &format!("L-tono/{name}"), samples);
                        }
                    }
                    for e in errors.lock().unwrap().drain(..) {
                        line!("[L] ERROR asio (tono): {e}");
                    }
                }
                Err(e) => line!("[L] ERROR al abrir ASIO con tono: {e}"),
            }

            line!("-- L: ASIO en silencio + captura por loopback en TODOS los dispositivos WASAPI --");
            match raw_output_probe(false) {
                Ok((_stream, _entries, _exits, errors)) => {
                    std::thread::sleep(Duration::from_millis(300));
                    #[cfg(windows)]
                    {
                        let mut emit = |s: &str| line!("{s}");
                        let por_dispositivo = wasapi_loopback_probe(&mut emit, 3);
                        for (name, samples) in &por_dispositivo {
                            let mut emit2 = |s: &str| line!("{s}");
                            analyze_samples(&mut emit2, &format!("L-silencio/{name}"), samples);
                        }
                    }
                    for e in errors.lock().unwrap().drain(..) {
                        line!("[L] ERROR asio (silencio): {e}");
                    }
                }
                Err(e) => line!("[L] ERROR al abrir ASIO en silencio: {e}"),
            }
        }

        // R: flujo real de grabación. Motor + Play, luego se abre la entrada CON la salida ya
        // sonando (el caso que de verdad usa el botón Grabar), y se hacen dos tomas seguidas
        // reutilizando el mismo Recorder (ver el comentario de `Recorder::begin_take`).
        // M: igual que el botón Grabar de verdad (motor + Play + monitorización en vivo del
        // mic hacia la salida, no solo abrir la entrada sin más como en el modo "r"): el
        // usuario describe el ruido mientras "mide la latencia escuchando el sonido", es decir
        // con la escucha directa activada (monitor_all), que el modo "r" nunca llegó a probar.
        "m" => {
            line!("-- M: motor + Play + escucha directa activada + entrada abierta --");
            let audio = audio::AudioEngineHandle::start(model::ProjectState::new_empty());
            line!("salida abierta: {}", audio.telemetry.audio_device_name.lock());
            let (feed, reader) = monitor::bridge();
            audio.send(audio::AudioCommand::SetMonitor(Some(Box::new(reader))));
            audio.send(audio::AudioCommand::MonitorAll(true));
            audio.send(audio::AudioCommand::Play);
            std::thread::sleep(Duration::from_millis(1000));

            let rec = match input::Recorder::start_with_monitor(Some(feed), true) {
                Ok(rec) => rec,
                Err(e) => {
                    line!("[M] ERROR al abrir la entrada: {e}");
                    line!("=== fin de la prueba (modo={mode}), log en {} ===", log_path.display());
                    return;
                }
            };
            line!("[M] entrada abierta: {} ({} Hz, {} canales)", rec.device_name, rec.sample_rate, rec.channels);

            for i in 0..8 {
                std::thread::sleep(Duration::from_millis(500));
                let (raw_e, raw_x) = raw_driver_counts();
                line!(
                    "[M t={}ms] callbacks_salida={} xruns_salida={} | driver_crudo: entradas={} salidas={} | xruns_entrada={} dropped={} cola_monitor={} perdidas_monitor={}",
                    (i + 1) * 500,
                    audio.telemetry.output_callbacks.load(Ordering::Relaxed),
                    audio.telemetry.xruns.load(Ordering::Relaxed),
                    raw_e,
                    raw_x,
                    rec.xruns_now(),
                    rec.dropped_now(),
                    audio.telemetry.monitor_queue_frames.load(Ordering::Relaxed),
                    audio.telemetry.monitor_lost_frames.load(Ordering::Relaxed)
                );
            }
            let (captured, dropped) = rec.end_take();
            let peak = captured.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            line!("[M] toma: frames={} (canales incl.) dropped={} pico={:.5}", captured.len(), dropped, peak);
            dump_captured_wav(&mut |s: &str| line!("{s}"), "m_entrada", &captured, rec.channels, rec.sample_rate);
        }

        // C: igual que M, pero activando lo que hace de verdad el botón Grabar y que M nunca
        // probó: el clic del metrónomo durante la grabación (ClickWhileRecording) y la cuenta
        // atrás (CountIn). El usuario confirmó que en su proyecto real no suena ningún
        // instrumento ni patrón (la plantilla de 4 canales no tiene ningún paso activado) — lo
        // único que puede estar sonando de verdad al grabar, aparte de su propio micrófono, es
        // ese clic. Si aquí aparece el pitido, el fallo está en el metrónomo/cuenta atrás, no en
        // la mezcla en general.
        "c" => {
            line!("-- C: motor + escucha directa + SetRecording + ClickWhileRecording + CountIn (como el botón Grabar real) --");
            let audio = audio::AudioEngineHandle::start(model::ProjectState::new_empty());
            line!("salida abierta: {}", audio.telemetry.audio_device_name.lock());
            let (feed, reader) = monitor::bridge();
            audio.send(audio::AudioCommand::SetMonitor(Some(Box::new(reader))));
            audio.send(audio::AudioCommand::MonitorAll(true));
            std::thread::sleep(Duration::from_millis(500));

            let rec = match input::Recorder::start_with_monitor(Some(feed), true) {
                Ok(rec) => rec,
                Err(e) => {
                    line!("[C] ERROR al abrir la entrada: {e}");
                    line!("=== fin de la prueba (modo={mode}), log en {} ===", log_path.display());
                    return;
                }
            };
            line!("[C] entrada abierta: {} ({} Hz, {} canales)", rec.device_name, rec.sample_rate, rec.channels);
            rec.begin_take();

            audio.send(audio::AudioCommand::SetRecording(true));
            audio.send(audio::AudioCommand::ClickWhileRecording(true));
            audio.send(audio::AudioCommand::CountIn(16.0));

            for i in 0..8 {
                std::thread::sleep(Duration::from_millis(500));
                let (raw_e, raw_x) = raw_driver_counts();
                line!(
                    "[C t={}ms] callbacks_salida={} xruns_salida={} | driver_crudo: entradas={} salidas={} | xruns_entrada={} dropped={} cola_monitor={} perdidas_monitor={}",
                    (i + 1) * 500,
                    audio.telemetry.output_callbacks.load(Ordering::Relaxed),
                    audio.telemetry.xruns.load(Ordering::Relaxed),
                    raw_e,
                    raw_x,
                    rec.xruns_now(),
                    rec.dropped_now(),
                    audio.telemetry.monitor_queue_frames.load(Ordering::Relaxed),
                    audio.telemetry.monitor_lost_frames.load(Ordering::Relaxed)
                );
            }
            let (captured, dropped) = rec.end_take();
            let peak = captured.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            line!("[C] toma: frames={} (canales incl.) dropped={} pico={:.5}", captured.len(), dropped, peak);
            dump_captured_wav(&mut |s: &str| line!("{s}"), "c_entrada", &captured, rec.channels, rec.sample_rate);
        }

        // P: igual que M (escucha directa activada), pero además con un patrón de batería real
        // sonando por el mezclador durante toda la toma (como el proyecto real del usuario, que
        // tenía un patrón de 4 pistas a 130 BPM reproduciéndose al grabar) — ni R ni M reproducen
        // el pitido ni el corte a silencio exacto que aparece en la grabación real; la diferencia
        // que queda por probar es si el pitido solo sale cuando de verdad hay audio del proyecto
        // mezclándose a la vez que la grabación y la escucha directa.
        "p" => {
            line!("-- P: motor + Play + escucha directa activada + patrón de batería real + entrada abierta --");
            let audio = audio::AudioEngineHandle::start(model::ProjectState::new_empty());
            line!("salida abierta: {}", audio.telemetry.audio_device_name.lock());
            let (feed, reader) = monitor::bridge();
            audio.send(audio::AudioCommand::SetMonitor(Some(Box::new(reader))));
            audio.send(audio::AudioCommand::MonitorAll(true));
            audio.send(audio::AudioCommand::Play);
            std::thread::sleep(Duration::from_millis(1000));

            let rec = match input::Recorder::start_with_monitor(Some(feed), true) {
                Ok(rec) => rec,
                Err(e) => {
                    line!("[P] ERROR al abrir la entrada: {e}");
                    line!("=== fin de la prueba (modo={mode}), log en {} ===", log_path.display());
                    return;
                }
            };
            line!("[P] entrada abierta: {} ({} Hz, {} canales)", rec.device_name, rec.sample_rate, rec.channels);

            // 130 BPM, negra a 16avos como en el patrón real: ~115ms por golpe.
            let drums = [
                model::DrumType::KickPunch,
                model::DrumType::Clap,
                model::DrumType::HatClosed,
                model::DrumType::SnareTrap,
            ];
            let mut next_hit = std::time::Instant::now();
            let start = std::time::Instant::now();
            let mut i = 0usize;
            while start.elapsed() < Duration::from_millis(4000) {
                if std::time::Instant::now() >= next_hit {
                    audio.send(audio::AudioCommand::PreviewDrum(drums[i % drums.len()]));
                    i += 1;
                    next_hit += Duration::from_millis(115);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            line!(
                "[P] golpes de batería enviados={} | callbacks_salida={} xruns_salida={} | xruns_entrada={} dropped={} cola_monitor={} perdidas_monitor={}",
                i,
                audio.telemetry.output_callbacks.load(Ordering::Relaxed),
                audio.telemetry.xruns.load(Ordering::Relaxed),
                rec.xruns_now(),
                rec.dropped_now(),
                audio.telemetry.monitor_queue_frames.load(Ordering::Relaxed),
                audio.telemetry.monitor_lost_frames.load(Ordering::Relaxed)
            );
            let (captured, dropped) = rec.end_take();
            let peak = captured.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            line!("[P] toma: frames={} (canales incl.) dropped={} pico={:.5}", captured.len(), dropped, peak);
            dump_captured_wav(&mut |s: &str| line!("{s}"), "p_entrada", &captured, rec.channels, rec.sample_rate);
        }

        "r" => {
            line!("-- R: motor + Play, luego entrada abierta con la salida ya sonando --");
            let audio = audio::AudioEngineHandle::start(model::ProjectState::new_empty());
            line!("salida abierta: {}", audio.telemetry.audio_device_name.lock());
            audio.send(audio::AudioCommand::Play);
            std::thread::sleep(Duration::from_millis(1000));
            let (raw_e, raw_x) = raw_driver_counts();
            line!(
                "[R tras Play, antes de abrir entrada] callbacks={} | driver_crudo: entradas={} salidas={}",
                audio.telemetry.output_callbacks.load(Ordering::Relaxed),
                raw_e,
                raw_x
            );

            let rec = match input::Recorder::start_with_monitor(None, true) {
                Ok(rec) => rec,
                Err(e) => {
                    line!("[R] ERROR al abrir la entrada: {e}");
                    line!("=== fin de la prueba (modo={mode}), log en {} ===", log_path.display());
                    return;
                }
            };
            line!("[R] entrada abierta: {} ({} Hz, {} canales)", rec.device_name, rec.sample_rate, rec.channels);

            for i in 0..6 {
                std::thread::sleep(Duration::from_millis(500));
                let (raw_e, raw_x) = raw_driver_counts();
                line!(
                    "[R toma1 t={}ms] callbacks_salida={} | driver_crudo: entradas={} salidas={} | xruns_entrada={} dropped_hasta_ahora={}",
                    (i + 1) * 500,
                    audio.telemetry.output_callbacks.load(Ordering::Relaxed),
                    raw_e,
                    raw_x,
                    rec.xruns_now(),
                    rec.dropped_now()
                );
            }
            let (captured1, dropped1) = rec.end_take();
            let peak1 = captured1.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            line!(
                "[R] toma1: frames={} (canales incl.) dropped={} pico={:.5}",
                captured1.len(),
                dropped1,
                peak1
            );
            dump_captured_wav(&mut |s: &str| line!("{s}"), "toma1", &captured1, rec.channels, rec.sample_rate);

            rec.begin_take();
            for i in 0..6 {
                std::thread::sleep(Duration::from_millis(500));
                let (raw_e, raw_x) = raw_driver_counts();
                line!(
                    "[R toma2 t={}ms] callbacks_salida={} | driver_crudo: entradas={} salidas={} | xruns_entrada={} dropped_hasta_ahora={}",
                    (i + 1) * 500,
                    audio.telemetry.output_callbacks.load(Ordering::Relaxed),
                    raw_e,
                    raw_x,
                    rec.xruns_now(),
                    rec.dropped_now()
                );
            }
            let (captured2, dropped2) = rec.end_take();
            let peak2 = captured2.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            line!(
                "[R] toma2: frames={} (canales incl.) dropped={} pico={:.5}",
                captured2.len(),
                dropped2,
                peak2
            );
            dump_captured_wav(&mut |s: &str| line!("{s}"), "toma2", &captured2, rec.channels, rec.sample_rate);
        }

        // B: motor completo de Rustbeat (se deja para comparar, ya con los contadores crudos).
        "b" | _ => {
            line!("-- B: motor de Rustbeat (AudioEngineHandle), Play tras 2s --");
            let audio = audio::AudioEngineHandle::start(model::ProjectState::new_empty());
            line!("salida abierta: {}", audio.telemetry.audio_device_name.lock());
            for _ in 0..4 {
                std::thread::sleep(Duration::from_millis(500));
                let (raw_e, raw_x) = raw_driver_counts();
                line!(
                    "[B antes de Play] callbacks={} | driver_crudo: entradas={} salidas={}",
                    audio.telemetry.output_callbacks.load(Ordering::Relaxed),
                    raw_e,
                    raw_x
                );
            }
            line!("-- B: enviando Play --");
            audio.send(audio::AudioCommand::Play);
            for _ in 0..10 {
                std::thread::sleep(Duration::from_millis(500));
                let (raw_e, raw_x) = raw_driver_counts();
                line!(
                    "[B tras Play] callbacks={}, is_playing={}, xruns={}, errores={} | driver_crudo: entradas={} salidas={}",
                    audio.telemetry.output_callbacks.load(Ordering::Relaxed),
                    audio.telemetry.is_playing.load(Ordering::Relaxed),
                    audio.telemetry.xruns.load(Ordering::Relaxed),
                    audio.telemetry.stream_errors.load(Ordering::Relaxed),
                    raw_e,
                    raw_x
                );
            }
        }
    }

    line!("=== fin de la prueba (modo={mode}), log en {} ===", log_path.display());
}

/// Si el foco real está dentro de Rustbeat ahora mismo (ver `handle_auto_close`).
/// - `main_focused`: lo que dice egui de su propia ventana principal.
/// - `foreground_is_ours`: si se pudo saber el PID de la ventana activa del sistema operativo,
///   si ese PID es nuestro (proceso principal o uno de los plugins en proceso aparte).
/// - `has_open_editor`: hay algún editor de plugin abierto ahora mismo.
/// - `released`: si el audio ya está soltado por cierre automático ahora mismo. Una lectura
///   `Unknown` pasajera (p. ej. `GetForegroundWindow` devuelve nulo a mitad de un alt-tab, o la
///   ventana activa de X11 se destruye entre las dos consultas de propiedad) nunca debe bastar
///   para recuperar el audio de golpe sin el margen de espera: aquí se trata como "no es nuestra"
///   y se espera a la siguiente lectura, en vez de usar `has_open_editor` como con el audio aún
///   puesto (ahí sí conviene no soltar ante la duda).
fn is_window_focus_ours(main_focused: bool, foreground_is_ours: Option<bool>, has_open_editor: bool, released: bool) -> bool {
    if main_focused {
        return true;
    }
    match foreground_is_ours {
        Some(ours) => ours,
        // No se pudo saber el PID de la ventana activa (sin X11/XWayland, Wayland puro, gestor
        // de ventanas sin EWMH…): con un editor de plugin abierto, mejor mantener el
        // comportamiento de siempre (no soltar) que arriesgarse a un falso "se ha ido".
        None => has_open_editor && !released,
    }
}

/// Si `apply_live_midi_settings` debe recrear el hilo de sincronización maestra: cuando todavía
/// no existe (al arrancar, `new()` le pasa una copia de los mismos ajustes que ya tiene en
/// `live_midi`, así que comparar contra eso solo no bastaría) o cuando cambia alguno de los
/// ajustes de los que depende. Lo demás (ajustes de MIDI que no tocan la sincronización) no debe
/// cortar el hilo ni mandar "All notes off" sin motivo.
fn master_sync_needs_rebuild(
    current: &audio_settings::MidiSettings,
    previous: &audio_settings::MidiSettings,
    exists: bool,
) -> bool {
    !exists
        || current.send_master_sync != previous.send_master_sync
        || current.output_device != previous.output_device
        || current.send_all_notes_off != previous.send_all_notes_off
        || current.master_sync_offset_ms != previous.master_sync_offset_ms
}

impl FlRustStudioApp {
    fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let mut app = Self::start_session();
        if std::env::var_os("RUSTBEAT_RECOVERED").is_some() {
            app.recover_after_crash();
        }
        app.apply_live_midi_settings(app.live_midi.clone());
        app
    }

    /// Aplica los ajustes de la pestaña MIDI que no están ya aplicados: al arrancar, al guardar
    /// desde el diálogo, y al reiniciar el audio (que vuelve a cargar `Settings` de disco).
    fn apply_live_midi_settings(&mut self, settings: audio_settings::MidiSettings) {
        self.audio
            .send(AudioCommand::SetMidiBehavior((&settings).into()));
        let ports_before = self.midi.ports.clone();
        self.midi.rescan(
            self.audio.tx.clone(),
            &settings.input_enabled,
            settings.external_sync_device.as_deref(),
        );
        // Si un controlador que estaba conectado deja de estarlo (desactivado o desenchufado), no
        // dejes notas suyas colgadas para siempre.
        if ports_before.iter().any(|p| !self.midi.ports.contains(p)) {
            self.audio.send(AudioCommand::Panic);
            self.held_midi.clear();
        }
        // Solo tocar el hilo de sincronización maestra cuando algo suyo cambia de verdad: esta
        // función se llama también al arrancar (con una copia de los mismos ajustes que ya tiene,
        // ver `new()`) y cada vez que se reinicia el audio, y recrear el hilo (con su "All notes
        // off" si está activado) en esos casos sin que nada relevante cambiara cortaría una nota
        // que estuviera sonando en el sintetizador externo sin motivo.
        if master_sync_needs_rebuild(&settings, &self.live_midi, self.master_sync.is_some()) {
            self.master_sync = None; // primero suelta el puerto anterior, si lo había
            if settings.send_master_sync {
                if let Some(device) = &settings.output_device {
                    self.master_sync = midi_sync::MasterSyncSender::start(
                        device,
                        self.audio.telemetry.clone(),
                        settings.send_all_notes_off,
                        settings.master_sync_offset_ms,
                    );
                    if self.master_sync.is_none() {
                        self.hint = format!("No se pudo abrir «{device}» para la sincronización maestra MIDI.");
                    }
                }
            }
        }
        self.live_midi = settings;
    }

    /// Aplica en caliente lo que sí tiene motor detrás en la pestaña General (ver
    /// `audio_settings::GeneralSettings`): se llama tanto al arrancar como cuando el diálogo
    /// avisa de un cambio (`Dialog::take_general_changed`).
    fn apply_general_settings(&mut self, ctx: &egui::Context, settings: &audio_settings::GeneralSettings) {
        self.history.set_max_steps(settings.undo_levels as usize);
        ctx.set_zoom_factor(settings.ui_scale_percent as f32 / 100.0);
        ctx.style_mut(|s| s.animation_time = if settings.animations_enabled { 6.0 / 60.0 } else { 0.0 });
        ctx.options_mut(|o| o.input_options.line_scroll_speed = settings.scroll_speed);
    }

    /// Tras un cierre inesperado: abre el autoguardado más reciente y avisa
    fn recover_after_crash(&mut self) {
        let blocked = guard::blocked();
        let mut text = String::from("Rustbeat se cerró de forma inesperada y se ha reabierto.");
        if let Some((path, _)) = self.autosaves.first().cloned() {
            if self.open_project(&path, false) {
                text.push_str("\nSe ha recuperado el último autoguardado (no está guardado en ningún archivo: guárdalo con Ctrl+S).");
            }
        }
        if !blocked.is_empty() {
            text.push_str(&format!("\nPlugins bloqueados por provocar el cierre: {}.", blocked.join(", ")));
        }
        self.notice = Some(text);
    }

    fn start_session() -> Self {
        let general_settings = audio_settings::Settings::load().general;
        // Qué plantilla arranca (Ajustes > General > Proyecto de arranque); "Vacío" por defecto,
        // que es como ha arrancado siempre Rustbeat.
        let project = ProjectState::preset_project(&general_settings.startup_project);
        let audio = AudioEngineHandle::start(project.clone());
        let midi = input::MidiHub::new(audio.tx.clone());
        Self {
            audio_settings: None,
            midi,
            held_midi: HashMap::new(),
            held_bend: HashMap::new(),
            recorder: None,
            monitor_input: None,
            monitor_feed: None,
            monitor_failed: false,
            monitor_all: audio_settings::Settings::load().monitor_input,
            monitor_all_sent: None,
            midi_learn: None,
            midi_links_open: false,
            midi_learn_candidate: None,
            pickup_caught_up: Vec::new(),
            live_midi: audio_settings::Settings::load().midi,
            external_sync_last_tick: None,
            external_sync_interval_ema: None,
            external_sync_source: None,
            external_sync_pending: Vec::new(),
            external_sync_status: "Inactivo".into(),
            master_sync: None,
            project_info_open: false,
            guide_open: general_settings.show_guide_on_startup || !audio_settings::Settings::load().guide_seen,
            about_open: false,
            license_open: false,
            license_input: String::new(),
            license_message: String::new(),
            midi_automation: Default::default(),
            cc_decoder: Default::default(),
            param_decoder: Default::default(),
            was_playing: false,
            audio_released_for_focus: false,
            auto_close_resume_step: None,
            unfocused_since: None,
            auto_close_enabled: audio_settings::Settings::load().auto_close,
            eq_window: (None, None),
            last_expanded_fx: None,
            project_path: None,
            recent: files::load_recent(&files::config_dir()),
            autosaves: files::list_autosaves(&files::config_dir()),
            history: {
                let mut h = history::History::new(&project);
                h.set_max_steps(general_settings.undo_levels as usize);
                h
            },
            check_changes: false,
            last_wheel: None,
            confirm: None,
            approved: None,
            queued: None,
            allow_close: false,
            dropped_project: None,
            session: unix_seconds(),
            export_dialog: None,
            export_job: None,
            freeze_job: None,
            plugins: Default::default(),
            notice: None,
            flp_missing: None,
            autosave_count: 0,
            last_autosaved: None,
            sound_folders: files::load_folders(&files::config_dir()),
            last_autosave: std::time::Instant::now(),
            project,
            audio,
            windows: WindowVisibility::default(),
            browser_search: String::new(),
            graph_mode: GraphMode::Off,
            piano_roll_state: PianoRollUiState::default(),
            playlist_state: PlaylistUiState::default(),
            expanded_fx_id: None,
            typing_piano: general_settings.typing_priority_by_default,
            recording: false,
            held_piano_keys: HashMap::new(),
            hint: String::new(),
            tap_times: Vec::new(),
            reset_window_layout: true,
            last_workspace_size: None,
            theme_applied: false,
        }
    }

    fn undo(&mut self) {
        if self.history.undo(&mut self.project) {
            self.sync_audio();
            self.hint = "Deshecho el último cambio".into();
        }
    }

    fn redo(&mut self) {
        if self.history.redo(&mut self.project) {
            self.sync_audio();
            self.hint = "Rehecho el cambio".into();
        }
    }

    /// Sustituye el proyecto entero. El historial empieza de cero: así Ctrl+Z nunca trae
    /// el contenido de otro proyecto que Ctrl+S guardaría encima del archivo abierto.
    fn replace_project(&mut self, project: ProjectState, path: Option<std::path::PathBuf>) {
        self.audio.send(AudioCommand::Stop);
        formats::new_project_generation();
        self.plugins.reset();
        self.midi_learn = None;
        self.midi_automation.reset();
        self.project = project;
        self.project_path = path;
        self.history = history::History::new(&self.project);
        self.history.set_max_steps(audio_settings::Settings::load().general.undo_levels as usize);
        self.last_autosaved = None;
    }

    /// Pide confirmación si la acción haría perder cambios; devuelve lo que se puede ejecutar ya.
    fn guard(&mut self, requested: ToolbarAction) -> ToolbarAction {
        if let Some(action) = self.approved.take() {
            return action;
        }
        if self.confirm.is_some() {
            return ToolbarAction::None;
        }
        let replaces = matches!(
            requested,
            ToolbarAction::NewProject
                | ToolbarAction::LoadPreset(_)
                | ToolbarAction::OpenProject
                | ToolbarAction::OpenRecent(_)
                | ToolbarAction::RecoverAutosave(_)
                | ToolbarAction::OpenDropped
                | ToolbarAction::ImportFlp
        );
        if replaces {
            self.finish_audio_take();
            if self.history.is_modified(&self.project) {
                self.confirm = Some(Pending::Action(requested));
                return ToolbarAction::None;
            }
        }
        requested
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        if self.allow_close || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        self.finish_audio_take();
        if self.history.is_modified(&self.project) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm = Some(Pending::Close);
        }
    }

    fn draw_confirm(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.confirm else { return };
        let (mut proceed, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::new("fl_confirm")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.heading("Hay cambios sin guardar");
            ui.label(format!(
                "¿Quieres guardar «{}» antes de continuar?",
                self.project.name
            ));
            if !self.hint.is_empty() && self.hint.starts_with("Error") {
                ui.colored_label(ui::theme::FL_RED, &self.hint);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Guardar").clicked() {
                    // si se cancela el diálogo o falla, no se continúa
                    proceed = self.save(false);
                }
                if ui.button("No guardar").clicked() {
                    proceed = true;
                }
                if ui.button("Cancelar").clicked() {
                    cancel = true;
                }
            });
        });
        if proceed {
            self.confirm = None;
            match pending {
                Pending::Close => {
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Pending::Action(action) => self.approved = Some(action),
            }
            ctx.request_repaint();
        } else if cancel || modal.should_close() {
            self.confirm = None;
        }
    }

    /// Un paso de deshacer por gesto: se registra al soltar el ratón y terminar de escribir.
    fn track_changes(&mut self, ctx: &egui::Context, activity: bool) {
        self.check_changes |= activity || ctx.input(|i| !i.events.is_empty());
        // un giro seguido de la rueda es un solo paso de deshacer
        if ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::MouseWheel { .. }))
        }) {
            self.last_wheel = Some(std::time::Instant::now());
        }
        let turning = self
            .last_wheel
            .is_some_and(|t| t.elapsed().as_millis() < 500);
        let busy = turning || ctx.input(|i| i.pointer.any_down()) || ctx.wants_keyboard_input();
        if self.check_changes && !busy {
            self.history.commit(&self.project);
            self.check_changes = false;
        }
    }

    /// Notas del controlador MIDI: el sonido ya lo dispara el motor; aquí solo se graban.
    fn midi_control_events(&mut self, sync_needed: &mut bool) {
        let playing = self
            .audio
            .telemetry
            .is_playing
            .load(std::sync::atomic::Ordering::Relaxed);
        let step = self.audio.telemetry.playhead_step();
        let recording = self.recording && playing && self.project.loop_mode == LoopMode::Song;
        if !recording {
            self.midi_automation.reset();
        }
        let controls: Vec<_> = self.midi.controls.try_iter().collect();
        for message in controls {
            let channel = message.status & 15;
            // los pares MSB/LSB (CC 0–31 + 32–63) llegan como un valor de 14 bits; los NRPN, de 7 o 14
            let mut inputs: Vec<(midi_control::MidiSource, f32)> = Vec::new();
            if let Some(event) = self.param_decoder.feed(channel, message.data1, message.data2) {
                if event.nrpn {
                    inputs.push((midi_control::MidiSource::Nrpn(event.number), event.fraction()));
                }
            }
            for (controller, fraction) in self.cc_decoder.feed(channel, message.data1, message.data2).into_iter().flatten() {
                inputs.push((midi_control::MidiSource::Cc(controller), fraction));
            }
            for (source, fraction) in inputs {
                let learnable = match source {
                    midi_control::MidiSource::Cc(controller) => !midi_control::is_param_protocol_cc(controller),
                    midi_control::MidiSource::Nrpn(_) => true,
                };
                if learnable && self.midi_learn.is_some() {
                    if self.live_midi.auto_accept_controller {
                        let target = self.midi_learn.take().expect("is_some comprobado arriba");
                        self.bind_midi_learn_target(target, channel, source);
                        *sync_needed = true;
                    } else {
                        // Espera a que el usuario confirme desde la ventana "Aprender controlador
                        // MIDI" en vez de vincular en cuanto llega el primer control que encaja.
                        self.midi_learn_candidate = Some((channel, source, fraction));
                    }
                }
                let bindings: Vec<_> = self
                    .project
                    .midi_bindings
                    .iter()
                    .filter(|b| b.matches(channel, source))
                    .cloned()
                    .collect();
                for binding in &bindings {
                    let normalized = binding.normalized_fraction(fraction);
                    // El pickup puede bloquear la escritura: solo se graba lo que de verdad va a
                    // aplicarse (si no, el patrón se acordaría de un salto que nunca sonó), y hay
                    // que decidirlo ANTES de escribir, porque `record`/`add_automation_clip`
                    // arrancan el clip en el valor previo al movimiento, no en el nuevo.
                    let will_apply = self.project.pickup_allows(
                        &binding.target,
                        normalized,
                        self.live_midi.pickup,
                        &self.pickup_caught_up,
                    );
                    if will_apply && recording {
                        self.windows.playlist = true;
                        self.midi_automation
                            .record(&mut self.project, binding.target.clone(), step, normalized);
                    }
                    if self.project.apply_binding_with_pickup(
                        &binding.target,
                        normalized,
                        self.live_midi.pickup,
                        &mut self.pickup_caught_up,
                    ) {
                        self.check_changes = true;
                        // El motor de audio aplica el mismo CC por su cuenta directamente desde el
                        // MIDI crudo (ver `AudioCore::handle_midi`), así que el sonido ya está bien
                        // sin sincronizar; pero si un `SyncProject` llega a mitad de gesto, puede
                        // dejar en el audio una copia vieja del valor cuyo pickup decida distinto
                        // del de aquí (uno bloquea, el otro no) y nada lo corrige después. Al
                        // grabar ya hace falta sincronizar por la automatización en sí.
                        if recording || self.live_midi.pickup {
                            *sync_needed = true;
                        }
                        self.last_wheel = Some(std::time::Instant::now());
                    }
                }
            }
        }
    }

    /// Sincronización externa: toma el reloj/transporte de un dispositivo MIDI en vez del propio.
    /// El tempo se estima por la media móvil del intervalo entre ticks (24 por negra); no es un
    /// PLL de verdad (sin corrección de fase, solo de frecuencia), así que ante jitter real del
    /// emisor el tempo detectado puede temblar algo más que en FL. Decisión deliberada: mucho
    /// menos código que un PLL completo y de sobra para la mayoría de cajas de ritmos/secuenciadores.
    fn external_midi_sync_events(&mut self, sync_needed: &mut bool) {
        let current = self.live_midi.external_sync_device.clone();
        if current != self.external_sync_source {
            // Cambia de un dispositivo a otro (no solo se apaga): lo que ya hubiera en cola es de
            // la fuente anterior (puertos reconectados aparte, ver `MidiHub::rescan`, pero la cola
            // de reloj es la misma) y seguir contando con ello mezclaría su media de tempo con la
            // del dispositivo nuevo, o reproduciría un transporte diferido que ya no viene a cuento.
            self.external_sync_source = current.clone();
            self.external_sync_last_tick = None;
            self.external_sync_interval_ema = None;
            self.external_sync_pending.clear();
            for _ in self.midi.clock.try_iter() {}
        }
        let Some(source) = current else {
            self.external_sync_status = "Inactivo".into();
            return;
        };
        let events: Vec<_> = self.midi.clock.try_iter().collect();
        let delay = std::time::Duration::from_secs_f32(self.live_midi.external_sync_offset_ms.max(0.0) / 1000.0);
        for (arrived, event) in events {
            match event {
                input::ClockEvent::Start => {
                    self.external_sync_pending.push((arrived + delay, ExternalSyncAction::Start));
                    self.external_sync_last_tick = None;
                    self.external_sync_interval_ema = None;
                }
                input::ClockEvent::Continue => {
                    self.external_sync_pending.push((arrived + delay, ExternalSyncAction::Continue));
                }
                input::ClockEvent::Stop => {
                    // Con el mismo retraso que Start/Continue, para no reaccionar antes al Stop
                    // que a ellos. `Pause`, no `Stop`: un Stop MIDI puede ir seguido de un
                    // Continue que retome donde se quedó; `AudioCommand::Stop` pone el cabezal a
                    // 0, lo que rompería ese reanudar.
                    self.external_sync_pending.push((arrived + delay, ExternalSyncAction::Stop));
                }
                input::ClockEvent::Tick => {
                    let now = arrived;
                    if let Some(last) = self.external_sync_last_tick {
                        let dt = now.duration_since(last).as_secs_f32();
                        if dt > 1e-4 && dt < 2.0 {
                            let smoothed = self.external_sync_interval_ema.map_or(dt, |prev| prev * 0.9 + dt * 0.1);
                            self.external_sync_interval_ema = Some(smoothed);
                            let bpm = (60.0 / (smoothed * 24.0)).clamp(20.0, 400.0);
                            if (self.project.bpm - bpm).abs() > 0.3 {
                                self.project.bpm = bpm;
                                *sync_needed = true;
                            }
                        }
                    }
                    self.external_sync_last_tick = Some(now);
                }
            }
        }
        let now = std::time::Instant::now();
        let (ready, pending): (Vec<_>, Vec<_>) = self.external_sync_pending.drain(..).partition(|(at, _)| *at <= now);
        self.external_sync_pending = pending;
        for (_, action) in ready {
            match action {
                ExternalSyncAction::Start => {
                    self.audio.send(AudioCommand::SeekStep(0.0));
                    self.audio.send(AudioCommand::Play);
                }
                ExternalSyncAction::Continue => self.audio.send(AudioCommand::Play),
                ExternalSyncAction::Stop => self.audio.send(AudioCommand::Pause),
            }
        }
        self.external_sync_status = match self.external_sync_interval_ema {
            Some(interval) if self.external_sync_last_tick.is_some_and(|t| t.elapsed().as_secs_f32() < 2.0) => {
                format!("Sincronizado a {} desde {}", format_args!("{:.0} BPM", 60.0 / (interval * 24.0)), source)
            }
            _ => "Inactivo".into(),
        };
    }

    fn bind_midi_learn_target(&mut self, target: model::AutoTarget, channel: u8, source: midi_control::MidiSource) {
        let what = match source {
            midi_control::MidiSource::Cc(controller) => {
                self.project.bind_midi(channel, controller, target.clone());
                format!("CC {controller}")
            }
            midi_control::MidiSource::Nrpn(number) => {
                self.project.bind_nrpn(channel, number, target.clone());
                format!("NRPN {number}")
            }
        };
        self.pickup_caught_up.retain(|(t, _)| t != &target);
        self.hint = format!(
            "Vinculado: {} → canal MIDI {}, {what}",
            self.project.automation_label(&target),
            channel + 1
        );
    }

    fn draw_midi_links(&mut self, ctx: &egui::Context, sync_needed: &mut bool) {
        if let Some(target) = self.midi_learn.clone() {
            let mut cancel = false;
            let mut confirmed = false;
            egui::Window::new("Aprender controlador MIDI")
                .resizable(false)
                .fl_bar(ctx, "fl_win_midi_learn")
                .show(ctx, |ui| {
                    let wb = crate::ui::winbar::bar_ex(ui, "fl_win_midi_learn", &"Aprender controlador MIDI", false);
                    if wb.close { cancel = true; }
                    if wb.minimized { return; }
                    ui.label(self.project.automation_label(&target));
                    if let Some((channel, source, _)) = self.midi_learn_candidate {
                        let what = match source {
                            midi_control::MidiSource::Cc(controller) => format!("CC {controller}"),
                            midi_control::MidiSource::Nrpn(number) => format!("NRPN {number}"),
                        };
                        ui.label(format!("Detectado: canal MIDI {}, {what}", channel + 1));
                        if ui.button("Vincular").clicked() {
                            confirmed = true;
                        }
                    } else {
                        ui.label("Mueve el control físico que quieres vincular.");
                    }
                    if ui.button("Cancelar").clicked() {
                        cancel = true;
                    }
                });
            if confirmed {
                if let Some((channel, source, _)) = self.midi_learn_candidate.take() {
                    self.midi_learn = None;
                    self.bind_midi_learn_target(target, channel, source);
                    *sync_needed = true;
                }
            }
            if cancel || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.midi_learn_candidate = None;
                self.midi_learn = None;
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        if !self.midi_links_open {
            return;
        }
        let labels: Vec<_> = self
            .project
            .midi_bindings
            .iter()
            .map(|b| self.project.automation_label(&b.target))
            .collect();
        let mut remove = None;
        let mut wb_close = false;
    egui::Window::new("Controladores MIDI").open(&mut self.midi_links_open).default_width(540.0).fl_bar(ctx, "fl_win_midi_links").show(ctx,|ui| {
        let wb = crate::ui::winbar::bar_ex(ui, "fl_win_midi_links", &"Controladores MIDI", false);
        if wb.close { wb_close = true; }
        if wb.minimized { return; }
            ui.label("Clic derecho en un control → Vincular a controlador MIDI.");
            ui.label("Con REC y reproducción en modo Canción, los controles vinculados se graban en la Playlist.");
            if labels.is_empty() {ui.label("No hay controles vinculados.");}
            egui::ScrollArea::vertical().max_height(420.0).show(ui,|ui| {
                for (i,binding) in self.project.midi_bindings.iter_mut().enumerate() {
                    ui.separator();ui.label(&labels[i]);
                    ui.horizontal_wrapped(|ui| {
                        let mut channel=binding.channel as u32+1;
                        ui.label("Canal");
                        if ui.add(egui::DragValue::new(&mut channel).range(1..=16)).changed() {binding.channel=(channel-1) as u8;*sync_needed=true;}
                        if let Some(number) = binding.nrpn {
                            ui.label(format!("NRPN {number}"));
                        } else {
                            ui.label("CC");
                            if ui.add(egui::DragValue::new(&mut binding.controller).range(0..=127)).changed() {*sync_needed=true;}
                        }
                        if ui.checkbox(&mut binding.inverted,"Invertir").changed() {*sync_needed=true;}
                        if ui.button("Quitar").clicked() {remove=Some(i);}
                    });
                    ui.horizontal(|ui| {
                        let mut minimum=binding.min*100.0;let mut maximum=binding.max*100.0;
                        ui.label("Mínimo");if ui.add(egui::DragValue::new(&mut minimum).range(0.0..=100.0).speed(0.5).suffix(" %")).changed() {binding.min=minimum/100.0;*sync_needed=true;}
                        ui.label("Máximo");if ui.add(egui::DragValue::new(&mut maximum).range(0.0..=100.0).speed(0.5).suffix(" %")).changed() {binding.max=maximum/100.0;*sync_needed=true;}
                    });
                }
            });
        });
    if wb_close { self.midi_links_open = false; }
        if let Some(i) = remove {
            self.project.midi_bindings.remove(i);
            *sync_needed = true;
        }
    }

    fn record_midi_notes(&mut self, sync_needed: &mut bool) {
        let playing = self
            .audio
            .telemetry
            .is_playing
            .load(std::sync::atomic::Ordering::Relaxed);
        let now = self.audio.telemetry.playhead_step();
        let snap = self.piano_roll_state.snap_steps;
        let notes: Vec<input::MidiNote> = self.midi.events.try_iter().collect();
        let mut bends: Vec<(i32, u8, f32, f32)> = std::mem::take(&mut *self.audio.telemetry.expression.lock());
        if !(self.recording && playing) {
            bends.clear();
        }
        let pat_len = self
            .project
            .active_pattern()
            .map(|p| p.length_steps as f32)
            .unwrap_or(16.0);
        for n in notes {
            // Las notas de control (salto de marcador, silenciado de generador) no son música: no
            // se graban en el Piano Roll. El salto de marcador en sí ya lo hace el motor de audio
            // (ver `AudioCore::jump_to_marker`); el silenciado hay que reflejarlo aquí también
            // porque esta es la única copia de `project.channels` que ve la interfaz (la del motor
            // de audio es independiente y solo vuelve a esta con el siguiente `SyncProject`).
            if self.live_midi.marker_jump_channel != 0 && n.channel + 1 == self.live_midi.marker_jump_channel {
                continue;
            }
            if self.live_midi.generator_mute_channel != 0 && n.channel + 1 == self.live_midi.generator_mute_channel {
                if n.velocity > 0.0 || self.live_midi.toggle_on_release {
                    if let Some(ch) = self
                        .project
                        .channels
                        .get_mut(usize::try_from(n.note - 60).unwrap_or(usize::MAX))
                    {
                        ch.muted = !ch.muted;
                        *sync_needed = true;
                    }
                }
                continue;
            }
            let velocity = self.live_midi.velocity_curve.apply(n.velocity);
            if velocity > 0.0 {
                // "Omni Preview": esta nota dispara el canal del Rack de su índice, no el
                // seleccionado, y siempre suena en Do4/60 (la tecla solo elige el canal, no el tono
                // dentro de él; ver `AudioCore::preview_note_on`). Sin canal en ese índice, no hay
                // nada que grabar: se resuelve ANTES de tocar `held_bend`/`held_midi`, para no
                // dejar una entrada huérfana que nunca se limpiaría al soltar la tecla.
                let omni = self.live_midi.omni_preview_channel != 0
                    && n.channel + 1 == self.live_midi.omni_preview_channel;
                let (channel_id, sounding_note) = if omni {
                    let Some(id) = usize::try_from(n.note - 60)
                        .ok()
                        .and_then(|i| self.project.channels.get(i))
                        .map(|c| c.id.clone())
                    else {
                        continue;
                    };
                    (id, 60)
                } else {
                    (self.project.selected_channel_id.clone(), n.note)
                };
                self.held_bend.insert(n.note, (now, Default::default(), sounding_note));
                let len = self
                    .project
                    .active_pattern()
                    .map(|p| p.length_steps as f32)
                    .unwrap_or(16.0);
                self.held_midi.insert(
                    n.note,
                    (
                        ui::toolbar::quantized_start(now, snap, len),
                        velocity,
                        channel_id,
                        sounding_note,
                    ),
                );
            } else if let Some((start, velocity, channel, sounding_note)) = self.held_midi.remove(&n.note) {
                let (origin, mut points, _) = self.held_bend.remove(&n.note).unwrap_or((now, Default::default(), sounding_note));
                // El motor de audio etiqueta `pending_expression` con el tono que suena de verdad
                // (ver `AudioCore::preview_note_on`), no con la tecla física: en "Omni Preview"
                // son distintos.
                for b in bends.iter().filter(|b| b.0 == sounding_note) {
                    points[(b.1 as usize).min(2)].push((b.3, b.2));
                }
                bends.retain(|b| b.0 != sounding_note);
                if self.recording && playing {
                    if let Some(id) = ui::toolbar::record_note(
                        &mut self.project,
                        &channel,
                        sounding_note,
                        start,
                        now,
                        snap,
                        velocity,
                    ) {
                        *sync_needed = true;
                        if let Some(data) = self
                            .project
                            .active_pattern_mut()
                            .and_then(|p| p.channels.get_mut(&channel))
                        {
                            for (kind, list) in points.iter().enumerate() {
                                let curve = ui::toolbar::bend_curve(list, origin, pat_len);
                                if curve.iter().any(|p| p.1 != 0.0) {
                                    match kind {
                                        0 => data.bend.insert(id, curve),
                                        1 => data.pressure.insert(id, curve),
                                        _ => data.slide.insert(id, curve),
                                    };
                                }
                            }
                        }
                    }
                }
            }
        }
        for (note, kind, value, step) in bends {
            // `note` es el tono que suena de verdad, no la tecla física (mismo motivo que arriba):
            // en "Omni Preview" buscar por tecla física nunca encontraba la entrada.
            for (_, points, sounding_note) in self.held_bend.values_mut() {
                if *sounding_note == note {
                    points[(kind as usize).min(2)].push((step, value));
                }
            }
        }
    }

    fn sync_monitor(&mut self) {
        if self.monitor_all_sent != Some(self.monitor_all) {
            self.audio.send(AudioCommand::MonitorAll(self.monitor_all));
            self.monitor_all_sent = Some(self.monitor_all);
        }
        let wanted = self.monitor_all || self.project.mixer_tracks.iter().any(|t| t.input_monitor);
        let shared = asio_shared_input();
        if !wanted && self.recorder.is_none() {
            // Bajo ASIO, `self.monitor_input` es el mismo flujo que usa `start_audio_take`
            // (ver `asio_shared_input`): no se suelta solo porque ya no haga falta escuchar,
            // se queda abierto toda la sesión.
            if !shared {
                self.monitor_input = None;
            }
            self.monitor_failed = false;
            if self.monitor_feed.take().is_some() {
                self.audio.send(AudioCommand::SetMonitor(None));
            }
            return;
        }
        if self.monitor_feed.is_none() {
            let (feed, reader) = monitor::bridge();
            self.monitor_feed = Some(feed);
            self.audio
                .send(AudioCommand::SetMonitor(Some(Box::new(reader))));
        }
        if wanted
            && self.recorder.is_none()
            && self.monitor_input.is_none()
            && !self.monitor_failed
            // Si «cierre automático» acaba de soltar la entrada, no reabrirla aquí mismo en el
            // siguiente fotograma: volvería a quedar abierta pese a haber perdido el foco.
            && !self.audio_released_for_focus
        {
            match input::Recorder::start_with_monitor(self.monitor_feed.clone(), shared) {
                Ok(input) => {
                    if let Some(warning) = &input.buffer_warning {
                        self.notice = Some(warning.clone());
                    }
                    self.monitor_input = Some(input);
                }
                Err(error) => {
                    self.monitor_failed = true;
                    self.notice = Some(format!(
                        "No se pudo monitorizar la entrada: {error}. Desactiva y activa Escuchar para volver a intentar."
                    ));
                }
            }
        }
    }

    fn start_audio_take(&mut self) {
        let shared = asio_shared_input();
        if !shared {
            self.monitor_input = None;
        }
        self.monitor_failed = false;
        if self.monitor_feed.is_none() {
            let (feed, reader) = monitor::bridge();
            self.monitor_feed = Some(feed);
            self.audio
                .send(AudioCommand::SetMonitor(Some(Box::new(reader))));
        }
        // Bajo ASIO, el flujo persistente de `self.monitor_input` (ver `asio_shared_input`) sirve
        // para todas las tomas de la sesión: abrir uno nuevo aquí recrearía los búferes de golpe y
        // silenciaría la salida que ya está sonando. Bajo WASAPI cada toma abre el suyo, como
        // siempre (`owned`, guardado luego en el propio `AudioTake`).
        let mut owned = None;
        let opened: Result<&input::Recorder, String> = if shared {
            if self.monitor_input.is_none() {
                match input::Recorder::start_with_monitor(self.monitor_feed.clone(), true) {
                    Ok(r) => self.monitor_input = Some(r),
                    Err(e) => {
                        self.hint = format!("No se pudo grabar: {e}");
                        return;
                    }
                }
            }
            Ok(self.monitor_input.as_ref().unwrap())
        } else {
            match input::Recorder::start_with_monitor(self.monitor_feed.clone(), true) {
                Ok(r) => Ok(owned.insert(r)),
                Err(e) => Err(e),
            }
        };
        // Todo lo que hace falta de `recorder` (prestado de `self.monitor_input` en modo
        // compartido) se saca aquí, antes de cualquier llamada que pida `&mut self` entero: la
        // referencia no puede seguir viva hasta `self.sync_audio()` de más abajo.
        let (channels, device_name, buffer_warning) = match opened {
            Ok(recorder) => (recorder.channels, recorder.device_name.clone(), recorder.buffer_warning.clone()),
            Err(e) => {
                self.hint = format!("No se pudo grabar: {e}");
                return;
            }
        };
        {
            let mut routes: Vec<input::RecordingRoute> = self
                .project
                .mixer_tracks
                .iter()
                .enumerate()
                .skip(1)
                .filter_map(|(m, t)| {
                    t.record_input.map(|left| input::RecordingRoute {
                        mixer_track: m,
                        left: left as usize,
                        right: t.record_stereo.then_some(left as usize + 1),
                    })
                })
                .collect();
            if routes.is_empty() {
                routes.push(input::RecordingRoute {
                    mixer_track: self.project.selected_mixer_track,
                    left: 0,
                    right: (channels > 1).then_some(1),
                });
            }
            let active = owned
                .as_ref()
                .or(self.monitor_input.as_ref())
                .expect("se acaba de abrir/reutilizar un flujo de entrada");
            if let Err(error) = active.validate_routes(&routes) {
                self.hint = error;
                return;
            }
            // Solo tras validar las rutas: si falla, el flujo persistente no debe quedar «armado»
            // con `begin_take()` acumulando muestras de una toma que nunca llegó a arrancar.
            if shared {
                active.begin_take();
            }
            let playing = self
                .audio
                .telemetry
                .is_playing
                .load(std::sync::atomic::Ordering::Relaxed);
            let was_pattern = self.project.loop_mode == LoopMode::Pattern;
            let start_step = if !was_pattern {
                self.audio.telemetry.playhead_step()
            } else {
                0.0
            };
            self.project.loop_mode = LoopMode::Song;
            self.sync_audio();
            self.audio.send(AudioCommand::SetRecording(true));
            // en modo Patrón el cabezal es local al patrón: hay que llevarlo al inicio de la canción
            if !playing || was_pattern {
                self.audio.send(AudioCommand::SeekStep(start_step));
            }
            let settings = audio_settings::Settings::load();
            self.audio.send(AudioCommand::ClickWhileRecording(settings.record_click));
            let count_in_steps = if settings.count_in_disabled {
                0.0
            } else {
                self.project.steps_per_bar() * if settings.count_in_two_bars { 2.0 } else { 1.0 }
            };
            if count_in_steps > 0.0 {
                self.audio.send(AudioCommand::SeekStep(start_step));
                self.audio.send(AudioCommand::CountIn(count_in_steps as f64));
            } else {
                self.audio.send(AudioCommand::Play);
            }
            let alignment_token = if settings.disable_recording_alignment {
                None
            } else {
                let token = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos() as u64;
                *self.audio.telemetry.recording_marker.lock() = None;
                self.audio.send(AudioCommand::MarkRecording(token));
                Some(token)
            };
            self.recorder = Some(AudioTake {
                recorder: owned,
                routes,
                offset_ms: settings.recording_offset_ms,
                alignment_token,
                start_step,
                count_in_steps,
                began: std::time::Instant::now(),
            });
            self.hint = format!("Grabando desde: {device_name} (● o ■ para terminar)");
            if let Some(warning) = buffer_warning {
                self.notice = Some(warning);
            }
        }
    }

    fn finish_audio_take(&mut self) {
        let Some(take) = self.recorder.take() else {
            return;
        };
        self.recording = false;
        self.audio.send(AudioCommand::SetRecording(false));
        self.audio.send(AudioCommand::Pause);
        let marker = *self.audio.telemetry.recording_marker.lock();
        // `take.recorder` es `None` cuando esta toma usó el flujo persistente de
        // `self.monitor_input` en vez de abrir uno propio (ver `asio_shared_input`).
        let active_recorder = take.recorder.as_ref().or(self.monitor_input.as_ref());
        let aligned = take
            .alignment_token
            .and_then(|token| marker.filter(|m| m.token == token))
            .zip(active_recorder.and_then(|r| r.first_capture_time()));
        let start = match aligned {
            Some((marker, capture)) => {
                let delta = alignment_delta_seconds(capture, marker.playback);
                self.project.shift_step_seconds(
                    marker.step,
                    delta - take.offset_ms.clamp(-2000.0, 2000.0) / 1000.0,
                )
            }
            None => self.project.shift_step_seconds(
                take.start_step,
                -take.offset_ms.clamp(-2000.0, 2000.0) / 1000.0,
            ),
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let name = format!("Grabacion_{stamp}");
        let result = match take.recorder {
            Some(owned) => owned.finish_tracks(name, &take.routes),
            None => {
                // Flujo persistente (ver arriba): sacar las muestras sin cerrarlo, para la
                // siguiente toma de la sesión.
                let rec = self
                    .monitor_input
                    .as_ref()
                    .expect("toma compartida sin flujo persistente de entrada");
                rec.validate_routes(&take.routes).and_then(|()| {
                    let (captured, dropped) = rec.end_take();
                    input::samples_to_tracks(
                        captured,
                        dropped,
                        rec.sample_rate,
                        rec.channels,
                        name,
                        &take.routes,
                    )
                })
            }
        };
        let (buffers, dropped) = match result {
            Ok(result) => result,
            Err(e) => {
                self.hint = format!("Error al grabar: {e}");
                return;
            }
        };
        let count = buffers.len();
        let mut errors = Vec::new();
        if take.alignment_token.is_some() && aligned.is_none() {
            errors.push("El dispositivo no proporcionó tiempos de grabación utilizables; se ha conservado el ajuste manual.".into());
        }
        for (mixer, mut buf) in buffers {
            // Con cuenta atrás, lo que suena antes del punto de inicio es margen para prepararse:
            // no se guarda en la toma (ni en la copia original) ni se procesa en la pista.
            let place = if take.count_in_steps > 0.0 { take.start_step } else { start.max(0.0) };
            let cut = preroll_frames((place - start).max(0.0), self.project.bpm, buf.sample_rate).min(buf.left.len());
            buf.left.drain(..cut);
            buf.right.drain(..cut.min(buf.right.len()));
            if let Err(e) = recordings_dir().and_then(|dir| {
                let path = dir.join(format!("{}.wav", buf.name));
                wav::write_wav(&path, buf.sample_rate, &buf.left, &buf.right, wav::Depth::Float32)
            }) {
                errors.push(e);
            }
            let id = format!("smp_{}", self.project.alloc_id());
            self.project
                .samples
                .insert(id.clone(), std::sync::Arc::new(buf));
            self.project.add_recorded_clip(&id, place, mixer);
            // Cada toma queda en su propia pista de la Playlist y todas suenan a la vez (sin agruparlas en tomas)
        }
        self.check_changes = true;
        self.windows.playlist = true;
        self.sync_audio();
        self.hint = format!("Grabación terminada: {count} pistas añadidas a la Playlist. Doble clic en una toma para recortarla");
        if dropped > 0 {
            errors.push(format!("Se perdieron {dropped} fotogramas de entrada. Los huecos se han rellenado con silencio para conservar la sincronización."));
        }
        if !errors.is_empty() {
            self.notice = Some(errors.join("\n"));
        }
    }

    /// El flujo de entrada que hay que leer ahora mismo (nivel, forma de onda, xruns...): el de
    /// la toma en curso si tiene uno propio, si no el persistente de `self.monitor_input` (toma
    /// compartida bajo ASIO, o monitorización sin grabar — ver `asio_shared_input`).
    fn active_recorder(&self) -> Option<&input::Recorder> {
        self.recorder
            .as_ref()
            .and_then(|t| t.recorder.as_ref())
            .or(self.monitor_input.as_ref())
    }

    fn open_project(&mut self, path: &std::path::Path, keep_path: bool) -> bool {
        match files::load_project(path) {
            Ok(project) => {
                self.replace_project(project, keep_path.then(|| path.to_path_buf()));
                if keep_path {
                    files::add_recent(&files::config_dir(), &mut self.recent, path);
                } else {
                    // un autoguardado recuperado aún no está en ningún archivo del usuario
                    self.history.mark_unsaved();
                }
                self.hint = format!(
                    "Proyecto abierto: {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                );
                true
            }
            Err(e) => {
                self.hint = format!("Error al abrir: {e}");
                false
            }
        }
    }

    fn save_new_version(&mut self) {
        let Some(current) = self.project_path.clone() else {
            self.save(true);
            return;
        };
        let path = match files::next_version_path(&current) {
            Ok(path) => path,
            Err(error) => {
                self.notice = Some(error);
                return;
            }
        };
        self.plugins.capture_states(&mut self.project);
        match files::save_project(&self.project, &path) {
            Ok(()) => {
                self.project_path = Some(path.clone());
                self.history.mark_saved(&self.project);
                files::add_recent(&files::config_dir(), &mut self.recent, &path);
                self.hint = format!("Nueva versión guardada: {}", path.display());
            }
            Err(error) => {
                self.notice = Some(format!("No se pudo guardar la nueva versión: {error}"))
            }
        }
    }

    fn draw_guide(&mut self, ctx: &egui::Context) {
        if !self.guide_open {
            return;
        }
        let mut open = true;
        let mut start_voice = false;
        let mut wb_close = false;
    egui::Window::new("Guía rápida")
            .open(&mut open)
            .default_width(470.0)
            .collapsible(false)
            .fl_bar(ctx, "fl_win_guide").show(ctx, |ui| {
        let wb = crate::ui::winbar::bar_ex(ui, "fl_win_guide", &"Guía rápida", false);
        if wb.close { wb_close = true; }
        if wb.minimized { return; }
                ui.heading("Grabar una voz");
                for step in [
                    "1. PLANTILLAS > «Grabar voz». Crea una inserción «Voz» con EQ, compresor y un toque de reverb, y una pista de la Playlist lista para recibir la grabación.",
                    "2. Clic derecho en el botón rojo ●: elige tu micrófono por su nombre. Si usas auriculares, marca «Escuchar la entrada» para oírte en directo. La barra verde junto al botón muestra el nivel: que no llegue al rojo.",
                    "3. Pulsa ● (o la tecla R) para grabar y ■ para parar. Se dibuja la onda mientras grabas.",
                    "4. Graba otra vez encima: aparecen «Toma 1», «Toma 2»… y suena la última. Pulsa ■ antes de cada toma para volver al principio.",
                    "5. Elige tomas: selecciona un clip, «Usar esta toma». Con la tijera ✂ cortas y eliges trozos de distintas tomas.",
                    "6. Doble clic en un clip de audio: recortar, ganancia, normalizar, fundidos, invertir.",
                    "7. ARCHIVO > Guardar (Ctrl+S) y exportar cuando termines.",
                ] {
                    ui.label(step);
                    ui.add_space(2.0);
                }
                ui.separator();
                ui.heading("Atajos útiles");
                ui.label("Espacio: reproducir / parar · R: grabar · F5-F9: ventanas · Ctrl+Z: deshacer · Clic derecho en una pista de la Playlist (cuadradito de color): grabar en esa pista.");
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Abrir la plantilla «Grabar voz»").clicked() {
                        start_voice = true;
                    }
                    ui.label(egui::RichText::new("Esta guía está siempre en OPCIONES > Guía rápida").weak());
                });
            });
    if wb_close { open = false; }
        if start_voice {
            self.queued = Some(ToolbarAction::LoadPreset("Grabar voz"));
            open = false;
        }
        if !open {
            self.guide_open = false;
            let mut settings = audio_settings::Settings::load();
            if !settings.guide_seen {
                settings.guide_seen = true;
                let _ = settings.save();
            }
        }
    }

    /// Ayuda > Acerca de Rustbeat: nombre, versión y autoría
    fn draw_about(&mut self, ctx: &egui::Context) {
        if !self.about_open {
            return;
        }
        egui::Window::new("Acerca de Rustbeat")
            .open(&mut self.about_open)
            .collapsible(false)
            .resizable(false)
            .default_width(320.0)
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(6.0);
                    ui.heading("Rustbeat");
                    ui.label(format!("Versión {}", env!("CARGO_PKG_VERSION")));
                    ui.label("Estación de trabajo de audio digital");
                    ui.add_space(10.0);
                    ui.label("Creado por");
                    ui.label(egui::RichText::new(env!("CARGO_PKG_AUTHORS")).strong().size(16.0));
                    ui.add_space(6.0);
                    ui.label(format!("© 2026 {} · Licencia MIT", env!("CARGO_PKG_AUTHORS")));
                    ui.add_space(6.0);
                });
            });
    }

    /// Ayuda > Activar licencia: pegar la licencia que da el creador de licencias
    fn draw_license(&mut self, ctx: &egui::Context) {
        if !self.license_open {
            return;
        }
        let status = license::load();
        egui::Window::new("Activar licencia")
            .open(&mut self.license_open)
            .collapsible(false)
            .resizable(false)
            .default_width(420.0)
            .show(ctx, |ui| {
                match &status {
                    Some(s) => {
                        let text = match s.expires {
                            None => "Licencia activa, sin caducidad.".to_string(),
                            Some(exp) => {
                                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
                                format!("Licencia activa: quedan {} días.", (exp.saturating_sub(now)) / 86400)
                            }
                        };
                        ui.colored_label(crate::ui::theme::FL_GREEN, text);
                    }
                    None => {
                        ui.label("Versión de prueba: sin licencia activa no se puede exportar.");
                    }
                }
                ui.add_space(8.0);
                ui.label("Pega aquí tu licencia:");
                ui.text_edit_multiline(&mut self.license_input);
                if ui.button("Activar").clicked() {
                    match license::save(self.license_input.trim()) {
                        Ok(_) => {
                            self.license_message = "Licencia activada.".into();
                            self.license_input.clear();
                        }
                        Err(e) => self.license_message = format!("No es válida: {e}"),
                    }
                }
                if !self.license_message.is_empty() {
                    ui.label(&self.license_message);
                }
            });
    }

    fn draw_project_info(&mut self, ctx: &egui::Context, sync_needed: &mut bool) {
        if !self.project_info_open {
            return;
        }
        let mut wb_close = false;
    egui::Window::new("Información del proyecto — F11")
            .open(&mut self.project_info_open)
            .default_width(430.0)
            .fl_bar(ctx, "fl_win_project_info").show(ctx, |ui| {
        let wb = crate::ui::winbar::bar_ex(ui, "fl_win_project_info", &"Información del proyecto — F11", false);
        if wb.close { wb_close = true; }
        if wb.minimized { return; }
                for (label, value) in [
                    ("Título", &mut self.project.name),
                    ("Autor", &mut self.project.metadata.author),
                    ("Género", &mut self.project.metadata.genre),
                    ("Enlace", &mut self.project.metadata.url),
                ] {
                    ui.label(label);
                    if ui.text_edit_singleline(value).changed() {
                        *sync_needed = true;
                    }
                }
                ui.label("Notas del proyecto");
                if ui
                    .add(
                        egui::TextEdit::multiline(&mut self.project.metadata.comments)
                            .desired_rows(6)
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    *sync_needed = true;
                }
            });
    if wb_close { self.project_info_open = false; }
    }

    fn save(&mut self, ask: bool) -> bool {
        let imported_flp = self.project.flp_source.is_some();
        let path = match self.project_path.clone().filter(|_| !ask) {
            Some(p) => Some(p),
            None => rfd::FileDialog::new()
                .set_file_name(format!(
                    "{}.{}",
                    self.project.name.replace(' ', "_"),
                    if imported_flp { "flp" } else { "flrs" }
                ))
                .add_filter(
                    if imported_flp { "Proyecto FL Studio" } else { "Proyecto Rustbeat" },
                    if imported_flp { &["flp"] } else { &["flrs", "json"] },
                )
                .save_file(),
        };
        let Some(path) = path else { return false };
        self.plugins.capture_states(&mut self.project);
        match files::save_project(&self.project, &path) {
            Ok(()) => {
                self.hint = format!(
                    "Proyecto guardado: {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                );
                files::add_recent(&files::config_dir(), &mut self.recent, &path);
                self.project_path = Some(path);
                self.history.mark_saved(&self.project);
                true
            }
            Err(e) => {
                self.hint = format!("Error al guardar: {e}");
                false
            }
        }
    }

    /// Hay algo sin guardar que todavía no está en ninguna copia automática
    fn needs_autosave(&self) -> bool {
        self.history.is_modified(&self.project)
            && !self
                .last_autosaved
                .as_ref()
                .is_some_and(|p| p.same_content(&self.project))
    }

    fn next_autosave_path(&mut self) -> std::path::PathBuf {
        let path = files::autosave_file(&files::config_dir(), self.session, self.autosave_count);
        self.autosave_count += 1;
        path
    }

    /// Cada 2 minutos si hubo cambios; escribe en otro hilo para no cortar la interfaz.
    fn autosave_if_due(&mut self) {
        if self.last_autosave.elapsed().as_secs() < 120 {
            return;
        }
        self.last_autosave = std::time::Instant::now();
        self.autosaves = files::list_autosaves(&files::config_dir());
        if !self.needs_autosave() {
            return;
        }
        let path = self.next_autosave_path();
        self.plugins.capture_states(&mut self.project);
        let snapshot = self.project.clone();
        self.last_autosaved = Some(snapshot.clone());
        std::thread::spawn(move || match files::save_project(&snapshot, &path) {
            Ok(()) => files::prune_autosaves(&files::config_dir()),
            Err(e) => eprintln!("Autoguardado fallido: {e}"),
        });
    }

    fn file_shortcuts(&mut self, ctx: &egui::Context) -> Option<ToolbarAction> {
        // en un cuadro de texto, Ctrl+Z deshace el texto, no el proyecto
        let typing = ctx.wants_keyboard_input();
        ctx.input_mut(|i| {
use egui::{Key, Modifiers};
            // consume_key mira las teclas que acompañan a cada pulsación, aunque Ctrl ya se haya soltado
            if !typing
                && (i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                    || i.consume_key(Modifiers::COMMAND, Key::Y))
            {
                return Some(ToolbarAction::Redo);
            }
            if !typing && i.consume_key(Modifiers::COMMAND, Key::Z) {
                return Some(ToolbarAction::Undo);
            }
            if !typing && i.consume_key(Modifiers::NONE, Key::F10) {
                Some(ToolbarAction::AudioSettings)
            } else if !typing && i.consume_key(Modifiers::COMMAND, Key::R) {
                Some(ToolbarAction::ExportWavSong)
            } else if !typing && i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::M) {
                Some(ToolbarAction::ExportMidi)
            } else if !typing && i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::H) {
                Some(ToolbarAction::ResetWindowLayout)
            } else if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::S) {
                Some(ToolbarAction::SaveProjectAs)
            } else if i.consume_key(Modifiers::COMMAND, Key::S) {
                Some(ToolbarAction::SaveProject)
            } else if i.consume_key(Modifiers::COMMAND, Key::O) {
                Some(ToolbarAction::OpenProject)
            } else if i.consume_key(Modifiers::COMMAND | Modifiers::ALT, Key::N) {
                Some(ToolbarAction::NewProject)
            } else if i.consume_key(Modifiers::COMMAND, Key::N) {
                Some(ToolbarAction::SaveNewVersion)
            } else if !typing && i.consume_key(Modifiers::NONE, Key::F11) {
                Some(ToolbarAction::ProjectInfo)
            } else {
                None
            }
        })
    }

    // ponytail: winit no entrega archivos soltados en Wayland; allí queda el botón "Importar audio"
    fn dropped_files(&mut self, ctx: &egui::Context, _sync_needed: &mut bool) {
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        for path in dropped {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            match ext.as_str() {
                "flrs" | "flp" => {
                    self.dropped_project = Some(path);
                    self.queued = Some(ToolbarAction::OpenDropped);
                }
                _ => {
                    formats::load_audio_async(path.clone(), ctx.clone());
                    self.hint = format!("Cargando {}…", path.display());
                }
            }
        }
    }

    fn import_flp(&mut self, path: &std::path::Path, samples: Option<&std::path::Path>) -> bool {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let folder = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let result = std::fs::read(path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| flp::import(&bytes, &folder, samples, &name));
        match result {
            Ok(report) => {
                self.replace_project(report.project, Some(path.to_path_buf()));
                files::add_recent(&files::config_dir(), &mut self.recent, path);
                self.hint = "Proyecto de FL Studio abierto en modo FLP".into();
                self.flp_missing = (report.missing_samples > 0).then(|| path.to_path_buf());
                self.notice = Some(report.summary);
                true
            }
            Err(e) => {
                self.hint = format!("Error al importar .flp: {e}");
                false
            }
        }
    }

    fn draw_notice(&mut self, ctx: &egui::Context) {
        let Some(text) = &self.notice else { return };
        let offer_folder = self.flp_missing.is_some();
        let modal = egui::Modal::new(egui::Id::new("fl_notice")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading("Aviso");
            ui.label(text);
            let mut choose = false;
            let mut close = false;
            ui.horizontal(|ui| {
                if offer_folder {
                    choose = ui.button("Buscar audios en otra carpeta...").clicked();
                }
                close = ui.button("Entendido").clicked();
            });
            (choose, close)
        });
        let (choose, close) = modal.inner;
        if choose {
            if let (Some(flp), Some(folder)) = (
                self.flp_missing.clone(),
                rfd::FileDialog::new().pick_folder(),
            ) {
                if self.import_flp(&flp, Some(&folder)) {
                    self.sync_audio();
                }
            }
        } else if close || modal.should_close() {
            self.notice = None;
            self.flp_missing = None;
        }
    }

    fn open_export(&mut self, mode: LoopMode) {
        if license::load().is_none() {
            self.license_open = true;
            self.license_message = "Versión de prueba: activa una licencia (Ayuda > Activar licencia) para poder exportar.".into();
            self.hint = self.license_message.clone();
            return;
        }
        self.export_dialog = Some(export::Options {
            mode,
            format: export::Format::Wav16,
            sample_rate: 44100,
            stems: false,
            multichannel: false, only: 0,
            resampling_quality: audio_settings::Settings::load().resampling_quality,
        });
    }

    /// Congelar una pista renderiza la canción: se hace en otro hilo con una copia del proyecto
    /// Añade al Channel Rack las muestras que terminaron de decodificarse en segundo plano
    fn poll_imports(&mut self, sync_needed: &mut bool) {
        for (path, result) in formats::take_imports() {
            match result {
                Ok(buf) => {
                    let id = format!("smp_{}", self.project.alloc_id());
                    self.project.add_channel_sampler(id, std::sync::Arc::new(buf));
                    *sync_needed = true;
                    self.hint = format!("Muestra cargada: {}", path.display());
                }
                Err(e) => self.hint = format!("No se pudo importar: {e}"),
            }
        }
    }

    fn poll_freeze(&mut self, ctx: &egui::Context, sync_needed: &mut bool) {
        if self.freeze_job.is_none() {
            let id = egui::Id::new("freeze_request");
            if let Some(idx) = ctx.data_mut(|d| d.remove_temp::<usize>(id)) {
                let snapshot = self.project.clone();
                let resampling_quality = audio_settings::Settings::load().resampling_quality;
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(edit::freeze_render(&snapshot, idx, resampling_quality));
                });
                self.freeze_job = Some(rx);
                self.hint = "Congelando pista… (puedes seguir trabajando)".into();
            }
        }
        if let Some(job) = &self.freeze_job {
            match job.try_recv() {
                Ok(result) => {
                    self.freeze_job = None;
                    self.hint = match result.and_then(|f| edit::freeze_apply(&mut self.project, f)) {
                        Ok(()) => {
                            *sync_needed = true;
                            "Pista congelada: clip nuevo en la Playlist (clic derecho en la cabecera para descongelar)".into()
                        }
                        Err(e) => format!("No se pudo congelar: {e}"),
                    };
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.freeze_job = None;
                    self.hint = "La congelación se interrumpió".into();
                }
            }
        }
    }

    fn draw_export(&mut self, ctx: &egui::Context) {
        if let Some(job) = &self.export_job {
            if let Ok(result) = job.try_recv() {
                self.hint = result.unwrap_or_else(|e| format!("Error al exportar: {e}"));
                self.export_job = None;
                if self.live_midi.send_all_notes_off {
                    if let Some(sync) = &self.master_sync {
                        sync.send_all_notes_off();
                    }
                }
            }
        }
        let Some(mut options) = self.export_dialog else {
            return;
        };
        let busy = self.export_job.is_some();
        let (mut start, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::new("fl_export")).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading(if options.mode == LoopMode::Song {
                "Exportar canción"
            } else {
                "Exportar patrón"
            });
            ui.horizontal(|ui| {
                ui.label("Formato:");
                egui::ComboBox::from_id_salt("export_format")
                    .selected_text(options.format.label())
                    .width(210.0)
                    .show_ui(ui, |ui| {
                        for format in export::Format::ALL {
                            ui.selectable_value(&mut options.format, format, format.label());
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.label("Frecuencia:");
                for (rate, label) in [(44100, "44,1 kHz"), (48000, "48 kHz"), (96000, "96 kHz")] {
                    // el códec MP3 no admite 96 kHz
                    let allowed = !(options.format == export::Format::Mp3 && rate > 48000);
                    if !allowed && options.sample_rate == rate {
                        options.sample_rate = 48000;
                    }
                    ui.add_enabled_ui(allowed, |ui| {
                        ui.selectable_value(&mut options.sample_rate, rate, label)
                    });
                }
            });
            egui::CollapsingHeader::new(if options.only == 0 {
                "Inserciones a exportar: todas".to_string()
            } else {
                format!("Inserciones a exportar: {}", options.only.count_ones())
            })
            .id_salt("export_tracks")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.small_button("Todas").clicked() {
                        options.only = 0;
                    }
                    ui.label("(marca una o varias para exportar solo esas)");
                });
                egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                    for i in 1..self.project.mixer_shown().min(128) {
                        let mut on = options.only >> i & 1 == 1;
                        let name = self.project.mixer_tracks.get(i).map(|t| t.name.as_str()).unwrap_or("");
                        if ui.checkbox(&mut on, format!("{i}  {name}")).changed() {
                            options.only ^= 1u128 << i;
                        }
                    }
                });
            });
            ui.checkbox(
                &mut options.stems,
                "Pistas por separado (un archivo por inserción)",
            );
            let wav = matches!(options.format, export::Format::Wav16 | export::Format::Wav24 | export::Format::Wav32);
            ui.add_enabled(
                options.stems && wav,
                egui::Checkbox::new(&mut options.multichannel, "…en un solo WAV multicanal (un par de canales por inserción)"),
            );
            ui.horizontal(|ui| {
                start = ui
                    .add_enabled(!busy, egui::Button::new("Exportar..."))
                    .clicked();
                cancel = ui.button("Cancelar").clicked();
                if busy {
                    ui.label("Hay una exportación en curso");
                }
            });
        });
        self.export_dialog = Some(options);
        if cancel || modal.should_close() {
            self.export_dialog = None;
        } else if start {
            self.export_dialog = None;
            let extension = options.format.extension();
            let Some(path) = rfd::FileDialog::new()
                .set_file_name(format!(
                    "{}.{extension}",
                    export::safe_name(&self.project.name)
                ))
                .add_filter(options.format.label(), &[extension])
                .save_file()
            else {
                return;
            };
            let path = path.with_extension(extension);
            self.plugins.capture_states(&mut self.project);
            let project = self.project.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            self.export_job = Some(rx);
            self.hint = "Exportando...".into();
            std::thread::spawn(move || {
                let result = export::export(&project, &path, options)
                    .map(|n| format!("Exportado: {} ({n} archivos)", path.display()));
                let _ = tx.send(result);
            });
        }
    }

    /// Nombre del plugin al que se refiere `target` (para volver a abrir su ventana tras
    /// `restart_audio`, ver más abajo): el mismo texto que ya se guarda junto al `Target` al
    /// pedir abrir la ventana por primera vez (ver `ui::plugins::params`).
    fn plugin_name_for(&self, target: &clap_host::Target) -> Option<String> {
        match target {
            clap_host::Target::Effect(fx_id, _) => self
                .project
                .mixer_tracks
                .iter()
                .flat_map(|t| &t.effects)
                .find(|e| e.id == *fx_id)
                .and_then(|e| e.plugin.as_ref())
                .map(|p| p.name.clone()),
            clap_host::Target::Instrument(channel_id, _) => self
                .project
                .channels
                .iter()
                .find(|c| &c.id == channel_id)
                .and_then(|c| match &c.instrument {
                    model::ChannelInstrument::Clap(p) => Some(p.name.clone()),
                    _ => None,
                }),
        }
    }

    /// Reabre el motor de audio con la configuración guardada (dispositivo, par de salidas, frecuencia, búfer)
    fn restart_audio(&mut self) {
        if self.recorder.is_some() {
            self.notice = Some("Configuración guardada. Detén la grabación y vuelve a guardar para aplicarla ahora.".into());
            return;
        }
        self.audio.send(AudioCommand::Stop);
        self.plugins.capture_states(&mut self.project);
        // `reset()` cierra sin más la ventana de cualquier editor abierto: si el usuario acaba
        // de volver haciendo clic justo en esa ventana (ver `handle_auto_close`), destruirla
        // ahora sería soltársela en la cara. Guardar a qué se refería para reabrirla después.
        let reopen_editor = self
            .plugins
            .window_open()
            .cloned()
            .and_then(|target| self.plugin_name_for(&target).map(|name| (target, name)));
        self.plugins.reset();
        self.monitor_input = None;
        self.monitor_feed = None;
        self.monitor_failed = false;
        // Suelta primero el hilo de sincronización maestra: lee de `self.audio.telemetry`, y el
        // `AudioEngineHandle` de más abajo crea uno nuevo. Sin esto, con los ajustes de
        // sincronización sin cambiar, `apply_live_midi_settings` no lo tocaría y se quedaría
        // leyendo para siempre la telemetría del motor de audio ya muerto.
        self.master_sync = None;
        self.audio.stop();
        self.audio = AudioEngineHandle::start(self.project.clone());
        let settings = audio_settings::Settings::load();
        self.monitor_all = settings.monitor_input;
        self.auto_close_enabled = settings.auto_close;
        self.audio_released_for_focus = false;
        self.monitor_all_sent = None;
        self.apply_live_midi_settings(settings.midi);
        self.sync_audio();
        if let Some((target, name)) = reopen_editor {
            if let Err(e) = self.plugins.open_window(target, &name) {
                self.notice = Some(format!("{name}: {e}"));
            }
        }
        self.hint = format!("Audio reiniciado: {}", self.audio.telemetry.audio_device_name.lock());
    }

    /// «Cierre automático»: suelta el dispositivo cuando el foco real del sistema operativo se va
    /// de verdad a otro programa (nunca mientras se reproduce o se graba) y lo reabre al
    /// recuperarlo. Se mira cada fotograma (no por eventos sueltos de la ventana principal, que
    /// no llegan si el foco se va directamente del editor de un plugin a otra app sin pasar por
    /// la principal) y con un pequeño margen de espera para no reaccionar a estados pasajeros
    /// (abrir el propio editor de un plugin también hace que la principal pierda el foco un
    /// instante).
    fn handle_auto_close(&mut self, ctx: &egui::Context) {
        if !self.auto_close_enabled {
            self.unfocused_since = None;
            return;
        }
        let main_focused = ctx.input(|i| i.focused);
        let foreground_is_ours = match crate::focus::foreground() {
            crate::focus::Foreground::Pid(pid) => Some(self.plugins.is_our_window(pid)),
            crate::focus::Foreground::NotOurs => Some(false),
            crate::focus::Foreground::Unknown => None,
        };
        let ours = is_window_focus_ours(
            main_focused,
            foreground_is_ours,
            self.plugins.has_open_window(),
            self.audio_released_for_focus,
        );
        if ours {
            self.unfocused_since = None;
            if self.audio_released_for_focus {
                self.restart_audio();
                // `restart_audio` siempre arranca con el cabezal a 0: recuperar dónde estaba
                // antes de soltar el audio, o un pausado/buscado a mitad de canción se pierde.
                if let Some(step) = self.auto_close_resume_step.take() {
                    self.audio.send(AudioCommand::SeekStep(step));
                }
            }
            return;
        }
        let playing = self.audio.telemetry.is_playing.load(std::sync::atomic::Ordering::Relaxed);
        if playing || self.recorder.is_some() || self.audio_released_for_focus {
            return;
        }
        let since = *self.unfocused_since.get_or_insert_with(std::time::Instant::now);
        if since.elapsed() < FOCUS_RELEASE_DEBOUNCE {
            return;
        }
        // Mismo cuidado que `restart_audio`: guardar los cambios de los plugins y soltar también
        // la entrada de monitorización, no solo la salida, o se queda un dispositivo de entrada
        // abierto sin motivo mientras el audio está suelto.
        self.plugins.capture_states(&mut self.project);
        self.auto_close_resume_step = Some(self.audio.telemetry.playhead_step());
        self.monitor_input = None;
        self.monitor_feed = None;
        // Igual que en `restart_audio`: suelta el hilo de sincronización maestra antes de soltar
        // el audio, no después. Aquí nunca se llega con el transporte sonando (el guard de arriba
        // ya ha vuelto), pero dejar el hilo vivo mientras el audio está suelto solo retendría de
        // balde el `Arc<AudioTelemetry>` del motor que se acaba de apagar.
        self.master_sync = None;
        self.audio.stop();
        self.audio_released_for_focus = true;
        self.hint = "Audio soltado: la ventana perdió el foco (cierre automático)".into();
    }

    fn sync_audio(&mut self) {
        self.plugins
            .forget_replaced(&self.project.mixer_tracks, &self.project.channels);
        let (instruments, mut errors_instruments) = self
            .plugins
            .missing_instruments(&self.project.channels, self.audio.sample_rate);
        for (channel, instrument) in instruments {
            self.audio
                .send(AudioCommand::AddInstrument(channel, Box::new(instrument)));
        }
        let (processors, mut errors) = self
            .plugins
            .missing(&self.project.mixer_tracks, self.audio.sample_rate);
        for (fx_id, processor) in processors {
            self.audio
                .send(AudioCommand::AddPlugin(fx_id, Box::new(processor)));
        }
        errors.append(&mut errors_instruments);
        if !errors.is_empty() {
            self.notice = Some(format!(
                "Plugins no disponibles (no suenan):\n{}",
                errors.join("\n")
            ));
        }
        self.audio
            .send(AudioCommand::SyncProject(Box::new(self.project.clone())));
    }
}

impl eframe::App for FlRustStudioApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.plugins.close_window();
        // red de seguridad aunque se haya elegido «No guardar»
        if self.needs_autosave() {
            let path = self.next_autosave_path();
            self.plugins.capture_states(&mut self.project);
            if files::save_project(&self.project, &path).is_ok() {
                files::prune_autosaves(&files::config_dir());
            }
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Una sola vez: `apply_fl_theme` recarga una fuente de disco (`add_symbol_font`) y
        // reconstruye el estilo entero; hacerlo cada frame sería caro para nada, el estilo ya
        // se queda puesto una vez aplicado.
        if !self.theme_applied {
            apply_fl_theme(ctx);
            self.apply_general_settings(ctx, &audio_settings::Settings::load().general);
            self.theme_applied = true;
        }
        #[cfg(debug_assertions)]
        debug_screenshot_step(ctx, self);
        self.handle_auto_close(ctx);
        let dropped_samples = self.active_recorder().map(|r| r.dropped_now()).unwrap_or(0);
        let input_sample_rate = self.active_recorder().map(|r| r.sample_rate);
        let input_xruns = self.active_recorder().map(|r| r.xruns_now()).unwrap_or(0);
        if let Some(dialog) = &mut self.audio_settings {
            let live = audio_settings::LiveTelemetry {
                output_buffer_frames: self
                    .audio
                    .telemetry
                    .buffer_frames
                    .load(std::sync::atomic::Ordering::Relaxed),
                input_buffer_frames: self
                    .monitor_feed
                    .as_ref()
                    .map(|f| f.last_input_block())
                    .unwrap_or(0),
                monitor_queue_frames: self
                    .audio
                    .telemetry
                    .monitor_queue_frames
                    .load(std::sync::atomic::Ordering::Relaxed),
                input_sample_rate,
                monitor_lost_frames: self
                    .audio
                    .telemetry
                    .monitor_lost_frames
                    .load(std::sync::atomic::Ordering::Relaxed),
                dropped_samples,
                output_sample_rate: self.audio.sample_rate as u32,
                output_xruns: self
                    .audio
                    .telemetry
                    .xruns
                    .load(std::sync::atomic::Ordering::Relaxed),
                input_xruns,
                output_stream_errors: self
                    .audio
                    .telemetry
                    .stream_errors
                    .load(std::sync::atomic::Ordering::Relaxed),
                compensation_frames: self
                    .audio
                    .telemetry
                    .compensation_frames
                    .load(std::sync::atomic::Ordering::Relaxed),
                compensation_limited: self
                    .audio
                    .telemetry
                    .compensation_limited
                    .load(std::sync::atomic::Ordering::Relaxed),
                priority_status: self
                    .audio
                    .telemetry
                    .priority_status
                    .load(std::sync::atomic::Ordering::Relaxed),
                safe_overload_active: self
                    .audio
                    .telemetry
                    .safe_overload_active
                    .load(std::sync::atomic::Ordering::Relaxed),
                asio_active: self
                    .audio
                    .telemetry
                    .using_asio
                    .load(std::sync::atomic::Ordering::Relaxed),
            };
            if !dialog.show(
                ctx,
                &self.audio.telemetry.audio_device_name.lock(),
                live,
                &self.midi.ports,
                &self.midi.failed_ports,
                &self.midi.disabled_ports,
                &self.external_sync_status,
            ) {
                self.audio_settings = None;
            }
        }
        if self.audio_settings.as_mut().is_some_and(|d| d.take_saved()) {
            self.restart_audio();
        }
        if self
            .audio_settings
            .as_mut()
            .is_some_and(|d| d.take_midi_changed())
        {
            let settings = audio_settings::Settings::load().midi;
            self.apply_live_midi_settings(settings);
        }
        if self
            .audio_settings
            .as_mut()
            .is_some_and(|d| d.take_general_changed())
        {
            let settings = audio_settings::Settings::load().general;
            self.apply_general_settings(ctx, &settings);
        }

        let is_playing = self
            .audio
            .telemetry
            .is_playing
            .load(std::sync::atomic::Ordering::Relaxed);
        let live_input = self.recorder.is_some()
            || self.monitor_input.is_some()
            || !self.held_midi.is_empty()
            || !self.held_piano_keys.is_empty()
            || self.live_midi.external_sync_device.is_some();
        let repaint_ms = if live_input {
            16
        } else if is_playing {
            33
        } else {
            250
        };
        ctx.request_repaint_after(std::time::Duration::from_millis(repaint_ms));

        let mut sync_needed = false;
        let mut undo_req = false;
        let mut redo_req = false;
        self.handle_close_request(ctx);

        self.record_midi_notes(&mut sync_needed);
        self.midi_control_events(&mut sync_needed);
        self.external_midi_sync_events(&mut sync_needed);
        // Si se detiene la reproducción mientras se graba, se cierra la toma
        let stopped = !self
            .audio
            .telemetry
            .is_playing
            .load(std::sync::atomic::Ordering::Relaxed);
        if stopped
            && self
                .recorder
                .as_ref()
                .is_some_and(|t| t.began.elapsed().as_millis() > 400)
        {
            self.finish_audio_take();
        }

        // Mientras suena la canción, los controles se mueven con la automatización (sin deshacer ni reenviar)
        if !stopped && self.project.loop_mode == LoopMode::Song {
            let step = self.audio.telemetry.playhead_step();
            self.project.apply_automation(step);
            self.history.absorb_automation(step);
        }

        // La automatización cambia valores solo en el motor: al parar se restauran los del proyecto
        if self.was_playing && stopped {
            self.sync_audio();
        }
        self.was_playing = !stopped;

        if ctx.input(|i| i.key_pressed(egui::Key::F12)) {
            self.windows.hide_all();
            self.plugins.close_window();
            self.project_info_open = false;
            self.midi_links_open = false;
            self.midi_learn = None;
            self.audio_settings = None;
            self.eq_window.0 = None;
        }
        let shortcut = self.file_shortcuts(ctx);
        self.dropped_files(ctx, &mut sync_needed);

        handle_global_shortcuts(
            ctx,
            &mut self.project,
            &self.audio,
            &mut self.windows,
            &mut self.typing_piano,
            &mut self.recording,
            &mut self.held_piano_keys,
            self.piano_roll_state.snap_steps,
            &mut sync_needed,
        );

        // El botón ● (o R) graba el audio de la entrada elegida: el flag y la toma van juntos
        if self.recording && self.recorder.is_none() {
            self.start_audio_take();
            if self.recorder.is_none() {
                self.recording = false;
            }
        } else if !self.recording && self.recorder.is_some() {
            self.finish_audio_take();
        }

        let level = self.active_recorder().map(|r| r.level());
        let preview = self
            .recorder
            .as_ref()
            .zip(self.active_recorder())
            .map(|(t, r)| (t.start_step, r.peaks(), r.sample_rate));
        ctx.data_mut(|d| match preview {
            Some(v) => d.insert_temp(egui::Id::new("rec_preview"), v),
            None => d.remove::<(f32, std::sync::Arc<parking_lot::Mutex<Vec<f32>>>, u32)>(egui::Id::new("rec_preview")),
        });
        ctx.data_mut(|d| match level {
            Some(l) => d.insert_temp(egui::Id::new("input_level"), l),
            None => d.remove::<f32>(egui::Id::new("input_level")),
        });
        if let Some(choice) = ctx.data_mut(|d| {
            let id = egui::Id::new("input_device_request");
            let v = d.get_temp::<Option<String>>(id);
            d.remove::<Option<String>>(id);
            v
        }) {
            let mut settings = audio_settings::Settings::load();
            settings.input_device = choice.clone();
            self.hint = match settings.save() {
                Ok(()) => format!("Entrada de grabación: {}", choice.as_deref().unwrap_or("predeterminada del sistema")),
                Err(e) => format!("No se pudo guardar la entrada: {e}"),
            };
        }
        let toolbar_action = draw_toolbar(
            ctx,
            &mut self.project,
            &self.audio,
            &mut self.windows,
            &mut self.typing_piano,
            &mut self.recording,
            self.history.can_undo(),
            self.history.can_redo(),
            &mut self.hint,
            &mut self.tap_times,
            &mut sync_needed,
            &self.midi.ports,
            self.recorder.is_some(),
            &self.recent,
            &self.autosaves,
        );

        let requested = self.queued.take().or(shortcut).unwrap_or(toolbar_action);
        match self.guard(requested) {
            ToolbarAction::None => {}
            ToolbarAction::Undo => undo_req = true,
            ToolbarAction::Redo => redo_req = true,
            ToolbarAction::AudioSettings => {
                self.audio_settings = Some(audio_settings::Dialog::new());
            }
            ToolbarAction::SaveNewVersion => self.save_new_version(),
            ToolbarAction::ProjectInfo => self.project_info_open = !self.project_info_open,
            ToolbarAction::Guide => self.guide_open = !self.guide_open,
            ToolbarAction::About => self.about_open = !self.about_open,
            ToolbarAction::License => self.license_open = !self.license_open,
            ToolbarAction::MidiLinks => self.midi_links_open = true,
            ToolbarAction::RescanMidi => {
                let midi_settings = audio_settings::Settings::load().midi;
                self.midi.rescan(
                    self.audio.tx.clone(),
                    &midi_settings.input_enabled,
                    midi_settings.external_sync_device.as_deref(),
                );
                self.hint = format!("Entradas MIDI conectadas: {}", self.midi.ports.len());
            }
            ToolbarAction::ReloadPlugins => {
                let n = self.plugins.reload_dead();
                self.hint = if n == 0 {
                    "No hay plugins caídos".into()
                } else {
                    self.sync_audio();
                    format!("Recargando {n} plugin(s) caído(s)")
                };
            }
            ToolbarAction::ImportMidi => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("MIDI", &["mid", "midi"])
                    .pick_file()
                {
                    let before = self.project.clone();
                    match formats::import_midi(&mut self.project, &path) {
                        Ok(n) => {
                            self.windows.piano_roll = true;
                            sync_needed = true;
                            self.hint = format!("{n} notas MIDI importadas");
                        }
                        Err(e) => {
                            self.project = before;
                            self.hint = format!("Error al importar MIDI: {e}");
                        }
                    }
                }
            }
            ToolbarAction::ExportFlp => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("{}.flp", export::safe_name(&self.project.name)))
                    .add_filter("Proyecto FL Studio", &["flp"])
                    .save_file()
                {
                    self.hint = match flp_export::export(&self.project, &path) {
                        Ok(loss) if loss.describe().is_empty() => format!("Exportado a .flp: {}", path.display()),
                        Ok(loss) => format!("Exportado a .flp ({}): {}", loss.describe(), path.display()),
                        Err(e) => format!("Error al exportar a .flp: {e}"),
                    };
                }
            }
            ToolbarAction::ExportMidi => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name("patron.mid")
                    .add_filter("MIDI", &["mid"])
                    .save_file()
                {
                    self.hint = match formats::export_midi(&self.project, &path) {
                        Ok(()) => format!("MIDI exportado: {}", path.display()),
                        Err(e) => format!("Error al exportar MIDI: {e}"),
                    };
                }
            }
            ToolbarAction::NewProject => {
                self.replace_project(ProjectState::new_empty(), None);
                sync_needed = true;
                self.hint = "Nuevo proyecto vacío creado".into();
            }
            ToolbarAction::LoadPreset(name) => {
                self.replace_project(ProjectState::preset_project(name), None);
                sync_needed = true;
                self.hint = format!("Plantilla cargada: {name}");
            }
            ToolbarAction::OpenProject => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Proyectos", &["flp", "flrs", "json"])
                    .pick_file()
                {
                    sync_needed |= self.open_project(&path, true);
                }
            }
            ToolbarAction::OpenRecent(index) => {
                if let Some(path) = self.recent.get(index).cloned() {
                    sync_needed |= self.open_project(&path, true);
                }
            }
            ToolbarAction::RecoverAutosave(index) => {
                if let Some((path, _)) = self.autosaves.get(index).cloned() {
                    // se abre sin ruta: Ctrl+S pedirá dónde guardarlo
                    sync_needed |= self.open_project(&path, false);
                }
            }
            ToolbarAction::ImportFlp => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Proyecto FL Studio", &["flp"])
                    .pick_file()
                {
                    sync_needed |= self.import_flp(&path, None);
                }
            }
            ToolbarAction::OpenDropped => {
                if let Some(path) = self.dropped_project.take() {
                    sync_needed |= self.open_project(&path, true);
                }
            }
            ToolbarAction::SaveProject => {
                self.save(false);
            }
            ToolbarAction::SaveProjectAs => {
                self.save(true);
            }
            ToolbarAction::ExportWavPattern => self.open_export(LoopMode::Pattern),
            ToolbarAction::ExportWavSong => self.open_export(LoopMode::Song),
            ToolbarAction::ResetWindowLayout => {
                self.windows = WindowVisibility::default();
                self.reset_window_layout = true;
            }
        }

        if self.windows.browser {
            draw_browser(
                ctx,
                &mut self.project,
                &self.audio,
                &mut self.browser_search,
                &mut self.hint,
                &mut sync_needed,
                &mut self.sound_folders,
            );
        }

        // Área principal del escritorio FL Studio
        let mut workspace_rect = ctx.available_rect();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG_DESKTOP))
            .show(ctx, |ui| {
                workspace_rect = ui.max_rect();
            });

        let workspace_size = workspace_rect.size();
        if self
            .last_workspace_size
            .is_none_or(|previous| (previous - workspace_size).length() > 0.5)
        {
            self.reset_window_layout = true;
            self.last_workspace_size = Some(workspace_size);
        }
        let reset_pos = self.reset_window_layout;
        if reset_pos {
            ctx.memory_mut(|memory| memory.reset_areas());
        }
        self.reset_window_layout = false;

        if self.windows.playlist {
            draw_playlist(
                ctx,
                &mut self.project,
                &self.audio,
                &mut self.windows,
                &mut self.playlist_state,
                &mut self.hint,
                &mut sync_needed,
                reset_pos,
                workspace_rect,
            );
        }

        if self.windows.channel_rack {
            draw_channel_rack(
                ctx,
                &mut self.project,
                &self.audio,
                &mut self.windows,
                &mut self.graph_mode,
                &mut self.hint,
                &mut sync_needed,
                reset_pos,
                workspace_rect,
            );
        }

        if self.windows.piano_roll {
            draw_piano_roll(
                ctx,
                &mut self.project,
                &self.audio,
                &mut self.windows,
                &mut self.piano_roll_state,
                &mut self.hint,
                &mut sync_needed,
                reset_pos,
                workspace_rect,
            );
        }

        // Solo una de las dos ventanas recibe los atajos de edición
        if std::mem::take(&mut self.piano_roll_state.claimed_focus) {
            self.playlist_state.focused = false;
        }
        if std::mem::take(&mut self.playlist_state.claimed_focus) {
            self.piano_roll_state.focused = false;
        }

        ui::clip_editor::draw_clip_editor(
            ctx,
            &mut self.project,
            &mut self.playlist_state.clip_editor,
            &mut self.hint,
            &mut sync_needed,
        );

        if self.windows.mixer {
            draw_mixer(
                ctx,
                &mut self.project,
                &self.audio.telemetry,
                &mut self.windows,
                &mut self.expanded_fx_id,
                &mut self.hint,
                &mut sync_needed,
                reset_pos,
                workspace_rect,
            );
        }

        // Al pulsar un EQ gráfico en el rack del Mixer se abre su ventana
        if self.expanded_fx_id != self.last_expanded_fx {
            self.last_expanded_fx = self.expanded_fx_id;
            let is_eq = |id: u64| {
                self.project
                    .mixer_tracks
                    .iter()
                    .flat_map(|t| &t.effects)
                    .any(|f| f.id == id && f.effect_type == model::EffectType::ParamEq)
            };
            if let Some(id) = self.expanded_fx_id.filter(|id| is_eq(*id)) {
                self.eq_window.0 = Some(id);
            }
        }
        ui::eq_window::draw_eq_window(
            ctx,
            &mut self.project,
            &mut self.eq_window.0,
            &mut self.eq_window.1,
            &self.audio,
            &mut self.hint,
            &mut sync_needed,
        );
        if self.eq_window.0.is_none()
            && self.expanded_fx_id.is_some_and(|id| {
                self.project
                    .mixer_tracks
                    .iter()
                    .flat_map(|t| &t.effects)
                    .any(|f| f.id == id && f.effect_type == model::EffectType::ParamEq)
            })
        {
            // cerrada la ventana, el mismo clic vuelve a abrirla
            self.expanded_fx_id = None;
            self.last_expanded_fx = None;
        }

        if self.windows.pads {
            let recording = self.recording;
            ui::pads::draw_pads(
                ctx,
                &mut self.project,
                &self.audio,
                &mut self.windows.pads,
                recording,
                &mut self.hint,
                &mut sync_needed,
            );
        }

        if self.windows.plugin_editor {
            draw_plugin_window(
                ctx,
                &mut self.project,
                &self.audio,
                &mut self.windows,
                &mut self.hint,
                &mut sync_needed,
                workspace_rect,
            );
        }

        if let Some(name) = ctx.data_mut(|d| {
            let id = egui::Id::new("preset_request");
            let name = d.get_temp::<&'static str>(id);
            d.remove::<&'static str>(id);
            name
        }) {
            self.queued = Some(ToolbarAction::LoadPreset(name));
            ctx.request_repaint();
        }

        let gui_request = ctx.data_mut(|d| {
            let id = egui::Id::new("gui_request");
            let request = d.get_temp::<(clap_host::Target, String)>(id);
            d.remove::<(clap_host::Target, String)>(id);
            request
        });
        if let Some((target, name)) = gui_request {
            match self.plugins.open_window(target, &name) {
                Ok(()) => self.hint = format!("Ventana de {name} abierta"),
                Err(e) => self.notice = Some(format!("{name}: {e}")),
            }
        }
        if let Some(choice) = ui::plugins::picker(ctx, &mut self.windows.plugin_picker) {
            use ui::plugins::PickerChoice;
            match choice {
                PickerChoice::External(info) => {
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("plugin_request"), info))
                }
                PickerChoice::Synth(name) => {
                    self.project.add_channel_synth(name);
                    sync_needed = true;
                }
                PickerChoice::Fm(name) => {
                    self.project.add_channel_fm(name);
                    sync_needed = true;
                }
                PickerChoice::Drum(drum) => {
                    self.project.add_channel_drum(drum);
                    sync_needed = true;
                }
                PickerChoice::Effect(effect) => {
                    let id = self.project.alloc_id();
                    if let Some(track) = self
                        .project
                        .mixer_tracks
                        .get_mut(self.project.selected_mixer_track)
                    {
                        if track.effects.len() < 10 {
                            track.effects.push(model::MixerEffect::new(id, effect));
                            self.expanded_fx_id = Some(id);
                            sync_needed = true;
                        } else {
                            self.notice = Some("La inserción ya tiene diez efectos".into());
                        }
                    }
                }
            }
        }

        // cambios hechos en la ventana del plugin: se guardan y se deshacen como los demás.
        // Nada de esto mientras «cierre automático» tiene el audio soltado: `audio.stop()` ya
        // mató al hijo de cualquier plugin en proceso aparte (soltar su lado de audio es EOF para
        // él, ver `src/remote.rs`), así que su control también está muerto aunque su ventana siga
        // "abierta" aquí. El primer `tick()` que lo note cerraría esa ventana de golpe y soltaría
        // un aviso falso de "se cerró inesperadamente", justo antes de que `restart_audio` mirara
        // a cuál reabrir.
        if !self.audio_released_for_focus {
            if let Some(notice) = self.plugins.take_notices().pop() {
                self.hint = notice;
            }
            if self.plugins.tick(&mut self.project) {
                sync_needed = true;
                self.last_wheel = Some(std::time::Instant::now());
            }
            if self.plugins.window_open().is_some() {
                ctx.request_repaint_after(std::time::Duration::from_millis(30));
            }
        }

        let plugin_request = ctx.data_mut(|d| {
            let id = egui::Id::new("plugin_request");
            let info = d.get_temp::<clap_host::PluginInfo>(id);
            d.remove::<clap_host::PluginInfo>(id);
            info
        });
        if let Some(info) = plugin_request.as_ref().filter(|i| i.instrument) {
            match clap_host::new_instrument(info, self.audio.sample_rate) {
                Ok(plugin) => {
                    self.project.add_channel_clap(plugin);
                    sync_needed = true;
                    self.hint = format!("Instrumento añadido: {}", info.name);
                }
                Err(e) => self.notice = Some(format!("{}: {e}", info.name)),
            }
        }
        if let Some(info) = plugin_request.filter(|i| !i.instrument) {
            let track = self.project.selected_mixer_track;
            let fx_id = self.project.alloc_id();
            match clap_host::new_effect(fx_id, &info, self.audio.sample_rate) {
                Ok(fx) => {
                    if let Some(t) = self
                        .project
                        .mixer_tracks
                        .get_mut(track)
                        .filter(|t| t.effects.len() < 10)
                    {
                        t.effects.push(fx);
                        self.expanded_fx_id = Some(fx_id);
                        sync_needed = true;
                        self.hint = format!("Plugin añadido: {}", info.name);
                    } else {
                        self.hint = "La pista ya tiene 10 efectos".into();
                    }
                }
                Err(e) => self.notice = Some(format!("{}: {e}", info.name)),
            }
        }

        if let Some(target) = ui::theme::take_automation_request(ctx) {
            let start = self.project.bar_start(self.audio.telemetry.playhead_step());
            self.project.add_automation_clip(target, start);
            self.project.loop_mode = LoopMode::Song;
            self.windows.playlist = true;
            sync_needed = true;
            self.hint = "Clip de automatización creado en la Playlist".into();
        }

        if let Some(target) = ui::theme::take_midi_request(ctx, "midi_learn_request") {
            self.midi_learn = Some(target);
            self.midi_learn_candidate = None;
        }
        if let Some(target) = ui::theme::take_midi_request(ctx, "midi_unlink_request") {
            self.project.unbind_midi(&target);
            sync_needed = true;
        }
        self.draw_midi_links(ctx, &mut sync_needed);
        self.draw_project_info(ctx, &mut sync_needed);
        self.draw_about(ctx);
        self.draw_license(ctx);
        self.draw_guide(ctx);
        self.draw_confirm(ctx);
        self.poll_freeze(ctx, &mut sync_needed);
        self.poll_imports(&mut sync_needed);
        self.draw_export(ctx);
        self.draw_notice(ctx);

        if undo_req {
            self.undo();
        } else if redo_req {
            self.redo();
        } else if sync_needed {
            self.sync_audio();
        }
        self.track_changes(ctx, sync_needed);
        self.sync_monitor();
        self.autosave_if_due();
    }
}

#[derive(Clone, Copy)]
enum Pending {
    Close,
    Action(ToolbarAction),
}

fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Muestras que ocupan `steps` pasos de la canción al tempo dado (para quitar el margen de la cuenta atrás)
fn preroll_frames(steps: f32, bpm: f32, sample_rate: u32) -> usize {
    (steps.max(0.0) as f64 * 15.0 / bpm.max(30.0) as f64 * sample_rate as f64).round() as usize
}

fn recordings_dir() -> Result<std::path::PathBuf, String> {
    if let Some(dir) = audio_settings::Settings::load().recording_directory {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        return Ok(dir);
    }
    // en Windows no existe HOME: la carpeta personal es USERPROFILE
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .ok_or("sin carpeta personal")?;
    let home = std::path::PathBuf::from(home);
    let music = ["Música", "Music"]
        .iter()
        .map(|d| home.join(d))
        .find(|p| p.is_dir())
        .unwrap_or(home);
    // carpeta antigua si ya existe, para no dejar huérfanas las grabaciones previas
    let old = music.join("FL_Rust_Grabaciones");
    let dir = if old.is_dir() { old } else { music.join("Rustbeat_Grabaciones") };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Proceso supervisor: lanza la aplicación como proceso hijo y, si muere de forma inesperada, la reabre
/// (con el último autoguardado) y bloquea el plugin que estaba cargando. Devuelve solo si no se pudo lanzar
/// el hijo, y entonces la aplicación arranca normal en este mismo proceso.
fn supervise() {
    let Ok(exe) = std::env::current_exe() else { return };
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut recent: Vec<std::time::Instant> = Vec::new();
    let mut recovered = false;
    loop {
        let mut command = std::process::Command::new(&exe);
        command.args(&args).env("RUSTBEAT_CHILD", "1");
        if recovered {
            command.env("RUSTBEAT_RECOVERED", "1");
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt;
            // SAFETY: solo llama a prctl entre fork y exec
            unsafe {
                command.pre_exec(|| {
                    // si el supervisor muere (por ejemplo, al cerrarlo por su PID), el hijo también
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                    Ok(())
                });
            }
        }
        match command.status() {
            Ok(status) if status.success() => std::process::exit(0),
            Ok(_) => {
                if let Some(plugin) = guard::after_crash() {
                    eprintln!("Plugin bloqueado tras un cierre inesperado: {plugin}");
                }
                recent.retain(|t| t.elapsed().as_secs() < 60);
                if recent.len() >= 3 {
                    eprintln!("Rustbeat se cerró varias veces seguidas; no se reabre más.");
                    std::process::exit(1);
                }
                recent.push(std::time::Instant::now());
                recovered = true;
            }
            Err(_) => return,
        }
    }
}

/// Herramienta de desarrollo, no de producto: con `RUSTBEAT_SCREENSHOT=/ruta.png` abre Ajustes de
/// audio, deja que se dibuje unos cuantos frames y guarda una captura real de la ventana antes de
/// salir. Sirve para comparar el diálogo contra una referencia sin depender de un pantallazo del
/// sistema (que en esta máquina, bajo Wayland, no siempre está disponible). `RUSTBEAT_OPEN_SETTINGS=1`
/// por su cuenta (sin `RUSTBEAT_SCREENSHOT`) solo abre el diálogo y deja el proceso corriendo, para
/// probarlo a mano (p. ej. con `xdotool`) en vez de solo capturarlo y salir.
#[cfg(debug_assertions)]
fn debug_screenshot_step(ctx: &egui::Context, app: &mut FlRustStudioApp) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static FRAME: AtomicU32 = AtomicU32::new(0);
    let path = std::env::var("RUSTBEAT_SCREENSHOT").ok();
    if path.is_none() && std::env::var_os("RUSTBEAT_OPEN_SETTINGS").is_none() {
        return;
    }
    let frame = FRAME.fetch_add(1, Ordering::Relaxed);
    if frame == 2 && app.audio_settings.is_none() {
        let mut dialog = audio_settings::Dialog::new();
        if std::env::var("RUSTBEAT_SCREENSHOT_TAB").as_deref() == Ok("midi") {
            dialog.active_tab = 1;
        }
        app.audio_settings = Some(dialog);
    }
    let Some(path) = path else {
        return;
    };
    let shot_frame = std::env::var("RUSTBEAT_SCREENSHOT_FRAME")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(15);
    if frame == shot_frame {
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
    }
    ctx.input(|i| {
        for event in &i.events {
            if let egui::Event::Screenshot { image, .. } = event {
                let mut buf = image::RgbaImage::new(image.width() as u32, image.height() as u32);
                for (pixel, color) in buf.pixels_mut().zip(image.pixels.iter()) {
                    *pixel = image::Rgba(color.to_srgba_unmultiplied());
                }
                if let Err(e) = buf.save(&path) {
                    eprintln!("No se pudo guardar la captura de depuración: {e}");
                }
                std::process::exit(0);
            }
        }
    });
    ctx.request_repaint();
}

fn main() -> eframe::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!(
            "Rustbeat {} — © 2026 {}, licencia MIT",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_AUTHORS")
        );
        std::process::exit(0);
    }
    if std::env::args().nth(1).as_deref() == Some("--plugin-host") {
        remote::host_main();
    }
    if std::env::args().nth(1).as_deref() == Some("--check-plugin") {
        let args: Vec<String> = std::env::args().collect();
        match (args.get(2), args.get(3)) {
            (Some(path), Some(id)) => remote::check_main(path, id, args.get(4).map(String::as_str)),
            _ => {
                eprintln!("Uso: rustbeat --check-plugin <archivo .clap> <id del plugin> [crash|hold]");
                std::process::exit(2)
            }
        }
    }
    if std::env::args().nth(1).as_deref() == Some("--asio-probe") {
        asio_probe(std::env::args().nth(2).unwrap_or_default());
        std::process::exit(0);
    }
    if std::env::var_os("RUSTBEAT_CHILD").is_none() && std::env::var_os("RUSTBEAT_NO_SUPERVISOR").is_none() {
        supervise();
    }
    // El medidor de MangoHud (MANGOHUD=1 global) no debe verse en esta app; antes de crear hilos o la ventana.
    // SAFETY: aún no hay otros hilos.
    unsafe { std::env::set_var("DISABLE_MANGOHUD", "1") };
    // Las ventanas de plugins (OpenGL/GLX) salen negras si la app corre en Wayland nativo (contexto EGL
    // en el mismo hilo); en X11/XWayland funcionan. RUSTBEAT_WAYLAND=1 mantiene Wayland nativo.
    #[cfg(target_os = "linux")]
    if std::env::var_os("RUSTBEAT_WAYLAND").is_none() && std::env::var_os("DISPLAY").is_some() {
        // SAFETY: aún no hay otros hilos.
        unsafe {
            std::env::remove_var("WAYLAND_DISPLAY");
            std::env::set_var("WINIT_UNIX_BACKEND", "x11");
        }
    }
    // Después de los `set_var`/`remove_var` de arriba (ambos documentan "aún no hay otros hilos":
    // el hilo de la comprobación en segundo plano no debe arrancar antes de que eso sea cierto).
    updater::spawn_background_check();
    files::migrate_old_config();
    xerr::install();
    let icon_image = image::load_from_memory(include_bytes!("../assets/rustbeat.png"))
        .expect("el icono integrado de Rustbeat debe ser un PNG válido")
        .into_rgba8();
    let (icon_width, icon_height) = icon_image.dimensions();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Rustbeat — DAW")
            .with_app_id("rustbeat")
            .with_icon(egui::IconData {
                rgba: icon_image.into_raw(),
                width: icon_width,
                height: icon_height,
            })
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([1024.0, 680.0]),
        ..Default::default()
    };

    let result = eframe::run_native(
        "Rustbeat",
        options,
        Box::new(|cc| Ok(Box::new(FlRustStudioApp::new(cc)))),
    );
    // Solo aquí, con la ventana ya cerrada y a punto de salir el proceso, es seguro sustituir el
    // ejecutable: ver `updater::apply_pending_update` sobre por qué nunca se hace a mitad de sesión.
    updater::apply_pending_update();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::AudioCore;
    use crate::model::{EffectType, MixerEffect, SampleBuffer};
    use crate::wav::load_wav;
    use std::sync::Arc;

    #[test]
    fn window_focus_ours_prefers_the_main_window_then_the_real_foreground_pid() {
        // La principal manda siempre, pase lo que pase con el resto.
        assert!(is_window_focus_ours(true, Some(false), false, false));
        assert!(is_window_focus_ours(true, None, false, false));
        // Sin la principal, pero el PID activo es nuestro (editor de plugin, local o remoto).
        assert!(is_window_focus_ours(false, Some(true), false, false));
        assert!(is_window_focus_ours(false, Some(true), true, false));
        // Sin la principal y el PID activo es de otro programa: nos hemos ido de verdad.
        assert!(!is_window_focus_ours(false, Some(false), true, false));
        assert!(!is_window_focus_ours(false, Some(false), false, false));
        // No se pudo saber el PID activo (sin X11/XWayland, Wayland puro…) con el audio aún
        // puesto: con un editor abierto, mantener el comportamiento de siempre (no soltar); sin
        // editor, sí soltar.
        assert!(is_window_focus_ours(false, None, true, false));
        assert!(!is_window_focus_ours(false, None, false, false));
        // Con el audio ya soltado, una lectura "no se sabe" nunca debe recuperarlo de golpe sin
        // el margen de espera, ni siquiera con un editor todavía abierto (ver bug del aviso falso
        // de "se cerró inesperadamente" al recuperar el foco).
        assert!(!is_window_focus_ours(false, None, true, true));
        assert!(!is_window_focus_ours(false, None, false, true));
        // Pero una confirmación real (PID nuestro, o el propio egui diciendo que tiene el foco)
        // sí debe recuperarlo aunque esté soltado.
        assert!(is_window_focus_ours(false, Some(true), true, true));
        assert!(is_window_focus_ours(true, None, true, true));
    }

    #[test]
    fn master_sync_rebuilds_only_when_it_does_not_exist_yet_or_a_relevant_setting_changes() {
        let base = audio_settings::MidiSettings::default();
        // Al arrancar `new()` pasa una copia de los mismos ajustes que ya hay en `live_midi`
        // (ver comentario de la función): sin el hilo creado todavía, debe reconstruirlo igual.
        assert!(master_sync_needs_rebuild(&base, &base, false));
        // Ya existe y nada relevante cambió: no tocarlo.
        assert!(!master_sync_needs_rebuild(&base, &base, true));
        let mut changed = base.clone();
        changed.send_master_sync = !base.send_master_sync;
        assert!(master_sync_needs_rebuild(&changed, &base, true));
        let mut changed = base.clone();
        changed.output_device = Some("Otro puerto".into());
        assert!(master_sync_needs_rebuild(&changed, &base, true));
        let mut changed = base.clone();
        changed.send_all_notes_off = !base.send_all_notes_off;
        assert!(master_sync_needs_rebuild(&changed, &base, true));
        let mut changed = base.clone();
        changed.master_sync_offset_ms += 1.0;
        assert!(master_sync_needs_rebuild(&changed, &base, true));
        // Un ajuste de MIDI que no toca la sincronización maestra no debe recrear el hilo.
        let mut unrelated = base.clone();
        unrelated.velocity_curve = audio_settings::VelocityCurve::Hard;
        assert!(!master_sync_needs_rebuild(&unrelated, &base, true));
    }

    #[test]
    fn the_count_in_margin_is_cut_from_the_take() {
        // un compás de 4/4 a 120 BPM son 2 s: 16 pasos
        assert_eq!(preroll_frames(16.0, 120.0, 48000), 96000);
        assert_eq!(preroll_frames(0.0, 120.0, 48000), 0);
        assert_eq!(preroll_frames(-3.0, 120.0, 48000), 0);
    }

    #[test]
    fn alignment_delta_matches_the_real_gap_between_capture_and_playback_marker() {
        let base = std::time::Instant::now();
        // La entrada capturó su primera muestra 30 ms después de que sonara el punto de partida:
        // la toma hay que adelantarla esos 30 ms para que quede alineada con el dispositivo.
        let late_capture = base + std::time::Duration::from_millis(30);
        assert!((alignment_delta_seconds(late_capture, base) - 0.030).abs() < 1e-6);
        // Al revés: la entrada capturó antes de que sonara el marcador (p. ej. búferes grandes
        // en la salida), la toma hay que retrasarla.
        let early_capture = base - std::time::Duration::from_millis(30);
        assert!((alignment_delta_seconds(early_capture, base) + 0.030).abs() < 1e-6);
        assert_eq!(alignment_delta_seconds(base, base), 0.0);
    }

    #[test]
    fn presets_and_json_roundtrip() {
        for name in ["Trap Demo 140", "Synthwave 118", "House 126", "Vacío"] {
            let mut proj = ProjectState::preset_project(name);
            proj.samples.insert(
                "s1".into(),
                Arc::new(SampleBuffer {
                    name: "KickTest".into(),
                    sample_rate: 44100,
                    left: vec![0.1, -0.1, 0.2],
                    right: vec![0.1, -0.1, 0.2],
                }),
            );
            let json = serde_json::to_string(&proj).expect("serialize project");
            let decoded: ProjectState = serde_json::from_str(&json).expect("deserialize project");
            assert_eq!(decoded.channels.len(), proj.channels.len());
            assert_eq!(decoded.patterns.len(), proj.patterns.len());
            assert_eq!(decoded.mixer_tracks.len(), model::MIXER_TRACKS);
            assert!(decoded.samples.contains_key("s1"));
        }
    }

    #[test]
    fn audio_core_renders_pattern_and_song_non_silent() {
        for mode in [LoopMode::Pattern, LoopMode::Song] {
            let mut proj = ProjectState::new_trap_demo();
            proj.loop_mode = mode;
            let mut core = AudioCore::new(44100.0, proj);
            core.playing = true;
            core.just_started = true;

            let mut out_l = vec![0.0f32; 4096];
            let mut out_r = vec![0.0f32; 4096];
            for _ in 0..8 {
                core.render_block(&mut out_l, &mut out_r);
            }
            let energy: f32 = out_l.iter().chain(out_r.iter()).map(|s| s * s).sum();
            assert!(energy > 0.01, "Expected audible energy in {:?} mode", mode);
            assert!(core.playhead_step > 0.5, "Playhead should advance");
        }
    }

    #[test]
    fn mixer_effects_chain_and_stereo_width_work() {
        let mut proj = ProjectState::new_empty();
        proj.mixer_tracks[1].stereo_width = 1.6;
        proj.mixer_tracks[1].invert_phase = true;
        for fx_t in EffectType::ALL {
            let id = proj.alloc_id();
            proj.mixer_tracks[1]
                .effects
                .push(MixerEffect::new(id, fx_t));
        }
        let mut core = AudioCore::new(44100.0, proj);
        core.handle_command(AudioCommand::PreviewDrum(model::DrumType::Kick808));
        let mut out_l = vec![0.0f32; 2048];
        let mut out_r = vec![0.0f32; 2048];
        core.render_block(&mut out_l, &mut out_r);
        assert!(out_l.iter().all(|s| s.is_finite()));
        assert!(out_r.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn wav_export_and_reload_roundtrip() {
        let proj = ProjectState::new_house();
        let tmp = std::env::temp_dir().join("rustbeat_test_export.wav");
        render_project_to_wav(&proj, &tmp, LoopMode::Pattern).expect("export wav");
        let loaded = load_wav(&tmp).expect("reload wav");
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(loaded.sample_rate, 44100);
        assert!(loaded.left.len() > 44100);
        let peak = loaded.left.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(peak > 0.05, "Exported WAV peak too low: {peak}");
    }
}

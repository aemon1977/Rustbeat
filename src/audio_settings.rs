//! Audio hardware preferences, independent of song files.
use crate::ui::theme;
use cpal::traits::{DeviceTrait, HostTrait};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub output_device: Option<String>,
    #[serde(default)]
    pub input_device: Option<String>,
    /// Par de canales de salida del dispositivo (0 = salidas 1-2, 1 = 3-4...)
    #[serde(default)]
    pub output_pair: u16,
    #[serde(default)]
    pub sample_rate: Option<u32>,
    #[serde(default)]
    pub buffer_frames: Option<u32>,
    /// Positivo = adelantar la toma en la Playlist. Ajuste manual de la cadena de grabación.
    #[serde(default)]
    pub recording_offset_ms: f32,
    #[serde(default)]
    pub recording_directory: Option<std::path::PathBuf>,
    /// Mantiene el comportamiento manual cuando se desactiva la alineación por timestamps.
    #[serde(default)]
    pub disable_recording_alignment: bool,
    /// La cuenta atrás de un compás antes de grabar está activada salvo que se desmarque
    #[serde(default)]
    pub count_in_disabled: bool,
    #[serde(default)]
    pub count_in_two_bars: bool,
    /// Oír la entrada en directo (monitorizar), grabando o no, para probarla antes de grabar
    #[serde(default)]
    pub monitor_input: bool,
    /// Clic del metrónomo mientras se graba (desactivado por defecto), aunque el metrónomo del proyecto esté apagado
    #[serde(default)]
    pub record_click: bool,
    /// La guía rápida se abre sola la primera vez
    #[serde(default)]
    pub guide_seen: bool,
    /// Windows, con la feature "asio" compilada y un driver ASIO instalado: usarlo en vez de
    /// WASAPI. Nunca se activa solo: si cambia a mitad de uso, los nombres de dispositivo
    /// guardados (de un host distinto) dejan de existir y hay que volver a elegirlos.
    #[serde(default)]
    pub use_asio: bool,
    /// Calidad de interpolación al reproducir una muestra transpuesta (Sampler/Audio Clip).
    #[serde(default)]
    pub resampling_quality: ResamplingQuality,
    /// Prioridad pedida para el hilo de audio: 0 normal (no se toca nada), 1 alta, 2 máxima.
    /// Si el sistema operativo deniega la prioridad en tiempo real pedida, se usa lo que de
    /// verdad se consiguió (ver `LiveTelemetry::priority_status`), nunca se finge un éxito.
    #[serde(default)]
    pub audio_thread_priority: u8,
    /// Si el callback de audio tarda demasiado varias veces seguidas, baja la prioridad pedida
    /// arriba de vuelta a la normal del sistema, para no congelar el resto del programa mientras
    /// dura la sobrecarga (lo que FL llama «Safe overloads»). Activado por defecto.
    #[serde(default = "default_true")]
    pub safe_overloads: bool,
    /// Suelta el dispositivo de audio cuando la ventana pierde el foco (para que otro programa
    /// pueda usarlo mientras tanto) y lo reabre al recuperarlo. Nunca mientras se reproduce o
    /// se graba. Desactivado por defecto: en Linux/macOS no suele hacer falta compartir así.
    #[serde(default)]
    pub auto_close: bool,
    /// Tras unos segundos sin ninguna voz ni reproducción, deja de procesar el motor entero
    /// (mezclador y efectos incluidos) hasta que vuelva a haber actividad. No es exactamente el
    /// «Smart disable» de FL (ese apaga generadores/efectos uno a uno; esto apaga el motor entero
    /// a la vez cuando no hay nada sonando), pero persigue lo mismo: menos CPU en reposo.
    /// Activado por defecto: así se ha comportado siempre Rustbeat, esto solo lo hace apagable.
    #[serde(default = "default_true")]
    pub smart_disable: bool,
    /// Pide el bloque a los plugins aislados (CLAP/VST3 en proceso aparte) en paralelo en vez de
    /// uno detrás de otro, esperando la respuesta de cada uno antes de pedir el siguiente. Solo
    /// afecta a esos (los generadores en el mismo proceso siguen en el hilo de audio: no hay
    /// garantía de que admitan que se les llame desde otro hilo). Apagado por defecto: sin
    /// probarlo en hardware real variado, mejor no activarlo solo.
    #[serde(default)]
    pub multithread_generators: bool,
    /// Reparte entre hilos las pistas del Mezclador de una misma tanda (sin envíos entre sí) que
    /// tengan al menos un plugin aislado en otro proceso y en las que todos sus plugins activos
    /// lo sean (los efectos nativos de Rustbeat en la misma pista no lo impiden): esas llamadas
    /// se bloquean esperando su propio socket, así que varias a la vez de verdad solapan esa
    /// espera. Una pista sin ningún plugin aislado, o que comparta la misma instancia de plugin
    /// con otra de la tanda, se queda en serie. Apagado por defecto: sin probarlo en hardware
    /// real variado, mejor no activarlo solo.
    #[serde(default)]
    pub multithread_mixer: bool,
    /// Pista del Mezclador por la que sale la preescucha (0 = Maestro, de siempre).
    #[serde(default)]
    pub preview_track: usize,
    /// Pista del Mezclador por la que sale el clic del metrónomo (0 = Maestro, de siempre).
    #[serde(default)]
    pub metronome_track: usize,
    /// Al arrancar el transporte desde parado, reinicia envolventes, LFOs, filtros y voces de
    /// todos los plugins (CLAP, VST3 y los efectos incorporados). Evita que quede «cola» de un
    /// pase anterior, a cambio de un pequeño chasquido en algunos plugins al reiniciarlos.
    /// Desactivado por defecto: Rustbeat nunca lo ha hecho, esto solo lo hace activable.
    #[serde(default)]
    pub reset_plugins_on_transport: bool,
    /// Al arrancar el transporte o saltar a mitad de una nota que ya estaba sonando, la dispara
    /// igualmente con la duración que le queda. Desactivado por defecto: así se ha comportado
    /// siempre Rustbeat (esas notas se pierden enteras), esto solo lo hace activable.
    #[serde(default)]
    pub play_truncated_notes_on_transport: bool,
    /// Ajustes de la pestaña MIDI del diálogo: aparte de los de audio porque se aplican en
    /// caliente (sin reabrir el flujo de audio ni recargar plugins), ver `Dialog::take_midi_changed`.
    #[serde(default)]
    pub midi: MidiSettings,
    /// Ajustes de la pestaña General del diálogo: aparte de los de audio por lo mismo que `midi`,
    /// ver `Dialog::take_general_changed`.
    #[serde(default)]
    pub general: GeneralSettings,
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    /// Delega en serde en vez de derivar `Default`: así el struct vacío siempre coincide con
    /// deserializar `"{}"` (instalación nueva = fichero que no existe = fichero vacío), campo por
    /// campo según sus propios `#[serde(default = ...)]`, sin tener que mantener dos sitios de
    /// verdad sincronizados a mano cada vez que se añade un ajuste con comportamiento previo "on".
    fn default() -> Self {
        serde_json::from_str("{}").expect("\"{}\" debe deserializar con los valores por defecto")
    }
}

/// Interpolación de `SamplerVoice` al leer una muestra a una velocidad distinta de 1.0 (nota
/// transpuesta). Lineal es el comportamiento de siempre; Cúbica (4 puntos, Catmull-Rom) reduce
/// el aliasing en transposiciones grandes a cambio de algo más de CPU por voz. FL Studio llama a
/// su opción equivalente "6-point Hermite"; aquí es una Hermite cúbica de 4 puntos, no esa exacta,
/// así que se etiqueta por lo que realmente hace en vez de copiar un nombre que no sería cierto.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResamplingQuality {
    #[default]
    Linear,
    Cubic,
}

impl ResamplingQuality {
    pub const ALL: [ResamplingQuality; 2] = [ResamplingQuality::Linear, ResamplingQuality::Cubic];

    pub fn label(self) -> &'static str {
        match self {
            ResamplingQuality::Linear => "Lineal",
            ResamplingQuality::Cubic => "Cúbica (menos aliasing)",
        }
    }
}

/// Formato de reloj para la sincronización MIDI de salida. FL ofrece varios (MTC, reloj MIDI...)
/// según el dispositivo; aquí solo Reloj MIDI está implementado, el resto no tendría destinatario.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MidiSyncType {
    #[default]
    Clock,
}

impl MidiSyncType {
    pub fn label(self) -> &'static str {
        match self {
            MidiSyncType::Clock => "Reloj MIDI",
        }
    }
}

/// Curva aplicada a la velocidad de nota recibida de un controlador MIDI antes de pasarla a los
/// instrumentos. FL deja dibujar una curva a mano (ventana "Velocity Curve"); aquí son tres formas
/// fijas en vez de un editor punto a punto, que cubren el mismo caso de uso (suavizar un teclado
/// demasiado sensible o despertar uno que pega siempre flojo) con mucho menos código.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VelocityCurve {
    #[default]
    Linear,
    /// Menos fuerte a baja velocidad (teclado que pega "duro")
    Soft,
    /// Más sensible a baja velocidad (teclado que siempre suena flojo)
    Hard,
}

impl VelocityCurve {
    pub const ALL: [VelocityCurve; 3] = [VelocityCurve::Linear, VelocityCurve::Soft, VelocityCurve::Hard];

    pub fn label(self) -> &'static str {
        match self {
            VelocityCurve::Linear => "Lineal",
            VelocityCurve::Soft => "Suave (atenúa los golpes fuertes)",
            VelocityCurve::Hard => "Dura (realza los golpes flojos)",
        }
    }

    /// `v` en 0..1. Monótona y fija en los extremos (0→0, 1→1), así un vínculo de velocidad fija
    /// a 100% sigue sonando a tope pase lo que pase aquí.
    pub fn apply(self, v: f32) -> f32 {
        let v = v.clamp(0.0, 1.0);
        match self {
            VelocityCurve::Linear => v,
            VelocityCurve::Soft => v * v,
            VelocityCurve::Hard => v.sqrt(),
        }
    }
}

/// Ajustes de la pestaña MIDI (dispositivos de entrada/salida, sincronización, funciones por
/// canal). Independientes de `Settings` en cuanto a cuándo se aplican: estos no necesitan reabrir
/// el flujo de audio, así que se aplican en caliente en vez de esperar a "Guardar configuración".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiSettings {
    /// Nombre de puerto de entrada → activado. Un puerto detectado que no está aquí se trata como
    /// activado (para que un controlador recién conectado funcione sin tener que ir a activarlo).
    pub input_enabled: std::collections::BTreeMap<String, bool>,
    /// Puerto de salida al que mandar el reloj/transporte MIDI (sincronización maestra).
    pub output_device: Option<String>,
    /// Manda los comandos de transporte (play/stop/pausa) de FL al dispositivo de salida activado.
    pub send_master_sync: bool,
    /// Manda "All notes off" + "All sound off" al activar/desactivar la salida y al terminar una
    /// exportación, para no dejar notas colgadas en el sintetizador externo. Activado por defecto.
    #[serde(default = "default_true")]
    pub send_all_notes_off: bool,
    /// Retraso del reloj/transporte de salida, para compensar un sintetizador externo lento. Solo
    /// retrasa (no hay forma de mandarlo antes de tiempo), así que un valor negativo no hace nada.
    pub master_sync_offset_ms: f32,
    pub sync_type: MidiSyncType,
    /// Puerto de entrada del que Rustbeat toma el reloj/transporte en vez del suyo propio.
    pub external_sync_device: Option<String>,
    /// Retraso al reaccionar al reloj/transporte externo, para compensar un jitter o un
    /// dispositivo lento. Solo retrasa (no hay forma de reaccionar antes de recibir el mensaje).
    pub external_sync_offset_ms: f32,
    pub velocity_curve: VelocityCurve,
    /// Un control físico vinculado no mueve el parámetro hasta que su posición coincide con el
    /// valor actual (evita el salto brusco al coger un fader que no está donde quedó el parámetro).
    pub pickup: bool,
    /// Al "aprender" un vínculo, se cierra y se vincula en cuanto se mueve el primer control que
    /// coincide, en vez de esperar a que el usuario confirme cuál de los detectados quería.
    #[serde(default = "default_true")]
    pub auto_accept_controller: bool,
    /// El pedal de sustain (CC 64) alarga la duración de las notas en vez de llegar como CC normal
    /// a los plugins (que es lo que hace falta para el sustain nativo de un VST/CLAP).
    #[serde(default = "default_true")]
    pub pedal_controls_note_off: bool,
    /// "Omni Preview MIDI channel" de FL: en este canal MIDI, cada tecla dispara el canal del
    /// Channel Rack de su mismo índice (empezando en Do4) en vez del canal seleccionado (pensado
    /// para percusión: un pad por tecla). 0 = desactivado; cualquier canal sigue tocando el canal
    /// seleccionado, como se ha comportado Rustbeat siempre.
    pub omni_preview_channel: u8,
    /// Canal MIDI cuyas notas silencian/activan canales del Channel Rack (nota = índice, empezando
    /// en Do4). 0 = desactivado.
    pub generator_mute_channel: u8,
    /// Canal MIDI cuyas notas saltan a un marcador de la Playlist (nota = índice del marcador,
    /// empezando en Do4, en el mismo orden que la lista "Marcadores" del Playlist). 0 = desactivado.
    pub marker_jump_channel: u8,
    /// El silenciado por MIDI cambia al pulsar y vuelve al soltar (en vez de necesitar un segundo
    /// golpe para desactivarlo).
    pub toggle_on_release: bool,
}

impl Default for MidiSettings {
    fn default() -> Self {
        // No se puede derivar: `send_all_notes_off`/`auto_accept_controller`/`pedal_controls_note_off`
        // deben arrancar en `true` (así se comportaba Rustbeat antes de que existiera este ajuste),
        // y un `#[derive(Default)]` les daría `false`. El atributo `#[serde(default = "default_true")]`
        // de arriba solo cubre un `MidiSettings` ya presente al que le falta ese campo concreto; un
        // archivo de ajustes antiguo sin ninguna clave "midi" pasa por este `Default`, no por eso.
        Self {
            input_enabled: Default::default(),
            output_device: None,
            send_master_sync: false,
            send_all_notes_off: true,
            master_sync_offset_ms: 0.0,
            sync_type: MidiSyncType::default(),
            external_sync_device: None,
            external_sync_offset_ms: 0.0,
            velocity_curve: VelocityCurve::default(),
            pickup: false,
            auto_accept_controller: true,
            pedal_controls_note_off: true,
            omni_preview_channel: 0,
            generator_mute_channel: 0,
            marker_jump_channel: 0,
            toggle_on_release: false,
        }
    }
}

/// Ajustes de la pestaña General (ver `Settings::general`). La mayoría de controles de FL no
/// tienen motor detrás en Rustbeat (actualizaciones, telemetría, asociación de archivos,
/// idiomas...) y se quedan como placeholders deshabilitados en vez de campos aquí: solo lo que de
/// verdad hace algo necesita guardarse.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralSettings {
    /// Pasos de deshacer que se guardan antes de empezar a descartar los más antiguos (ver
    /// `history::History`). 100 porque así ha funcionado siempre Rustbeat; bajarlo recorta el
    /// historial ya acumulado en la sesión actual, subirlo no hace nada hasta el próximo paso.
    pub undo_levels: u32,
    /// La guía rápida ya se abre sola la primera vez que se arranca (ver `guide_seen`), actives
    /// esto o no; activarlo hace que también se abra en los arranques siguientes, no solo el
    /// primero. Apagado por defecto: así ha arrancado siempre Rustbeat.
    #[serde(default)]
    pub show_guide_on_startup: bool,
    /// Nombre de una de las plantillas de "Nuevo desde plantilla" (`ProjectState::preset_project`):
    /// con qué proyecto arranca Rustbeat. "Vacío" porque así ha arrancado siempre.
    #[serde(default = "default_startup_project")]
    pub startup_project: String,
    /// Factor de escala de toda la interfaz (`egui::Context::set_zoom_factor`), en vez del PPI de
    /// FL (Rustbeat no necesita saber el PPI real de la pantalla: egui ya parte del escalado del
    /// sistema y esto solo multiplica encima).
    #[serde(default = "default_ui_scale")]
    pub ui_scale_percent: u32,
    /// Anima las transiciones de la interfaz (`egui::Style::animation_time`); apagado por defecto
    /// porque `theme::apply_fl_theme` ya pone `animation_time` a 0 a propósito (estilo FL: sin
    /// animaciones). Activarlo las enciende con la duración por defecto de egui. Una sola casilla
    /// en vez de las tres de FL (Animaciones/Suavizado/frecuencia de refresco): Rustbeat no
    /// distingue esos tres matices.
    #[serde(default)]
    pub animations_enabled: bool,
    /// Multiplicador de velocidad de la rueda del ratón (`egui::input_state::InputOptions::line_scroll_speed`).
    /// 40.0 es el valor por defecto de egui en escritorio.
    #[serde(default = "default_scroll_speed")]
    pub scroll_speed: f32,
    /// Estado inicial del botón "TECL" (escribir con el teclado del ordenador toca el piano) al
    /// arrancar. Activado por defecto: así ha arrancado siempre Rustbeat.
    #[serde(default = "default_true")]
    pub typing_priority_by_default: bool,
}

fn default_startup_project() -> String {
    "Vacío".to_string()
}

fn default_ui_scale() -> u32 {
    100
}

fn default_scroll_speed() -> f32 {
    40.0
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            undo_levels: 100,
            show_guide_on_startup: false,
            startup_project: default_startup_project(),
            ui_scale_percent: default_ui_scale(),
            animations_enabled: false,
            scroll_speed: default_scroll_speed(),
            typing_priority_by_default: true,
        }
    }
}

/// Subconjunto de `MidiSettings` que le hace falta al motor de audio (`AudioCore`), para no
/// acoplarlo al resto (dispositivos, sincronización...) que vive y se aplica solo en la interfaz.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveMidiBehavior {
    pub velocity_curve: VelocityCurve,
    pub pedal_controls_note_off: bool,
    pub omni_preview_channel: u8,
    pub generator_mute_channel: u8,
    pub marker_jump_channel: u8,
    pub toggle_on_release: bool,
    pub pickup: bool,
}

impl Default for LiveMidiBehavior {
    /// Igual que `MidiSettings::default()` (vía serde): `pedal_controls_note_off` empieza a
    /// `true`, no al `false` que daría derivar `Default` sin más.
    fn default() -> Self {
        (&MidiSettings::default()).into()
    }
}

impl From<&MidiSettings> for LiveMidiBehavior {
    fn from(settings: &MidiSettings) -> Self {
        Self {
            velocity_curve: settings.velocity_curve,
            pedal_controls_note_off: settings.pedal_controls_note_off,
            omni_preview_channel: settings.omni_preview_channel,
            generator_mute_channel: settings.generator_mute_channel,
            marker_jump_channel: settings.marker_jump_channel,
            toggle_on_release: settings.toggle_on_release,
            pickup: settings.pickup,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read(crate::files::config_dir().join("audio.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let dir = crate::files::config_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("audio.json.tmp"), bytes).map_err(|e| e.to_string())?;
        std::fs::rename(dir.join("audio.json.tmp"), dir.join("audio.json"))
            .map_err(|e| e.to_string())
    }
}

/// Ayudante para los controles que existen en FL pero no tienen motor detrás en Rustbeat: se
/// muestran deshabilitados con el motivo en el tooltip, en vez de ocultarlos (así se ve que la
/// opción falta, no que se nos olvidó), con el radio circular de FL en vez del checkbox cuadrado
/// de egui (alineado a la izquierda: radio, luego etiqueta).
fn disabled_radio(ui: &mut egui::Ui, mut checked: bool, label: &str, why: &str, color: egui::Color32) {
    ui.add_enabled_ui(false, |ui| theme::fl_radio_row(ui, &mut checked, label, color))
        .response
        .on_disabled_hover_text(why);
}

/// Variante de `disabled_radio` alineada a la derecha (etiqueta, luego radio), como en los dos
/// controles del cuadro oscuro de búfer de FL.
fn disabled_label_radio(ui: &mut egui::Ui, label: &str, mut checked: bool, why: &str, color: egui::Color32) {
    ui.add_enabled_ui(false, |ui| theme::fl_label_radio_row(ui, label, &mut checked, color))
        .response
        .on_disabled_hover_text(why);
}

/// Variante de `disabled_radio` para los desplegables de FL que no tienen motor detrás: el valor
/// se ve dentro de un `fl_pill_combo` cerrado (en vez de incrustado en la etiqueta, como hace
/// `disabled_radio` con sus "Puerto: 0"), para que el propio control se parezca al de la
/// referencia aunque no haga nada. `show_ui` nunca llega a pintarse porque `add_enabled_ui(false)`
/// desactiva la respuesta al clic antes de abrirlo.
fn disabled_combo(ui: &mut egui::Ui, id: &str, value: &str, label: &str, why: &str) {
    ui.add_enabled_ui(false, |ui| {
        ui.horizontal(|ui| {
            theme::fl_pill_combo(id, value, 140.0).show_ui(ui, |_| {});
            ui.label(label);
        })
    })
    .response
    .on_disabled_hover_text(why);
}

/// Variante de `disabled_radio` para los sliders de FL que no tienen motor detrás (PPI, Suavizado,
/// velocidad de scroll horizontal...).
fn disabled_slider(ui: &mut egui::Ui, mut value: f32, range: std::ops::RangeInclusive<f32>, label: &str, why: &str) {
    ui.add_enabled_ui(false, |ui| {
        ui.horizontal(|ui| {
            theme::fl_offset_slider(ui, &mut value, range);
            ui.label(label);
        })
    })
    .response
    .on_disabled_hover_text(why);
}

/// Combo con todas las pistas posibles del Mezclador (0 = Maestro). Sin acceso al proyecto desde
/// este diálogo (son preferencias del dispositivo, no del `.flrs` abierto), así que solo puede
/// mostrar números, no los nombres reales que le haya puesto el usuario a cada pista.
fn track_picker(ui: &mut egui::Ui, id_salt: &str, track: &mut usize) -> egui::Response {
    let label = if *track == 0 {
        "Maestro".to_string()
    } else {
        format!("Pista {track}")
    };
    theme::fl_pill_combo(id_salt, &label, 120.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(track, 0, "Maestro");
            for t in 1..crate::model::MIXER_TRACKS {
                ui.selectable_value(track, t, format!("Pista {t}"));
            }
        })
        .response
}

/// Host de cpal a usar. En Windows, WASAPI (el host por defecto) siempre llama al búfer con el
/// periodo que decide el propio dispositivo, sea cual sea el tamaño de búfer pedido: no hay forma
/// de bajar de ahí sin modo exclusivo, que cpal no implementa. ASIO sí lo hace (bypasa la pila de
/// WASAPI), pero solo se prueba si el usuario lo pide explícitamente (`settings.use_asio`): los
/// nombres de dispositivo guardados son de un host concreto, así que cambiar de host solo no
/// pasa inadvertido. En Linux (ALSA) y macOS (CoreAudio) el búfer pedido sí controla el periodo
/// real, así que ahí siempre es el host por defecto.
pub fn preferred_host(settings: &Settings) -> cpal::Host {
    #[cfg(all(windows, feature = "asio"))]
    {
        if settings.use_asio {
            if let Ok(host) = cpal::host_from_id(cpal::HostId::Asio) {
                if host.devices().is_ok_and(|mut d| d.next().is_some()) {
                    return host;
                }
            }
        }
    }
    let _ = settings;
    cpal::default_host()
}

/// Dispositivos reales del sistema con un nombre que sirva para reconocerlos.
/// En Linux/ALSA se descartan los plugins internos (conversores, JACK, OSS, "descartar muestras"...)
/// y las variantes duplicadas de una misma tarjeta; si varios dispositivos se llaman igual
/// (p. ej. cuatro capturadoras iguales) se añade la tarjeta entre paréntesis.
pub fn list_devices(input: bool, settings: &Settings) -> Vec<(String, cpal::Device)> {
    let host = preferred_host(settings);
    let all: Vec<cpal::Device> = if input {
        host.input_devices().map(|d| d.collect()).unwrap_or_default()
    } else {
        host.output_devices().map(|d| d.collect()).unwrap_or_default()
    };
    let driver_of = |d: &cpal::Device| d.description().ok().and_then(|x| x.driver().map(str::to_owned));
    let mut items: Vec<(String, String, cpal::Device)> = all
        .into_iter()
        .filter_map(|d| {
            let desc = d.description().ok()?;
            Some((desc.name().to_owned(), driver_of(&d).unwrap_or_default(), d))
        })
        .collect();
    if format!("{:?}", host.id()) == "Alsa" {
        // plugins internos de ALSA que no son un dispositivo que se pueda reconocer
        const PLUGINS: [&str; 24] = [
            "default", "null", "pipewire", "pulse", "jack", "oss", "lavrate", "samplerate", "speexrate", "speex",
            "upmix", "vdownmix", "dmix", "dsnoop", "front", "surround", "iec958", "a52", "usbstream", "hdmi", "hw",
            "sysdefault", "cards", "spdif",
        ];
        let is_plugin = |drv: &str| {
            let base = drv.split(':').next().unwrap_or(drv);
            PLUGINS.iter().any(|p| base.starts_with(p))
        };
        let real: Vec<_> = items
            .iter()
            .filter(|(_, drv, _)| drv.starts_with("plughw:") || (!drv.is_empty() && !drv.contains(':') && !is_plugin(drv)))
            .cloned()
            .collect();
        if !real.is_empty() {
            // cada tarjeta sale con su nombre (CARD=Mic) y con su número (CARD=9): nos quedamos con el nombre
            let numeric = |drv: &str| {
                drv.split("CARD=").nth(1).and_then(|r| r.split(',').next()).is_some_and(|c| c.chars().all(|ch| ch.is_ascii_digit()))
            };
            let named: Vec<_> = real.iter().filter(|(_, drv, _)| !numeric(drv)).cloned().collect();
            items = if named.is_empty() { real } else { named };
        }
    }
    let counts: Vec<usize> = items.iter().map(|(n, ..)| items.iter().filter(|(m, ..)| m == n).count()).collect();
    items
        .into_iter()
        .zip(counts)
        .map(|((name, drv, dev), count)| {
            let label = if count > 1 && !drv.is_empty() {
                format!("{name} ({})", drv.split_once(':').map_or(drv.as_str(), |(_, r)| r))
            } else {
                name
            };
            (label, dev)
        })
        .collect()
}

pub fn find_device(input: bool, label: &str, settings: &Settings) -> Option<cpal::Device> {
    list_devices(input, settings).into_iter().find(|(l, _)| l == label).map(|(_, d)| d)
}

/// Nombre del dispositivo que Windows/Linux marcan como predeterminado (para mostrarlo en el desplegable)
pub fn default_label(input: bool, settings: &Settings) -> Option<String> {
    use cpal::traits::HostTrait;
    let host = preferred_host(settings);
    let device = if input { host.default_input_device() } else { host.default_output_device() };
    device
        .and_then(|d| d.description().ok())
        .map(|d| crate::input::spanish_device_name(d.name()))
}

pub fn device_labels(input: bool, settings: &Settings) -> Vec<String> {
    list_devices(input, settings).into_iter().map(|(l, _)| l).collect()
}

pub fn output_config(
    device: &cpal::Device,
    settings: &Settings,
) -> Result<cpal::SupportedStreamConfig, String> {
    // Para un par de salida distinto del 1-2 hace falta una configuración con canales suficientes.
    let need = 2 * settings.output_pair as usize + 2;
    let default = device.default_output_config().map_err(|e| e.to_string())?;
    let rate = match settings.sample_rate {
        Some(rate) => rate,
        None if default.channels() as usize >= need => {
            validate_buffer(settings.buffer_frames, default.buffer_size())?;
            return Ok(default);
        }
        None => default.sample_rate(),
    };
    // Prefer float, then the native formats supported by the device.
    let mut ranges: Vec<_> = device
        .supported_output_configs()
        .map_err(|e| e.to_string())?
        .filter(|r| r.min_sample_rate() <= rate && rate <= r.max_sample_rate())
        .filter(|r| match (settings.buffer_frames, r.buffer_size()) {
            (Some(n), cpal::SupportedBufferSize::Range { min, max }) => n >= *min && n <= *max,
            _ => true,
        })
        .collect();
    ranges.sort_by_key(|r| {
        (
            (r.channels() as usize) < need,
            r.channels() as usize != need.max(2),
            r.sample_format() != cpal::SampleFormat::F32,
        )
    });
    ranges
        .into_iter()
        .next()
        .map(|r| r.with_sample_rate(rate))
        .ok_or_else(|| format!("El dispositivo no admite {rate} Hz con el búfer solicitado"))
}

/// Configuración de entrada acorde a los ajustes guardados. A diferencia de `output_config`, un
/// búfer que el dispositivo no admita nunca hace fallar esto: sin entrada no hay grabación
/// posible, así que se cae al tamaño por defecto y se devuelve un aviso para la interfaz.
pub fn input_config(
    device: &cpal::Device,
    settings: &Settings,
) -> Result<(cpal::SupportedStreamConfig, Option<String>), String> {
    let default = device.default_input_config().map_err(|e| e.to_string())?;
    let ranges = device.supported_input_configs().map_err(|e| e.to_string())?;
    choose_input_config(default, ranges, settings)
}

/// Lógica de `input_config` separada del dispositivo real para poder probarla sin hardware.
fn choose_input_config(
    default: cpal::SupportedStreamConfig,
    ranges: impl Iterator<Item = cpal::SupportedStreamConfigRange>,
    settings: &Settings,
) -> Result<(cpal::SupportedStreamConfig, Option<String>), String> {
    let config = match settings.sample_rate {
        Some(rate) if rate != default.sample_rate() => {
            let default_channels = default.channels() as usize;
            ranges
                .filter(|r| r.min_sample_rate() <= rate && rate <= r.max_sample_rate())
                // Primero conservar (al menos) los canales del dispositivo por defecto, luego F32:
                // sin esto se podía colar un rango mono aunque el dispositivo tuviera más canales.
                .min_by_key(|r| {
                    (
                        (r.channels() as usize) < default_channels,
                        r.sample_format() != cpal::SampleFormat::F32,
                    )
                })
                .map(|r| r.with_sample_rate(rate))
                .ok_or_else(|| format!("El dispositivo de entrada no admite {rate} Hz"))?
        }
        _ => default,
    };
    let warning = match settings.buffer_frames {
        Some(frames) if validate_buffer(Some(frames), config.buffer_size()).is_err() => {
            Some(format!(
                "El búfer de entrada pedido ({frames} muestras) no lo admite esta entrada; se usa el tamaño por defecto."
            ))
        }
        _ => None,
    };
    Ok((config, warning))
}

fn validate_buffer(
    requested: Option<u32>,
    supported: &cpal::SupportedBufferSize,
) -> Result<(), String> {
    if let Some(frames) = requested {
        if frames == 0 {
            return Err("El búfer debe contener al menos una muestra".into());
        }
        if let cpal::SupportedBufferSize::Range { min, max } = supported {
            if frames < *min || frames > *max {
                return Err(format!(
                    "El dispositivo admite búferes entre {min} y {max} muestras"
                ));
            }
        }
    }
    Ok(())
}

/// Un nombre de dispositivo guardado es específico del host (ASIO/WASAPI): tras cambiar de host
/// (p. ej. al tocar "Usar ASIO") el nombre recordado puede dejar de existir. Igual que al abrir
/// de verdad el audio (`AudioEngineHandle::start`, `Recorder::start_with_monitor`), eso cae a la
/// predeterminada en vez de bloquear el guardado: negarse a guardar por un nombre obsoleto de un
/// host que ya no se usa impediría guardar cualquier otro ajuste (p. ej. monitorizar la entrada).
fn validate(settings: &Settings) -> Result<(), String> {
    let host = preferred_host(settings);
    let output = match &settings.output_device {
        Some(name) => find_device(false, name, settings).or_else(|| host.default_output_device()),
        None => host.default_output_device(),
    }
    .ok_or("No hay ninguna salida de audio disponible")?;
    output_config(&output, settings)?;
    Ok(())
}

pub struct Dialog {
    settings: Settings,
    devices: Vec<String>,
    inputs: Vec<String>,
    message: String,
    saved: bool,
    default_output: Option<String>,
    default_input: Option<String>,
    /// Medición de latencia en curso o su último resultado (ms)
    measuring: Option<std::sync::mpsc::Receiver<Result<(f32, Option<String>), String>>>,
    measured: Option<Result<(f32, Option<String>), String>>,
    /// 0 = Audio, 1 = MIDI (el resto de pestañas de `fl_tab_row` están deshabilitadas).
    pub(crate) active_tab: usize,
    /// Puertos de salida MIDI reales del sistema (vía `midir`), para la lista "Salida".
    midi_outputs: Vec<String>,
    /// Fila seleccionada en la lista "Entrada" (de `midi_ports`/`midi_failed`, pasados a `show`):
    /// a ese dispositivo se aplican "Activar"/"Tipo de controlador"/"Puerto" de debajo de la lista.
    selected_input: Option<String>,
    /// Algo de la pestaña MIDI cambió este frame: ver `take_midi_changed`.
    midi_changed: bool,
    /// Última copia de `settings.midi` ya guardada en disco/aplicada en caliente: comparar contra
    /// ella al final de `show_midi_tab` es la única forma fiable de detectar cambios, porque los
    /// widgets de `fl_pill_combo`/`fl_radio_row` no marcan su `Response` como `changed()` (combo
    /// box de egui solo lo hace en `show_index`, y `fl_radio_dot` nunca llama a `mark_changed`).
    midi_snapshot: MidiSettings,
    /// Igual que `midi_changed`/`midi_snapshot`, para la pestaña General.
    general_changed: bool,
    general_snapshot: GeneralSettings,
}

/// Valores reales leídos del motor de audio en el instante de dibujar el diálogo (no estimados).
pub struct LiveTelemetry {
    pub output_buffer_frames: u32,
    pub input_buffer_frames: u32,
    pub monitor_queue_frames: u32,
    /// Frecuencia de la entrada activa, para pasar `monitor_queue_frames` a milisegundos; `None`
    /// si no hay ninguna entrada activa (monitorizando o grabando) ahora mismo.
    pub input_sample_rate: Option<u32>,
    pub monitor_lost_frames: u32,
    pub dropped_samples: u64,
    pub output_sample_rate: u32,
    /// Xruns reales que reporta el driver, no la cola interna del monitor (eso es `monitor_lost_frames`)
    pub output_xruns: u32,
    pub input_xruns: u32,
    pub output_stream_errors: u32,
    /// Retardo de la cadena de plugins (PDC), en frames de salida: NO incluye el búfer de
    /// salida en sí. Para la latencia total de salida+plugins hay que sumarle `output_buffer_frames`.
    pub compensation_frames: u32,
    /// Si `compensation_frames` se recortó porque superaba el máximo compensable
    pub compensation_limited: bool,
    /// Lo que de verdad consiguió el hilo de audio al pedirle prioridad al sistema operativo:
    /// ver `crate::audio::PRIORITY_*`.
    pub priority_status: u8,
    /// «Safe overloads» está cediendo la prioridad ahora mismo porque el callback va justo de tiempo.
    pub safe_overload_active: bool,
    /// El motor que está sonando ahora mismo abrió de verdad el host ASIO (no solo lo pide
    /// `Settings.use_asio`, que puede estar marcado sin guardar, o haber fallado al abrir ASIO y
    /// haber caído a WASAPI). Gatea el botón «Mostrar panel ASIO».
    pub asio_active: bool,
}

impl Dialog {
    pub fn new() -> Self {
        let settings = Settings::load();
        let devices = device_labels(false, &settings);
        let inputs = device_labels(true, &settings);
        let default_output = default_label(false, &settings);
        let default_input = default_label(true, &settings);
        let midi_snapshot = settings.midi.clone();
        let general_snapshot = settings.general.clone();
        Self {
            settings,
            devices,
            inputs,
            message: String::new(),
            saved: false,
            default_output,
            default_input,
            measuring: None,
            measured: None,
            active_tab: 0,
            midi_outputs: crate::input::midi_output_devices(),
            selected_input: None,
            midi_changed: false,
            midi_snapshot,
            general_changed: false,
            general_snapshot,
        }
    }

    /// true una vez tras guardar con éxito: el programa reinicia el audio con la nueva configuración
    pub fn take_saved(&mut self) -> bool {
        std::mem::take(&mut self.saved)
    }

    /// true una vez tras cambiar algo de la pestaña MIDI (ya guardado en disco, ver
    /// `save_midi_change`): hay que volver a aplicarlo al motor en caliente (sin reabrir el audio
    /// ni recargar plugins, por eso es un flag aparte de `take_saved`).
    pub fn take_midi_changed(&mut self) -> bool {
        std::mem::take(&mut self.midi_changed)
    }

    /// Persiste solo `.midi`: relee `Settings` de disco para no guardar de paso ediciones sin
    /// confirmar de la pestaña Audio que pudiera haber en `self.settings` ahora mismo.
    fn save_midi_change(&mut self) {
        let mut on_disk = Settings::load();
        on_disk.midi = self.settings.midi.clone();
        self.message = match on_disk.save() {
            Ok(()) => {
                self.midi_changed = true;
                "Ajustes de MIDI aplicados.".into()
            }
            Err(e) => format!("No se pudo guardar MIDI: {e}"),
        };
    }

    /// true una vez tras cambiar algo de la pestaña General (ya guardado en disco, ver
    /// `save_general_change`): hay que volver a aplicarlo al motor en caliente.
    pub fn take_general_changed(&mut self) -> bool {
        std::mem::take(&mut self.general_changed)
    }

    /// Persiste solo `.general`: mismo motivo que `save_midi_change`.
    fn save_general_change(&mut self) {
        let mut on_disk = Settings::load();
        on_disk.general = self.settings.general.clone();
        self.message = match on_disk.save() {
            Ok(()) => {
                self.general_changed = true;
                "Ajustes generales aplicados.".into()
            }
            Err(e) => format!("No se pudo guardar General: {e}"),
        };
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        in_use: &str,
        live: LiveTelemetry,
        midi_ports: &[String],
        midi_failed: &[String],
        midi_disabled: &[String],
        external_sync_status: &str,
    ) -> bool {
        let mut open = true;
        // La telemetría en directo cambia sola; sin esto solo se repintaría con un evento de ratón/teclado.
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        let title = match self.active_tab {
            1 => "Ajustes - Dispositivos de Entrada / Salida MIDI",
            2 => "Ajustes - General",
            _ => "Configuración de audio",
        };
        // Alto real de la pantalla, no "lo que quepa": sin un tope explícito derivado de la
        // pantalla real, egui puede dejar la ventana atascada en un tamaño pequeño nada más
        // abrirla (si el hueco que tiene de partida ya es insuficiente, el contenido nunca llega a
        // pedir más: ver el `ScrollArea` de `show_midi_tab`, que usa este mismo valor).
        let max_height = (ctx.content_rect().height() - 40.0).max(300.0);
        egui::Window::new(title)
            // Fija: si el título (del que egui deriva el id por defecto) cambia con la pestaña,
            // la ventana "saltaría" de sitio al cambiar de pestaña en vez de quedarse donde estaba.
            .id(egui::Id::new("rustbeat_audio_settings_dialog"))
            .open(&mut open)
            .resizable(false)
            // Pegada arriba: así cabe lo más posible incluso en una ventana de ~900 px de alto.
            .default_pos(egui::pos2(20.0, 20.0))
            .default_height(max_height)
            .show(ctx, |ui| {
                // Fila de pestañas al estilo "Settings - Audio devices / mixer" de FL Studio: solo
                // Audio y MIDI hacen algo hoy en Rustbeat, el resto son placeholders deshabilitados
                // en vez de fingir una funcionalidad que no existe.
                if let Some(clicked) = theme::fl_tab_row(
                    ui,
                    &[
                        ("Audio", true),
                        ("MIDI", true),
                        ("General", true),
                        ("Archivo", true),
                        ("Tema", false),
                        ("Proyecto", false),
                        ("Info", false),
                        ("Depurar", false),
                        ("Cuenta", false),
                        ("Acerca de", true),
                    ],
                    self.active_tab,
                    "No implementado todavía en Rustbeat.",
                ) {
                    self.active_tab = clicked;
                }
                ui.add_space(6.0);

                if self.active_tab == 1 {
                    self.show_midi_tab(ui, midi_ports, midi_failed, midi_disabled, external_sync_status);
                    return;
                }
                if self.active_tab == 2 {
                    self.show_general_tab(ui);
                    return;
                }
                if self.active_tab == 3 {
                    self.show_archivo_tab(ui);
                    return;
                }
                if self.active_tab == 9 {
                    self.show_acerca_tab(ui);
                    return;
                }
                // Mismo motivo que el `ScrollArea` de `show_general_tab`: a más del 100% de
                // escala de interfaz (Ajustes > General), esta pestaña ya no cabe entera en
                // pantallas de ~900 px y sin esto el botón «Guardar configuración» quedaba
                // inalcanzable, cortado fuera de la ventana sin barra para bajar hasta él.
                let max_height = (ui.ctx().content_rect().bottom() - ui.cursor().top() - 35.0).max(200.0);
                egui::ScrollArea::vertical().max_height(max_height).show(ui, |ui| {
                theme::fl_section_card(ui, "Entrada / salida", |ui| {
                #[cfg(all(windows, feature = "asio"))]
                {
                    if theme::fl_radio_row(ui, &mut self.settings.use_asio, "Usar ASIO en vez de WASAPI", theme::FL_GREEN)
                        .on_hover_text("Solo si tienes instalado un driver ASIO para tu interfaz. Cambia los nombres de dispositivo disponibles: vuelve a elegir salida y entrada después de activarlo o desactivarlo, y pulsa «Buscar de nuevo».")
                        .changed()
                    {
                        self.devices = device_labels(false, &self.settings);
                        self.inputs = device_labels(true, &self.settings);
                        self.default_output = default_label(false, &self.settings);
                        self.default_input = default_label(true, &self.settings);
                    }
                }
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "Detectados: {} de salida, {} de entrada",
                        self.devices.len(),
                        self.inputs.len()
                    ));
                    if ui
                        .button("Buscar de nuevo")
                        .on_hover_text("Vuelve a pedir la lista al sistema (tras conectar un micrófono o unos auriculares)")
                        .clicked()
                    {
                        self.devices = device_labels(false, &self.settings);
                        self.inputs = device_labels(true, &self.settings);
                        self.default_output = default_label(false, &self.settings);
                        self.default_input = default_label(true, &self.settings);
                    }
                });
                if self.inputs.is_empty() {
                    ui.colored_label(
                        egui::Color32::from_rgb(235, 160, 70),
                        "El sistema no ofrece ninguna entrada de audio a este programa.",
                    );
                }
                let system_output = match &self.default_output {
                    Some(name) => format!("Predeterminada del sistema ({name})"),
                    None => "Predeterminada del sistema (ninguna)".to_string(),
                };
                let system_input = match &self.default_input {
                    Some(name) => format!("Predeterminada del sistema ({name})"),
                    None => "Predeterminada del sistema (ninguna)".to_string(),
                };
                if std::env::var("SESSIONNAME").is_ok_and(|s| s.to_uppercase().starts_with("RDP")) {
                    ui.colored_label(
                        egui::Color32::from_rgb(235, 160, 70),
                        "Esta sesión es de Escritorio remoto: Windows solo deja ver «Audio remoto» y oculta los dispositivos del equipo donde corre el programa (micrófonos USB, auriculares…). Si el micrófono está conectado a ESTE equipo: en la conexión de Escritorio remoto, Mostrar opciones → Recursos locales → Audio remoto → Configuración → Reproducción «Reproducir en el equipo remoto» y Grabación «No grabar»; vuelve a conectar. Si está en TU equipo (el que ves la pantalla): Grabación «Grabar desde este equipo». O abre el programa con teclado y pantalla del propio equipo.",
                    );
                } else if self.devices.is_empty() {
                    ui.colored_label(egui::Color32::from_rgb(235, 160, 70), "Windows solo ofrece la salida predeterminada (por ejemplo en sesiones de escritorio remoto, donde el audio va por «Audio remoto»).");
                }
                ui.add_space(2.0);
                // Rejilla control-izquierda / etiqueta-derecha: así se alinean las etiquetas en
                // columna, como en el panel de FL Studio, en vez de ir pegadas a cada combo.
                egui::Grid::new("audio_io_grid")
                    .num_columns(2)
                    .spacing([10.0, 6.0])
                    .show(ui, |ui| {
                        theme::fl_pill_combo(
                            "salida_combo",
                            self.settings
                                .output_device
                                .as_deref()
                                .unwrap_or(&system_output),
                            220.0,
                        )
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.settings.output_device,
                                    None,
                                    &system_output,
                                );
                                for name in &self.devices {
                                    ui.selectable_value(
                                        &mut self.settings.output_device,
                                        Some(name.clone()),
                                        name,
                                    );
                                }
                            });
                        ui.label("Salida");
                        ui.end_row();

                        theme::fl_pill_combo(
                            "par_combo",
                            &format!(
                                "{}-{}",
                                self.settings.output_pair * 2 + 1,
                                self.settings.output_pair * 2 + 2
                            ),
                            220.0,
                        )
                            .show_ui(ui, |ui| {
                                for pair in 0..8u16 {
                                    ui.selectable_value(
                                        &mut self.settings.output_pair,
                                        pair,
                                        format!("{}-{}", pair * 2 + 1, pair * 2 + 2),
                                    );
                                }
                            });
                        ui.label("Par de salidas");
                        ui.end_row();

                        theme::fl_pill_combo(
                            "entrada_combo",
                            self.settings
                                .input_device
                                .as_deref()
                                .unwrap_or(&system_input),
                            220.0,
                        )
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.settings.input_device,
                                    None,
                                    &system_input,
                                );
                                for name in &self.inputs {
                                    ui.selectable_value(
                                        &mut self.settings.input_device,
                                        Some(name.clone()),
                                        name,
                                    );
                                }
                            });
                        ui.label("Entrada de grabación");
                        ui.end_row();

                        theme::fl_pill_combo(
                            "frecuencia_combo",
                            &self.settings
                                .sample_rate
                                .map(|r| format!("{r} Hz"))
                                .unwrap_or("Automática".into()),
                            130.0,
                        )
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.settings.sample_rate, None, "Automática");
                                for rate in [44100, 48000, 88200, 96000, 192000] {
                                    ui.selectable_value(
                                        &mut self.settings.sample_rate,
                                        Some(rate),
                                        format!("{rate} Hz"),
                                    );
                                }
                            });
                        ui.label("Frecuencia (Hz)");
                        ui.end_row();

                        theme::fl_pill_combo(
                            "buffer_combo",
                            &self.settings
                                .buffer_frames
                                .map(|n| format!("{n} muestras"))
                                .unwrap_or("Automático".into()),
                            130.0,
                        )
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.settings.buffer_frames, None, "Automático");
                                for n in [64, 128, 256, 512, 1024, 2048] {
                                    ui.selectable_value(
                                        &mut self.settings.buffer_frames,
                                        Some(n),
                                        format!("{n} muestras"),
                                    );
                                }
                            });
                        ui.label("Búfer");
                        ui.end_row();
                    });
                ui.add_space(4.0);
                theme::fl_radio_row(ui, &mut self.settings.auto_close, "Cierre automático", theme::FL_GREEN)
                    .on_hover_text("Suelta el dispositivo de audio cuando la ventana pierde el foco, para que otro programa pueda usarlo mientras tanto, y lo reabre al recuperarlo. Nunca mientras se reproduce o se graba. Se aplica al guardar.");
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("Estado:");
                    if in_use.is_empty() {
                        ui.colored_label(egui::Color32::from_rgb(235, 160, 70), "Sin dispositivo");
                    } else {
                        ui.colored_label(theme::FL_GREEN, "Abierto");
                        ui.label(egui::RichText::new(in_use).weak());
                    }
                });
                // "Salida + plugins" es el búfer de salida real MÁS el retardo de la cadena de
                // plugins (PDC): `compensation_frames` por sí solo es solo el PDC.
                let total_out = live.output_buffer_frames + live.compensation_frames;
                let total_ms = total_out as f32 * 1000.0 / live.output_sample_rate.max(1) as f32;
                let input_part = match live.input_sample_rate {
                    Some(rate) if rate > 0 => {
                        format!("entrada: {} muestras", live.input_buffer_frames)
                    }
                    _ => "entrada: sin actividad".to_string(),
                };
                ui.label(
                    egui::RichText::new(format!(
                        "Latencia: {input_part}, salida: {} muestras, salida + plugins: {total_out} muestras ({total_ms:.0} ms){}",
                        live.output_buffer_frames,
                        if live.compensation_limited { " (recortada al máximo compensable)" } else { "" },
                    ))
                    .weak(),
                );

                egui::Frame::new()
                    .fill(theme::BG_WELL)
                    .corner_radius(4)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.scope(|ui| {
                                ui.set_width(260.0);
                                ui.vertical_centered(|ui| {
                                    if let (Some(n), Some(rate)) =
                                        (self.settings.buffer_frames, self.settings.sample_rate)
                                    {
                                        ui.label(format!(
                                            "Búfer: {n} muestras ({:.0} ms)",
                                            n as f32 * 1000.0 / rate as f32
                                        ))
                                        .on_hover_text("No incluye entrada, drivers ni plugins.");
                                    } else {
                                        ui.label(egui::RichText::new("Búfer: automático").weak());
                                    }
                                    // Deshabilitado salvo en Windows con ASIO activado: lo
                                    // pintamos siempre como botón, nunca como texto suelto, para
                                    // no sugerir que es solo una etiqueta en las plataformas donde
                                    // no aplica.
                                    // El motor activo de verdad, no el ajuste sin guardar: si el
                                    // usuario acaba de marcar la casilla, o ASIO falló al abrir y
                                    // se cayó a WASAPI, el panel sigue deshabilitado hasta que el
                                    // motor realmente abra ASIO (ver `AudioEngineHandle::start`).
                                    let asio_available = live.asio_active;
                                    let clicked = ui
                                        .add_enabled(asio_available, egui::Button::new("Mostrar panel ASIO"))
                                        .on_disabled_hover_text("Solo disponible con ASIO activado en Windows.")
                                        .on_hover_text("Abre la ventana de ajustes del propio driver ASIO (sin probar en Windows real: avisa aquí mismo si algo falla).")
                                        .clicked();
                                    #[cfg(all(windows, feature = "asio"))]
                                    if clicked {
                                        self.message = match asio_sys::show_control_panel() {
                                            // ponytail: ASIOControlPanel() puede devolver Ok sin que
                                            // se vea ninguna ventana (driver sin panel propio, o
                                            // panel abierto sin foco detrás de Rustbeat) — sin
                                            // hardware Windows a mano no se puede distinguir cuál es
                                            // el caso, así que lo dejamos también en stderr para
                                            // poder revisarlo tras relanzar con salida redirigida a
                                            // un archivo.
                                            Ok(()) => {
                                                eprintln!("asio_sys::show_control_panel() -> Ok");
                                                "Panel ASIO abierto (si no ves ninguna ventana nueva, puede que esté detrás de esta o que el driver no tenga panel propio).".to_string()
                                            }
                                            Err(e) => {
                                                eprintln!("asio_sys::show_control_panel() -> Err: {e}");
                                                format!("No se pudo abrir el panel ASIO: {e}")
                                            }
                                        };
                                    }
                                    #[cfg(not(all(windows, feature = "asio")))]
                                    let _ = clicked;
                                });
                            });
                            ui.add_space(24.0);
                            ui.vertical(|ui| {
                                disabled_label_radio(ui, "Mezclar en conmutación de búfer", true, "Así funciona siempre Rustbeat ahora mismo (y no es solo cosa de ASIO): el propio callback del dispositivo de audio es quien mezcla el bloque, para la mínima latencia. Lo contrario (apagar esto) pediría un hilo aparte que vaya renderizando por delante en una cola y que el callback solo copie de ahí, más seguro ante bloqueos puntuales a cambio de un búfer más de retardo: un cambio de arquitectura pendiente, no implementado todavía.", theme::FL_GREEN);
                                disabled_label_radio(ui, "Triple búfer", false, "No implementado: necesita primero la cola de la que depende «Mezclar en conmutación de búfer» (desactivarlo); este añadiría un bloque más de margen en esa cola para no cortarse cerca del 100% de CPU.", theme::FL_GREEN);
                            });
                        });
                    });

                ui.horizontal(|ui| {
                    let priority_label = match self.settings.audio_thread_priority {
                        1 => "Alta",
                        2 => "Máxima",
                        _ => "Normal",
                    };
                    theme::fl_pill_combo("prioridad_combo", priority_label, 110.0).show_ui(ui, |ui| {
                        for (level, label) in [(0u8, "Normal"), (1, "Alta"), (2, "Máxima")] {
                            ui.selectable_value(&mut self.settings.audio_thread_priority, level, label);
                        }
                    });
                    ui.label("Prioridad")
                        .on_hover_text("Prioridad pedida al sistema operativo para el hilo de audio. Se aplica al guardar.");
                    let status = match live.priority_status {
                        crate::audio::PRIORITY_REALTIME => Some(("✓ tiempo real", theme::FL_GREEN)),
                        crate::audio::PRIORITY_NICE_ONLY => Some(("✓ nice, sin tiempo real", egui::Color32::from_rgb(235, 160, 70))),
                        crate::audio::PRIORITY_DENIED => Some(("✗ el sistema la denegó", theme::FL_RED)),
                        _ => None,
                    };
                    if let Some((text, color)) = status {
                        ui.colored_label(color, text)
                            .on_hover_text("Lo que de verdad concedió el sistema operativo al pedir la prioridad elegida arriba, no lo que se pidió.");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let total_xruns = live.output_xruns + live.input_xruns;
                        ui.label(
                            egui::RichText::new(format!("{total_xruns} underruns"))
                                .color(if total_xruns > 0 {
                                    egui::Color32::from_rgb(235, 160, 70)
                                } else {
                                    ui.visuals().weak_text_color()
                                }),
                        )
                        .on_hover_text(format!(
                            "Xruns reales que reporta el driver: {} en la salida, {} en la entrada{}.",
                            live.output_xruns,
                            live.input_xruns,
                            if live.output_stream_errors > 0 {
                                format!(" (+{} otros errores de salida)", live.output_stream_errors)
                            } else {
                                String::new()
                            }
                        ));
                    });
                });
                ui.horizontal(|ui| {
                    theme::fl_radio_row(ui, &mut self.settings.safe_overloads, "Overloads seguros", theme::FL_RED)
                        .on_hover_text("Si el hilo de audio va muy justo de tiempo varias veces seguidas, baja su prioridad de vuelta a la normal del sistema para no congelar el resto del programa, y la restaura en cuanto el CPU respira. Se aplica al guardar.");
                    if live.safe_overload_active {
                        ui.colored_label(egui::Color32::from_rgb(235, 160, 70), "⚠ cediendo prioridad ahora mismo (sobrecarga)")
                            .on_hover_text("El hilo de audio ha bajado su prioridad porque iba muy justo de tiempo; volverá a la pedida en «Prioridad» en cuanto el CPU respire.");
                    }
                });
                ui.separator();
                // El manual de FL describe "Playback tracking" como un desplegable de 3 opciones
                // (Driver/Hybrid/Mixer) que elige de dónde saca el motor su posición de reproducción.
                // Rustbeat solo tiene una fuente posible (los frames ya procesados por el propio
                // motor): no hay nada que elegir ahí. Lo que sí existía ya era este interruptor,
                // que decide si la toma se alinea con los tiempos reales que informa el driver
                // (frente a confiar solo en el offset manual de abajo); no es lo mismo que el
                // desplegable de FL, así que no se etiqueta como si lo fuera.
                ui.horizontal(|ui| {
                    let mut automatic = !self.settings.disable_recording_alignment;
                    if theme::fl_radio_row(ui, &mut automatic, "Alinear grabación con el driver", theme::FL_GREEN)
                        .on_hover_text("Compensa la grabación con los tiempos reales que informa el driver de audio. Si se desactiva, solo se usa el ajuste manual de «Adelanto».")
                        .clicked()
                    {
                        self.settings.disable_recording_alignment = !automatic;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::DragValue::new(&mut self.settings.recording_offset_ms)
                                .range(-2000.0..=2000.0)
                                .speed(0.5)
                                .suffix(" ms"),
                        );
                        theme::fl_offset_slider(ui, &mut self.settings.recording_offset_ms, -2000.0..=2000.0)
                            .on_hover_text("Ajuste manual (equivalente a «Offset»): positivo adelanta la toma, negativo la retrasa. Arrastra o haz clic en la línea.");
                        ui.label("Adelanto");
                    });
                });
                }); // cierra fl_section_card("Entrada / salida")

                ui.add_space(8.0);
                theme::fl_section_card(ui, "CPU", |ui| {
                ui.columns(2, |cols| {
                    theme::fl_radio_row(&mut cols[0], &mut self.settings.multithread_generators, "Procesado multihilo de generadores", theme::FL_GREEN)
                        .on_hover_text("Pide el bloque a los plugins aislados (CLAP/VST3 en proceso aparte) en paralelo en vez de uno detrás de otro. Los generadores propios de Rustbeat y los plugins en el mismo proceso siguen en el único hilo de audio: no hay garantía de que admitan que se les llame desde otro hilo. Se aplica al guardar.");
                    theme::fl_label_radio_row(&mut cols[1], "Desactivado inteligente", &mut self.settings.smart_disable, theme::FL_GREEN)
                        .on_hover_text("Tras unos segundos sin ningún sonido, deja de procesar el motor entero hasta que vuelva a haber actividad. Desactívalo si algún plugin necesita que se le siga llamando aunque esté en silencio. No es exactamente el «Smart disable» de FL (ese apaga generadores sueltos; esto apaga todo el motor a la vez), pero persigue lo mismo. Se aplica al guardar.");
                    theme::fl_radio_row(&mut cols[0], &mut self.settings.multithread_mixer, "Procesado multihilo del mezclador", theme::FL_GREEN)
                        .on_hover_text("Reparte entre hilos las pistas del Mezclador de una misma tanda (sin envíos entre sí) que tengan al menos un plugin aislado en otro proceso y en las que todos sus plugins activos lo sean (los efectos nativos de Rustbeat en la misma pista no lo impiden): esas llamadas se bloquean esperando su propio socket, así que varias a la vez de verdad solapan esa espera. Una pista sin ningún plugin aislado, o que comparta la misma instancia de plugin con otra de la tanda, se queda en serie. El beneficio depende de cuántas pistas así haya a la vez y de lo lento que responda cada plugin: con pocas pistas puede no notarse, o incluso ir un poco peor por el reparto entre hilos. Se aplica al guardar.");
                    disabled_radio(&mut cols[1], false, "Alinear duración de tick", "No implementado: en FL es un ajuste de depuración para plugins VST/AU con clics o errores de tiempo al renderizar, relacionado con el tick (la unidad de tiempo más pequeña del secuenciador, en PPQN). Sin un caso concreto que arreglar en Rustbeat, no hay un comportamiento claro que activar.", theme::FL_GREEN);
                });
                });

                ui.add_space(8.0);
                theme::fl_section_card(ui, "Mezclador", |ui| {
                ui.horizontal(|ui| {
                    theme::fl_pill_combo("resampling_combo", self.settings.resampling_quality.label(), 170.0)
                        .show_ui(ui, |ui| {
                            for q in ResamplingQuality::ALL {
                                ui.selectable_value(&mut self.settings.resampling_quality, q, q.label());
                            }
                        });
                    ui.label("Calidad de remuestreo")
                        .on_hover_text("Interpolación al reproducir una muestra (Sampler) transpuesta a otra nota. Se aplica al guardar.");
                });
                ui.horizontal(|ui| {
                    track_picker(ui, "preview_track_combo", &mut self.settings.preview_track)
                        .on_hover_text("Pista del Mezclador por la que sale el sonido al pinchar una muestra en el navegador. Se aplica al guardar.");
                    ui.label("Pista de preescucha");
                    ui.add_space(16.0);
                    track_picker(ui, "metronome_track_combo", &mut self.settings.metronome_track)
                        .on_hover_text("Pista del Mezclador por la que sale el clic del metrónomo, para poder meterle efectos o bajarle el volumen aparte. Se aplica al guardar.");
                    ui.label("Pista del metrónomo");
                });
                ui.columns(2, |cols| {
                    theme::fl_radio_row(&mut cols[0], &mut self.settings.play_truncated_notes_on_transport, "Reproducir notas truncadas en transporte", theme::FL_GREEN)
                        .on_hover_text("Al arrancar el transporte o saltar a mitad de una nota que ya estaba sonando, la dispara igualmente con la duración que le queda, en vez de perdérsela entera. Se aplica al guardar.");
                    theme::fl_label_radio_row(&mut cols[1], "Reiniciar plugins en transporte", &mut self.settings.reset_plugins_on_transport, theme::FL_GREEN)
                        .on_hover_text("Al reproducir, parar o saltar a otro punto, reinicia envolventes, LFOs, filtros y voces de todos los plugins (CLAP, VST3 y los efectos incorporados) para que cada pasada suene igual. Puede causar un pequeño chasquido en algunos plugins al reiniciarlos; desactívalo si notas eso al cambiar de posición. Se aplica al guardar.");
                });
                ui.add_enabled_ui(false, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut 10));
                        ui.label("Ranuras de efecto en pistas nuevas");
                    });
                })
                .response
                .on_disabled_hover_text("No aplica: en Rustbeat las ranuras de inserción se añaden sin límite fijo con «+FX».");
                }); // cierra fl_section_card("Mezclador")

                ui.add_space(10.0);
                ui.label(egui::RichText::new("Grabación").strong());
                ui.checkbox(&mut self.settings.monitor_input, "Escuchar lo que grabo (monitorizar la entrada)")
                    .on_hover_text("Oyes la entrada en directo, grabando o no, para probarla. Usa auriculares: con altavoces el sonido se cuela en el micrófono. Al guardar se aplica.");
                if let Some(rate) = live.input_sample_rate.filter(|r| *r > 0) {
                    let queue_ms = live.monitor_queue_frames as f32 * 1000.0 / rate as f32;
                    ui.label(
                        egui::RichText::new(format!(
                            "Cola del monitor: {} muestras ({queue_ms:.1} ms), {} recortadas o perdidas (incluye los recortes normales de reajuste), {} muestras descartadas por desbordamiento.",
                            live.monitor_queue_frames,
                            live.monitor_lost_frames,
                            live.dropped_samples,
                        ))
                        .weak(),
                    );
                }
                if let Some(rx) = &self.measuring {
                    if let Ok(result) = rx.try_recv() {
                        self.measured = Some(result);
                        self.measuring = None;
                    } else {
                        ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    }
                }
                ui.horizontal(|ui| {
                    let busy = self.measuring.is_some();
                    if ui
                        .add_enabled(!busy, egui::Button::new("Medir latencia"))
                        .on_hover_text("Suena un chasquido por la salida elegida y se mide cuánto tarda en volver por la entrada elegida. Conecta la salida a la entrada con un cable (o acerca el micrófono al altavoz).")
                        .clicked()
                    {
                        let settings = self.settings.clone();
                        let (tx, rx) = std::sync::mpsc::channel();
                        std::thread::spawn(move || {
                            let _ = tx.send(crate::latency::measure(&settings));
                        });
                        self.measuring = Some(rx);
                        self.measured = None;
                    }
                    if busy {
                        ui.spinner();
                        ui.label("Midiendo…");
                    }
                    match &self.measured {
                        Some(Ok((ms, warning))) => {
                            ui.label(format!("Latencia de ida y vuelta: {ms:.1} ms"));
                            if ui.button("Usar para adelantar la grabación").clicked() {
                                self.settings.recording_offset_ms = *ms;
                            }
                            if let Some(warning) = warning {
                                ui.colored_label(egui::Color32::from_rgb(235, 160, 70), warning);
                            }
                        }
                        Some(Err(e)) => {
                            ui.colored_label(egui::Color32::from_rgb(240, 150, 60), e);
                        }
                        None => {}
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("Carpeta de grabaciones…").clicked() {
                        if let Some(path) = rfd::FileDialog::new().pick_folder() {
                            self.settings.recording_directory = Some(path);
                        }
                    }
                    if ui.button("Predeterminada").clicked() {
                        self.settings.recording_directory = None;
                    }
                });
                if let Some(path) = &self.settings.recording_directory {
                    ui.label(path.display().to_string());
                }

                ui.add_space(6.0);
                ui.label("Un búfer menor reduce el retardo y exige más al procesador.");
                ui.label("Al guardar, el audio se reinicia con la salida y la entrada elegidas (los plugins se vuelven a cargar).");
                if ui.button("Guardar configuración").clicked() {
                    self.message = match validate(&self.settings)
                        .and_then(|()| self.settings.save())
                    {
                        Ok(()) => {
                            self.saved = true;
                            "Configuración guardada y aplicada.".into()
                        }
                        Err(e) => format!("No se pudo guardar: {e}"),
                    };
                }
                ui.label(&self.message);
                });
            });
        open
    }

    /// Pestaña MIDI: dispositivos de entrada/salida, sincronización y funciones por canal, al
    /// estilo "Settings - MIDI" de FL. `midi_ports`/`midi_failed`/`midi_disabled` son los puertos
    /// de entrada que `MidiHub` consiguió conectar, no consiguió, o no intentó por estar
    /// desactivados (viven en `App`, no aquí; sin esta tercera lista un puerto desactivado
    /// desaparecía del todo y no había forma de reactivarlo).
    fn show_midi_tab(
        &mut self,
        ui: &mut egui::Ui,
        midi_ports: &[String],
        midi_failed: &[String],
        midi_disabled: &[String],
        external_sync_status: &str,
    ) {
        // 0 = "desactivado"/Omni según `zero_label`, 1..=16 = canal MIDI concreto. Cerrado muestra
        // solo el número (o "---" si está apagado), como en FL: el texto completo ("Desactivado",
        // etc.) solo aparece dentro del propio desplegable, para no ensanchar la fila.
        let channel_picker = |ui: &mut egui::Ui, id: &str, value: &mut u8, zero_label: &str| {
            let closed_label = if *value == 0 { "---".to_string() } else { value.to_string() };
            theme::fl_pill_combo(id, &closed_label, 56.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(value, 0, zero_label);
                    for ch in 1..=16u8 {
                        ui.selectable_value(value, ch, format!("Canal {ch}"));
                    }
                })
                .response
        };

        // Medido desde donde el cursor ya está (no desde arriba del todo de la pantalla, como
        // hacía antes): si no, a más del 100% de escala de interfaz (Ajustes > General) la
        // ventana intentaba crecer más allá del borde inferior real de la pantalla por el hueco
        // que ya ocupaba la fila de pestañas encima.
        let max_height = (ui.ctx().content_rect().bottom() - ui.cursor().top() - 35.0).max(200.0);
        egui::ScrollArea::vertical().max_height(max_height).show(ui, |ui| {
        theme::fl_section_card(ui, "Salida", |ui| {
                egui::Frame::new().fill(theme::BG_WELL).corner_radius(4).inner_margin(6.0).show(ui, |ui| {
                    ui.set_min_height(70.0);
                    ui.set_min_width(ui.available_width());
                    if self.midi_outputs.is_empty() {
                        ui.weak("Sin puertos de salida MIDI detectados.");
                    }
                    for name in self.midi_outputs.clone() {
                        let selected = self.settings.midi.output_device.as_deref() == Some(name.as_str());
                        if ui.selectable_label(selected, &name).clicked() {
                            self.settings.midi.output_device = Some(name);
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    theme::fl_radio_row(ui, &mut self.settings.midi.send_master_sync, "Enviar master sync", theme::FL_GREEN)
                        .on_hover_text("Manda los comandos de transporte (play/stop/continuar) de Rustbeat al dispositivo de salida elegido, como reloj MIDI a 24 ppqn. No lo actives si el dispositivo no espera control de transporte: puede comportarse de forma imprevisible.");
                    ui.add_space(16.0);
                    theme::fl_radio_row(ui, &mut self.settings.midi.send_all_notes_off, "Enviar todos los 'note off'", theme::FL_GREEN)
                        .on_hover_text("Manda \"All notes off\" y \"All sound off\" a los 16 canales al activar/desactivar la salida y al terminar una exportación, para no dejar notas colgadas en el sintetizador externo. Actívalo salvo que dé problemas con tu dispositivo.");
                });
                ui.horizontal(|ui| {
                    disabled_radio(ui, false, "Puerto: 0", "No implementado: este número solo sirve para que un plugin «MIDI Out» elija a qué interfaz mandar cada instancia; Rustbeat no tiene ese plugin.", theme::FL_GREEN);
                    ui.add_space(16.0);
                    theme::fl_pill_combo("sync_type_combo", self.settings.midi.sync_type.label(), 140.0).show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.settings.midi.sync_type, MidiSyncType::Clock, MidiSyncType::Clock.label());
                    });
                    ui.label("Tipo de sincronización");
                });
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut self.settings.midi.master_sync_offset_ms).range(0.0..=2000.0).speed(0.5).suffix(" ms"))
                        .on_hover_text("Retrasa el reloj/transporte que se manda, para compensar un sintetizador externo lento. Solo retrasa: no hay forma de mandarlo antes de tiempo.");
                    ui.label("Sincronización maestra (milisegundos)");
                });
            });

            ui.add_space(8.0);
            theme::fl_section_card(ui, "Entrada", |ui| {
                egui::Frame::new().fill(theme::BG_WELL).corner_radius(4).inner_margin(6.0).show(ui, |ui| {
                    ui.set_min_height(100.0);
                    ui.set_min_width(ui.available_width());
                    if midi_ports.is_empty() && midi_failed.is_empty() && midi_disabled.is_empty() {
                        ui.weak("Sin controladores MIDI detectados.");
                    }
                    for name in midi_ports.iter().chain(midi_failed.iter()).chain(midi_disabled.iter()) {
                        let selected = self.selected_input.as_deref() == Some(name.as_str());
                        ui.horizontal(|ui| {
                            if ui.selectable_label(selected, name).clicked() {
                                self.selected_input = Some(name.clone());
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if midi_failed.contains(name) {
                                    ui.colored_label(theme::FL_RED, "FAIL");
                                } else if midi_disabled.contains(name) {
                                    ui.weak("apagado");
                                }
                                ui.weak("(genérico)");
                            });
                        });
                    }
                });
                if self.selected_input.is_none() {
                    self.selected_input = midi_ports.first().or(midi_failed.first()).or(midi_disabled.first()).cloned();
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if let Some(name) = self.selected_input.clone() {
                        let mut enabled = self.settings.midi.input_enabled.get(&name).copied().unwrap_or(true);
                        let resp = theme::fl_radio_row(ui, &mut enabled, "Activar", theme::FL_GREEN)
                            .on_hover_text("Desactívalo para que Rustbeat ignore este controlador (p. ej. uno que solo quieres usar con otro programa a la vez). Sigue en esta lista, solo que sin conectarse.");
                        // Solo escribe si de verdad se tocó: solo seleccionar una fila de la lista
                        // no debe reescribir el mapa entero (y disparar un reescaneo MIDI) cada frame.
                        if resp.changed() {
                            self.settings.midi.input_enabled.insert(name, enabled);
                        }
                    } else {
                        disabled_radio(ui, true, "Activar", "Sin ningún controlador detectado todavía.", theme::FL_GREEN);
                    }
                    ui.add_space(16.0);
                    disabled_radio(ui, false, "Tipo de controlador: (genérico)", "No implementado: Rustbeat no tiene perfiles/drivers por controlador concreto, todos se tratan igual.", theme::FL_GREEN);
                    ui.add_space(16.0);
                    disabled_radio(ui, false, "Puerto: 0", "No implementado: este número es para varios controladores a la vez con «Performance Mode», que Rustbeat no tiene.", theme::FL_GREEN);
                });
                ui.add_space(4.0);
                // Dos columnas, como en FL: izquierda = cómo se interpreta la nota/CC, derecha =
                // qué canal MIDI dispara una función especial. Un `Grid` de 2 columnas (no 4):
                // cada celda agrupa su control y su etiqueta en un `horizontal` propio, así el
                // ancho de cada columna lo decide el contenido real de esa mitad y no desborda
                // `CARD_WIDTH` como pasaba con 4 columnas sueltas.
                egui::Grid::new("midi_channel_grid").num_columns(2).spacing([20.0, 6.0]).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        theme::fl_pill_combo("velocity_curve_combo", self.settings.midi.velocity_curve.label(), 120.0).show_ui(ui, |ui| {
                            for c in VelocityCurve::ALL {
                                ui.selectable_value(&mut self.settings.midi.velocity_curve, c, c.label());
                            }
                        });
                        ui.label("Velocidad \"Note on\" →");
                    });
                    ui.horizontal(|ui| {
                        ui.label("Vista previa Omni canal MIDI");
                        channel_picker(ui, "omni_channel_combo", &mut self.settings.midi.omni_preview_channel, "Desactivado")
                            .on_hover_text("En este canal, cada tecla dispara el canal del Channel Rack de su mismo índice (empezando en Do4) en vez del canal seleccionado: pensado para percusión, un pad por tecla.");
                    });
                    ui.end_row();

                    ui.horizontal(|ui| {
                        disabled_radio(ui, false, "Sin curva", "No implementado: ningún instrumento de Rustbeat reacciona todavía a la velocidad de soltado de una nota.", theme::FL_GREEN);
                        ui.label("Velocidad liberación →");
                    });
                    ui.horizontal(|ui| {
                        ui.label("Salto de marcador de canción canal MIDI");
                        channel_picker(ui, "marker_channel_combo", &mut self.settings.midi.marker_jump_channel, "Desactivado");
                    });
                    ui.end_row();

                    ui.horizontal(|ui| {
                        theme::fl_radio_row(ui, &mut self.settings.midi.pickup, "Pickup", theme::FL_GREEN)
                            .on_hover_text("Un control físico vinculado no mueve el parámetro hasta que su posición coincide con el valor actual: evita el salto brusco al coger un fader que no está donde quedó el parámetro.");
                        ui.label("(Modo toma de control)");
                    });
                    ui.horizontal(|ui| {
                        ui.label("Modo Performance canal MIDI");
                        disabled_radio(ui, false, "Ninguno", "No implementado: Rustbeat no tiene «Performance Mode» (disparo de patrones/clips en vivo desde el teclado).", theme::FL_GREEN);
                    });
                    ui.end_row();

                    ui.horizontal(|ui| {
                        theme::fl_radio_dot(ui, &mut self.settings.midi.auto_accept_controller, theme::FL_GREEN)
                            .on_hover_text("Al «aprender» un vínculo, se cierra y se vincula en cuanto llega el primer control que encaja. Desactívalo para confirmarlo tú a mano (útil si varios controles podrían encajar a la vez).");
                        ui.label("Autoaceptar controlador detectado");
                    });
                    ui.horizontal(|ui| {
                        ui.label("canal MIDI de silenciado de generador");
                        channel_picker(ui, "mute_channel_combo", &mut self.settings.midi.generator_mute_channel, "Desactivado");
                    });
                    ui.end_row();

                    ui.horizontal(|ui| {
                        theme::fl_radio_dot(ui, &mut self.settings.midi.pedal_controls_note_off, theme::FL_GREEN)
                            .on_hover_text("El pedal de sustain (CC 64) alarga la duración de las notas en Rustbeat. Desactívalo si quieres que llegue como CC normal (p. ej. para el sustain nativo de un VST/CLAP).");
                        ui.label("El pedal controla la 'note off'");
                    });
                    ui.horizontal(|ui| {
                        theme::fl_radio_dot(ui, &mut self.settings.midi.toggle_on_release, theme::FL_GREEN)
                            .on_hover_text("El silenciado por MIDI cambia al pulsar y vuelve al soltar (momentáneo), en vez de necesitar una segunda pulsación para revertirlo.");
                        ui.label("Alternar al soltar");
                    });
                    ui.end_row();
                });
            });

            ui.add_space(8.0);
            theme::fl_section_card(ui, "Sincronización externa", |ui| {
                ui.horizontal(|ui| {
                    let label = self.settings.midi.external_sync_device.as_deref().unwrap_or("Inactivo").to_string();
                    theme::fl_pill_combo("external_sync_combo", &label, 220.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.settings.midi.external_sync_device, None, "Inactivo");
                            for name in midi_ports {
                                ui.selectable_value(&mut self.settings.midi.external_sync_device, Some(name.clone()), name);
                            }
                        })
                        .response
                        .on_hover_text("Puerto de entrada del que Rustbeat toma el reloj/transporte en vez de usar el suyo propio.");
                    ui.label("Sincronización externa");
                });
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut self.settings.midi.external_sync_offset_ms).range(0.0..=2000.0).speed(0.5).suffix(" ms"))
                        .on_hover_text("Retraso al reaccionar al reloj/transporte externo, para compensar jitter o un dispositivo lento. No hay forma de responder antes de recibir el mensaje, así que no se puede adelantar.");
                    ui.label("Sincronización externa (milisegundos)");
                });
                ui.label(format!("Estado: {external_sync_status}"));
            });

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Actualizar dispositivos").clicked() {
                    self.midi_outputs = crate::input::midi_output_devices();
                    // No cambia nada de `settings.midi` (así que el chequeo de diferencias de más
                    // abajo no lo detectaría solo): fuerza igualmente un reescaneo de entradas.
                    self.midi_changed = true;
                }
                if ui
                    .add_enabled(false, egui::Button::new("Actualizar scripts MIDI"))
                    .on_disabled_hover_text("No implementado: no hay integración con el repositorio de scripts/perfiles de controlador de Image-Line (protocolo propio, sin especificación pública).")
                    .clicked()
                {}
                disabled_radio(ui, false, "Enable gamepads", "No implementado: necesitaría añadir una librería nueva (p. ej. gilrs) para leer mandos de juego; pendiente de decidir si merece la pena.", theme::FL_GREEN);
                disabled_radio(ui, false, "Activar FL Studio Remote", "Imposible: protocolo propio de Image-Line para su app móvil, sin especificación pública.", theme::FL_GREEN);
            });
            ui.label(&self.message);
        });

        // Ninguno de los widgets de arriba marca su `Response` como `changed()` de fiar (ver el
        // comentario de `midi_snapshot`), así que la única forma de saber si hay algo que guardar
        // es comparar el estado entero antes/después. Esperar a que no haya botón pulsado evita
        // reescribir el archivo (y relanzar el hilo de reloj/transporte) en cada frame de arrastre
        // de un `DragValue`.
        let pointer_down = ui.input(|i| i.pointer.any_down());
        if !pointer_down && self.settings.midi != self.midi_snapshot {
            self.midi_snapshot = self.settings.midi.clone();
            self.save_midi_change();
        }
    }

    /// Pestaña General, al estilo "Settings - General" de FL. Lo que de verdad hace algo (ver
    /// `GeneralSettings`) usa un control real; el resto es un placeholder deshabilitado con el
    /// motivo concreto en el tooltip, mostrando el estado real de Rustbeat (no el de la captura de
    /// FL usada de referencia: algo que en FL viene activado de fábrica pero que aquí no existe se
    /// muestra apagado). Comprobación de actualizaciones, telemetría de uso, asociación de
    /// archivos e idiomas se dejan fuera a propósito: añadir cualquiera de esas necesita una
    /// decisión explícita aparte, no solo maquetar esta pestaña.
    fn show_general_tab(&mut self, ui: &mut egui::Ui) {
        // A diferencia del `max_height` de `show`/`show_midi_tab` (que mide desde arriba del todo
        // de la pantalla, antes de dibujar la fila de pestañas): aquí se mide desde donde el
        // cursor ya está de verdad, así la ventana no intenta crecer más allá del borde inferior
        // de la pantalla por el hueco que ya ocupaba la fila de pestañas encima.
        let max_height = (ui.ctx().content_rect().bottom() - ui.cursor().top() - 35.0).max(200.0);
        egui::ScrollArea::vertical().max_height(max_height).show(ui, |ui| {
            theme::fl_section_card(ui, "Mostrar", |ui| {
                // Esta es la fila que en FL es "Sistema: GUI Principal" + el slider de PPI debajo:
                // el combo es el control real (lo que de verdad cambia la escala); el slider de
                // debajo es un placeholder, porque egui ya parte del escalado del sistema y no
                // necesita el PPI real de la pantalla para nada.
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut self.settings.general.ui_scale_percent).range(50..=300).suffix("%").update_while_editing(false));
                    ui.label("Escala de la interfaz (GUI principal)");
                }).response.on_hover_text("Multiplica el tamaño de toda la interfaz (zoom de egui). 100% = tamaño normal. Se aplica al soltar, no mientras arrastras el número.");
                disabled_slider(ui, 96.0, 72.0..=240.0, "PPI de la pantalla", "No implementado: no hace falta, el control de arriba («Escala de la interfaz») ya cubre lo mismo sin necesitar el PPI real.");
                disabled_combo(ui, "general_popup", "Normal", "Ventanas pop-up", "No implementado: los menús emergentes de Rustbeat no tienen estilos alternativos.");
                disabled_combo(ui, "general_tools", "Normal", "Herramientas", "No implementado: no hay un estilo de ventana «herramienta» distinto del normal.");
                disabled_combo(ui, "general_transp_win", "Apagado", "Ventanas transparentes", "No implementado: las ventanas de Rustbeat son siempre opacas.");
                theme::fl_radio_row(ui, &mut self.settings.general.animations_enabled, "Animaciones de la interfaz", theme::FL_GREEN)
                    .on_hover_text("Anima las transiciones de paneles y ventanas (egui). Apagarlo las hace instantáneas. Un solo control en vez de los tres de FL (Animaciones/Suavizado/frecuencia de refresco): Rustbeat no distingue esos matices.");
                disabled_slider(ui, 0.0, 0.0..=1.0, "Suavizado", "No implementado: la casilla «Animaciones de la interfaz» de arriba ya es todo o nada, sin un grado intermedio.");
                disabled_combo(ui, "general_anim_rate", "Normal", "Animation refresh rate", "No implementado: no hay una frecuencia de refresco de animaciones que ajustar aparte.");
                ui.columns(2, |cols| {
                    disabled_radio(&mut cols[0], false, "Forzar refresco de la interfaz", "No implementado: Rustbeat no tiene ese modo de repintado aparte.", theme::FL_GREEN);
                    disabled_radio(&mut cols[1], false, "Menús transparentes", "No implementado: los menús no admiten transparencia en Rustbeat todavía.", theme::FL_GREEN);
                });
                ui.columns(2, |cols| {
                    disabled_radio(&mut cols[0], false, "Línea gruesa", "No implementado: no hay un grosor de línea de interfaz ajustable.", theme::FL_GREEN);
                    disabled_radio(&mut cols[1], false, "Alta visibilidad", "No implementado: no hay un tema de alto contraste aparte del habitual.", theme::FL_GREEN);
                });
                disabled_combo(ui, "general_wave_color", "Apagado", "Formas de onda coloridas", "No implementado: las formas de onda usan un único color por pista todavía.");
            });
            theme::fl_section_card(ui, "Idioma", |ui| {
                disabled_combo(ui, "general_lang", "Español", "Idioma", "No implementado: Rustbeat solo tiene textos en español; no hay ningún sistema de idiomas.");
                disabled_combo(ui, "general_note_names", "Inglés", "Notas", "Ya hay nombres de nota en el piano roll y en los editores de plugin, siempre en letras inglesas (C, D, E...); no hay forma de pasarlos a solfeo (Do, Re, Mi...).");
                disabled_combo(ui, "general_sharps", "Sostenidos - #", "Negras", "Ya hay nombres de nota con sostenidos (C#, D#...); no hay forma de pasarlos a bemoles (Db, Eb...).");
                if ui.add_enabled(false, egui::Button::new("Actualizar idiomas")).on_disabled_hover_text("No implementado: no hay sistema de idiomas que actualizar.").clicked() {}
            });
            theme::fl_section_card(ui, "Entrada", |ui| {
                ui.horizontal(|ui| {
                    disabled_combo(ui, "general_mouse_opt", "(genérico)", "Optimizar a", "No implementado: Rustbeat no distingue perfiles de ratón.");
                    if ui.add_enabled(false, egui::Button::new("Gestionar atajos")).on_disabled_hover_text("No implementado: los atajos de teclado están fijos en el código, no hay un editor de atajos todavía.").clicked() {}
                });
                disabled_radio(ui, false, "Gestos y funciones especiales del ratón", "No implementado: Rustbeat no distingue gestos, solo clic/arrastre/rueda normales.", theme::FL_GREEN);
                disabled_radio(ui, true, "Botones del ratón en el secuenciador por pasos", "Ya se usa: clic izquierdo activa un paso, clic derecho (o arrastrar con él mantenido) lo borra. No hay un tercer modo (p. ej. niveles de velocidad por botón) que configurar aparte de esos dos.", theme::FL_GREEN);
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut self.settings.general.scroll_speed).range(1.0..=200.0).update_while_editing(false));
                    ui.label("Velocidad de desplazamiento vertical");
                }).response.on_hover_text("Multiplica cuánto se mueve cada paso de la rueda del ratón (listas, Playlist, Piano Roll...).");
                disabled_slider(ui, 120.0, 1.0..=200.0, "Velocidad de desplazamiento horizontal", "No implementado como ajuste aparte: Mayús+rueda ya desplaza en horizontal, pero con la misma velocidad que el control vertical de arriba.");
                disabled_radio(ui, false, "Invertir botones del lápiz", "No implementado: no hay soporte de tableta/lápiz todavía.", theme::FL_GREEN);
            });
            theme::fl_section_card(ui, "Historial de deshacer", |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut self.settings.general.undo_levels).range(1..=1000).update_while_editing(false));
                    ui.label("Niveles de deshacer");
                })
                .response
                .on_hover_text("Pasos de deshacer que se guardan antes de empezar a descartar los más antiguos. Bajarlo recorta el historial que ya se haya acumulado en esta sesión al confirmar el número (Intro o quitar el foco), no mientras escribes.");
                disabled_radio(ui, true, "Deshacer de perillas", "Ya pasa siempre: mover un control se registra en el mismo historial que cualquier otro cambio, no hay forma de excluirlo.", theme::FL_GREEN);
                disabled_radio(ui, false, "Deshacer alternativo", "No implementado: Rustbeat solo tiene un historial de deshacer, no un modo alternativo.", theme::FL_GREEN);
                disabled_radio(ui, false, "Enviar grabaciones deshechas a la papelera", "No implementado: deshacer una grabación la descarta sin más, no la mueve a ningún sitio recuperable.", theme::FL_GREEN);
                disabled_radio(ui, false, "Mostrar historial de deshacer en el navegador", "No implementado: no hay una vista de lista del historial, solo deshacer/rehacer paso a paso.", theme::FL_GREEN);
                disabled_radio(ui, false, "Mostrar cambios recientes arriba", "No implementado: no hay ninguna vista de lista del historial todavía.", theme::FL_GREEN);
            });
            theme::fl_section_card(ui, "Hints and warnings", |ui| {
                if ui.add_enabled(false, egui::Button::new("Gestionar mensajes")).on_disabled_hover_text("No implementado: Rustbeat no tiene avisos reactivables desde aquí.").clicked() {}
                disabled_combo(ui, "general_project_size", "Apagada", "Alerta de tamaño de proyecto", "No implementado: no hay ningún aviso de tamaño de proyecto todavía.");
            });
            theme::fl_section_card(ui, "Sistema", |ui| {
                disabled_radio(ui, false, "Asociar archivos de proyecto con Rustbeat", "No implementado: Rustbeat no registra asociaciones de archivo con el sistema operativo.", theme::FL_GREEN);
            });
            theme::fl_section_card(ui, "Actualizaciones y privacidad", |ui| {
                disabled_radio(ui, false, "Comprobación automática de actualizaciones", "No implementado: Rustbeat no tiene ningún servidor de actualizaciones.", theme::FL_GREEN);
                disabled_radio(ui, false, "Descarga automática de actualizaciones", "No implementado: por lo mismo, sin servidor de actualizaciones.", theme::FL_GREEN);
                disabled_radio(ui, false, "Enviar datos de uso", "No implementado: Rustbeat no manda telemetría a ningún sitio.", theme::FL_GREEN);
                if ui.add_enabled(false, egui::Button::new("Más información...")).on_disabled_hover_text("No implementado: no hay página de privacidad propia que enlazar.").clicked() {}
            });
            theme::fl_section_card(ui, "Misceláneo", |ui| {
                disabled_radio(ui, true, "Autonombrar canales", "Ya pasa siempre: un canal nuevo toma el nombre de la muestra, el preset o el plugin con el que se crea.", theme::FL_GREEN);
                disabled_radio(ui, false, "Autonombrar ranuras de efectos", "No implementado: una ranura de efecto no tiene nombre propio editable, siempre muestra el tipo de efecto (Reverb, Chorus...).", theme::FL_GREEN);
                disabled_radio(ui, false, "Autocontraer canales vacíos", "No implementado: el Channel Rack no contrae canales automáticamente.", theme::FL_GREEN);
                disabled_radio(ui, false, "Autoseleccionar módulos vinculados", "No implementado: seleccionar un canal no cambia el plugin visible en otra ventana.", theme::FL_GREEN);
                disabled_radio(ui, false, "Autozoom en el piano roll", "No implementado: el piano roll no ajusta el zoom solo.", theme::FL_GREEN);
                disabled_radio(ui, false, "Barras de scroll pequeñas", "No implementado: las barras de desplazamiento tienen un único tamaño.", theme::FL_GREEN);
                ui.columns(2, |cols| {
                    disabled_radio(&mut cols[0], true, "Desacoplar plugins nuevos", "Ya pasa siempre con los VST3/CLAP que traen su propia interfaz: se abren en su propia ventana del sistema operativo, nunca incrustados dentro de Rustbeat. Los efectos propios de Rustbeat (EQ, compresor...) sí usan una ventana interna, pero esos no son \"plugins\" en ese sentido.", theme::FL_GREEN);
                    disabled_radio(&mut cols[1], false, "Abrir plugins desacoplados con la ventana de Rustbeat", "No implementado: cada editor es una ventana del sistema independiente, no se minimiza ni se restaura junto a la ventana principal de Rustbeat.", theme::FL_GREEN);
                });
                theme::fl_radio_row(ui, &mut self.settings.general.typing_priority_by_default, "Teclado como piano (TECL) al arrancar", theme::FL_GREEN)
                    .on_hover_text("Estado inicial del botón «TECL» (escribir con el teclado del ordenador toca el piano) al abrir Rustbeat. Se puede seguir cambiando en caliente con ese botón o Ctrl+T; esto solo decide con qué arranca. Se aplica en el próximo arranque.");
                disabled_radio(ui, false, "Escala de medidor alterna", "No implementado: los medidores de nivel solo tienen una escala.", theme::FL_GREEN);
                theme::fl_radio_row(ui, &mut self.settings.general.show_guide_on_startup, "Mostrar guía rápida en todos los arranques", theme::FL_GREEN)
                    .on_hover_text("La guía rápida de Rustbeat (equivalente a la pantalla de bienvenida de FL) ya se abre sola la primera vez, actives esto o no. Actívalo para que vuelva a abrirse en todos los arranques siguientes, no solo el primero. Se aplica en el próximo arranque.");
                disabled_radio(ui, true, "Restablecer estado previo tras preescuchar en solo", "Ya pasa siempre: silenciar (mute) y aislar (solo) son campos independientes en canales, pistas de Mezclador y de Playlist; activar un solo nunca toca el silenciado de los demás, así que no hay nada que restaurar al salir de él.", theme::FL_GREEN);
                disabled_radio(ui, false, "Ocultar barra de herramientas de plugin", "No implementado: las ventanas de plugin no tienen una barra de herramientas aparte que ocultar.", theme::FL_GREEN);
                disabled_radio(ui, false, "Arranque silencioso", "No implementado: Rustbeat no reproduce ningún sonido propio al arrancar, así que no hay nada que silenciar.", theme::FL_GREEN);
                disabled_radio(ui, false, "Pintado monofónico en el piano roll", "No implementado: el piano roll no tiene un modo de pintado de una sola nota a la vez.", theme::FL_GREEN);
                disabled_radio(ui, true, "Crear clips de automatización en la posición de reproducción", "Ya es así siempre: un clip de automatización nuevo se crea en el compás donde está la reproducción ahora mismo, no hay otro modo que elegir.", theme::FL_GREEN);
                disabled_radio(ui, false, "Seleccionar el primer canal con notas al cambiar de patrón", "No implementado: cambiar de patrón no toca el canal seleccionado.", theme::FL_GREEN);
                disabled_radio(ui, false, "Limitar editores de plugin abiertos a la vez", "No implementado: no hay límite al número de ventanas de plugin abiertas.", theme::FL_GREEN);
                disabled_combo(ui, "general_default_template", "(ninguna)", "Plantilla por defecto", "No implementado: el menú ARCHIVO > Nuevo desde plantilla muestra sus 5 plantillas como botones sueltos, sin una preseleccionada por defecto.");
                ui.horizontal(|ui| {
                    theme::fl_pill_combo("general_startup_project", &self.settings.general.startup_project, 140.0)
                        .show_ui(ui, |ui| {
                            for name in ["Vacío", "Grabar voz", "Trap Demo 140", "Synthwave 118", "House 126"] {
                                ui.selectable_value(&mut self.settings.general.startup_project, name.to_string(), name);
                            }
                        });
                    ui.label("Proyecto de arranque");
                }).response.on_hover_text("Con qué proyecto arranca Rustbeat la próxima vez (las mismas 5 plantillas de ARCHIVO > Nuevo desde plantilla). No cambia el proyecto abierto ahora; se aplica en el próximo arranque.");
            });
            theme::fl_section_card(ui, "Avanzado", |ui| {
                disabled_radio(ui, false, "No limitar ventanas a la pantalla", "No implementado: las ventanas de Rustbeat siempre se recolocan dentro de la pantalla.", theme::FL_GREEN);
                disabled_radio(ui, false, "Vista previa rápida de la muestra", "No implementado: la preescucha del navegador de muestras carga el archivo entero igual que al añadirlo.", theme::FL_GREEN);
                disabled_radio(ui, false, "Mantener audios grandes en disco", "No implementado: todas las muestras se cargan enteras en memoria, sin modo de transmisión desde disco.", theme::FL_GREEN);
                ui.columns(2, |cols| {
                    disabled_radio(&mut cols[0], false, "Leer tempo de la muestra", "No implementado: importar una muestra no detecta ni aplica su tempo.", theme::FL_GREEN);
                    disabled_radio(&mut cols[1], false, "Leer nota fundamental de la muestra", "No implementado: importar una muestra no detecta su nota fundamental.", theme::FL_GREEN);
                });
                disabled_radio(ui, false, "Inicializar controles automáticamente", "No implementado: los controles de un plugin nuevo se quedan en lo que traiga el propio plugin.", theme::FL_GREEN);
                disabled_radio(ui, false, "Forzar plan de energía de alto rendimiento", "No implementado: Rustbeat no toca la configuración de energía del sistema operativo.", theme::FL_GREEN);
                disabled_radio(ui, false, "Carga de muestras del proyecto en varios hilos", "No implementado: las muestras del proyecto se cargan una detrás de otra en el hilo principal.", theme::FL_GREEN);
                disabled_combo(ui, "general_cursor_size", "Normal", "Tamaño de cursores del sistema", "No implementado: se usa siempre el cursor del sistema, sin ajuste de tamaño propio.");
                disabled_combo(ui, "general_legacy_scaling", "Apagado", "Escalado legacy", "No implementado: solo hay un modo de escalado de interfaz (ver «Escala de la interfaz» en Mostrar).");
                if ui.add_enabled(false, egui::Button::new("Mostrar ayuda en un navegador")).on_disabled_hover_text("No implementado: no hay manual propio publicado; la única ayuda integrada es la guía rápida (OPCIONES > Guía rápida), que se abre dentro de Rustbeat, no en un navegador.").clicked() {}
            });
        });
        // Fuera del `ScrollArea`: así se ve siempre, sin tener que desplazarse hasta el final.
        ui.label(&self.message);

        // Mismo motivo que el chequeo de `midi_snapshot`: ningún widget de arriba marca su
        // `Response` como `changed()` de fiar.
        let pointer_down = ui.input(|i| i.pointer.any_down());
        if !pointer_down && self.settings.general != self.general_snapshot {
            self.general_snapshot = self.settings.general.clone();
            self.save_general_change();
        }
    }

    fn show_archivo_tab(&mut self, ui: &mut egui::Ui) {
        let max_height = (ui.ctx().content_rect().bottom() - ui.cursor().top() - 35.0).max(200.0);
        egui::ScrollArea::vertical().max_height(max_height).show(ui, |ui| {
            theme::fl_section_card(ui, "Copia de seguridad", |ui| {
                ui.label("Autoguardado: cada 2 minutos, 5 copias por sesión, 8 sesiones conservadas.")
                    .on_hover_text("Valores fijos en el código (no editables todavía): ver `autosave_if_due` y `prune_autosaves` en `src/files.rs` y `src/main.rs`.");
                ui.horizontal(|ui| {
                    ui.label("Carpeta de datos del usuario:");
                    ui.label(egui::RichText::new(crate::files::config_dir().display().to_string()).weak());
                });
                if ui.add_enabled(false, egui::Button::new("Reiniciar")).on_disabled_hover_text("No implementado: la carpeta de datos del usuario no es reubicable todavía.").clicked() {}
            });
            theme::fl_section_card(ui, "Plugins", |ui| {
                for (var, default) in [("CLAP_PATH", "~/.clap"), ("VST3_PATH", "~/.vst3")] {
                    let value = std::env::var(var).unwrap_or_else(|_| format!("(no definida, se usa {default} y las carpetas estándar del sistema)"));
                    ui.horizontal(|ui| {
                        ui.label(format!("{var}:"));
                        ui.label(egui::RichText::new(value).weak());
                    });
                }
                if ui.add_enabled(false, egui::Button::new("Gestionar plugins")).on_disabled_hover_text("No implementado: no hay un editor de carpetas de búsqueda de plugins todavía, solo las variables de entorno de arriba.").clicked() {}
            });
            theme::fl_section_card(ui, "Carpetas de búsqueda extras del navegador", |ui| {
                disabled_radio(ui, false, "Añadir carpetas extra al navegador de muestras/plugins", "No implementado: el navegador de Rustbeat no admite carpetas de usuario añadidas a mano todavía.", theme::FL_GREEN);
            });
            theme::fl_section_card(ui, "Herramientas externas", |ui| {
                disabled_radio(ui, false, "Lanzar herramientas externas (editor de scripts, etc.)", "No implementado: Rustbeat no integra herramientas externas configurables.", theme::FL_GREEN);
            });
        });
        ui.label(&self.message);
    }

    fn show_acerca_tab(&mut self, ui: &mut egui::Ui) {
        let max_height = (ui.ctx().content_rect().bottom() - ui.cursor().top() - 35.0).max(200.0);
        egui::ScrollArea::vertical().max_height(max_height).show(ui, |ui| {
            theme::fl_section_card(ui, "Rustbeat", |ui| {
                ui.label(egui::RichText::new(format!("Rustbeat {}", env!("CARGO_PKG_VERSION"))).size(20.0).color(theme::FL_ORANGE));
                ui.label(env!("CARGO_PKG_DESCRIPTION"));
                ui.add_space(6.0);
                ui.label(format!("Copyright © 2025-2026 {}", env!("CARGO_PKG_AUTHORS")));
                ui.label(format!("Licencia {}", env!("CARGO_PKG_LICENSE")));
                ui.hyperlink_to("Repositorio en GitHub", env!("CARGO_PKG_REPOSITORY"));
            });
            theme::fl_section_card(ui, "Creado por", |ui| {
                ui.label(env!("CARGO_PKG_AUTHORS"));
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_settings_file_without_a_general_section_keeps_todays_defaults() {
        let settings: Settings = serde_json::from_str(r#"{"multithread_mixer": true}"#).unwrap();
        assert_eq!(settings.general.undo_levels, 100, "mismo valor con el que ha funcionado siempre Rustbeat");
        assert!(!settings.general.show_guide_on_startup, "antes de este ajuste, la guía solo se abría la primera vez");
        assert_eq!(settings.general.startup_project, "Vacío");
        assert_eq!(settings.general.ui_scale_percent, 100);
        assert!(!settings.general.animations_enabled, "el tema FL ya pone animation_time a 0 a propósito");
        assert_eq!(settings.general.scroll_speed, 40.0);
        assert!(settings.general.typing_priority_by_default);
    }

    #[test]
    fn velocity_curves_are_monotonic_and_fixed_at_the_extremes() {
        for curve in VelocityCurve::ALL {
            assert_eq!(curve.apply(0.0), 0.0);
            assert_eq!(curve.apply(1.0), 1.0);
        }
        assert!(VelocityCurve::Soft.apply(0.5) < 0.5, "suave atenúa la mitad de la escala");
        assert!(VelocityCurve::Hard.apply(0.5) > 0.5, "dura realza la mitad de la escala");
        assert_eq!(VelocityCurve::Linear.apply(0.5), 0.5);
    }

    #[test]
    fn buffer_validation_respects_hardware_limits() {
        let supported = cpal::SupportedBufferSize::Range {
            min: 128,
            max: 1024,
        };
        assert!(validate_buffer(None, &supported).is_ok());
        for n in [128, 512, 1024] {
            assert!(validate_buffer(Some(n), &supported).is_ok());
        }
        for n in [0, 64, 2048] {
            assert!(validate_buffer(Some(n), &supported).is_err());
        }
        assert!(validate_buffer(Some(0), &cpal::SupportedBufferSize::Unknown).is_err());
        assert!(validate_buffer(Some(256), &cpal::SupportedBufferSize::Unknown).is_ok());
    }

    fn stream_config(rate: u32, buffer: cpal::SupportedBufferSize) -> cpal::SupportedStreamConfig {
        cpal::SupportedStreamConfig::new(2, rate, buffer, cpal::SampleFormat::F32)
    }

    fn config_range(
        min_rate: u32,
        max_rate: u32,
        buffer: cpal::SupportedBufferSize,
    ) -> cpal::SupportedStreamConfigRange {
        cpal::SupportedStreamConfigRange::new(
            2,
            min_rate,
            max_rate,
            buffer,
            cpal::SampleFormat::F32,
        )
    }

    #[test]
    fn an_unsupported_input_buffer_falls_back_with_a_warning_instead_of_failing() {
        let default = stream_config(48000, cpal::SupportedBufferSize::Range { min: 128, max: 1024 });
        let mut settings = Settings::default();
        settings.buffer_frames = Some(64); // por debajo del mínimo que admite el dispositivo
        let (config, warning) = choose_input_config(default, std::iter::empty(), &settings).unwrap();
        assert_eq!(config.sample_rate(), 48000, "se queda con el valor por defecto");
        assert!(warning.is_some(), "debe avisar de que no se pudo aplicar el búfer pedido");
    }

    #[test]
    fn a_supported_input_buffer_gives_no_warning() {
        let default = stream_config(48000, cpal::SupportedBufferSize::Range { min: 128, max: 1024 });
        let mut settings = Settings::default();
        settings.buffer_frames = Some(256);
        let (_, warning) = choose_input_config(default, std::iter::empty(), &settings).unwrap();
        assert!(warning.is_none());
    }

    #[test]
    fn a_different_sample_rate_is_picked_from_the_supported_ranges() {
        let default = stream_config(48000, cpal::SupportedBufferSize::Unknown);
        let mut settings = Settings::default();
        settings.sample_rate = Some(44100);
        let ranges = vec![config_range(44100, 44100, cpal::SupportedBufferSize::Unknown)];
        let (config, _) = choose_input_config(default, ranges.into_iter(), &settings).unwrap();
        assert_eq!(config.sample_rate(), 44100);
    }

    #[test]
    fn a_different_sample_rate_keeps_the_default_channel_count_over_f32_format() {
        // El dispositivo por defecto tiene 2 canales; al cambiar de frecuencia, un rango mono en
        // F32 no debe ganarle a uno estéreo en un formato distinto (antes solo miraba el formato).
        let default = stream_config(48000, cpal::SupportedBufferSize::Unknown);
        let mut settings = Settings::default();
        settings.sample_rate = Some(44100);
        let mono_f32 = cpal::SupportedStreamConfigRange::new(
            1,
            44100,
            44100,
            cpal::SupportedBufferSize::Unknown,
            cpal::SampleFormat::F32,
        );
        let stereo_i16 = cpal::SupportedStreamConfigRange::new(
            2,
            44100,
            44100,
            cpal::SupportedBufferSize::Unknown,
            cpal::SampleFormat::I16,
        );
        let ranges = vec![mono_f32, stereo_i16];
        let (config, _) = choose_input_config(default, ranges.into_iter(), &settings).unwrap();
        assert_eq!(config.channels(), 2, "no debería recortar a mono pudiendo mantener estéreo");
    }

    #[test]
    fn an_unsupported_sample_rate_is_a_real_error() {
        let default = stream_config(48000, cpal::SupportedBufferSize::Unknown);
        let mut settings = Settings::default();
        settings.sample_rate = Some(96000);
        let ranges = vec![config_range(44100, 48000, cpal::SupportedBufferSize::Unknown)];
        assert!(choose_input_config(default, ranges.into_iter(), &settings).is_err());
    }

    #[test]
    fn missing_preferences_keep_system_defaults() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings, Settings::default());
        let old: Settings =
            serde_json::from_str(r#"{"sample_rate":48000,"buffer_frames":256}"#).unwrap();
        assert_eq!(old.input_device, None);
        assert_eq!(old.sample_rate, Some(48000));
        // Un archivo de antes de que existiera la pestaña MIDI no tiene la clave "midi" en
        // absoluto: debe tratarse como si siempre hubiera tenido el comportamiento de siempre
        // (pedal controla "note off", vínculos MIDI se aceptan solos, "note off" al desconectar),
        // no como si el usuario los hubiera desactivado a mano.
        assert!(old.midi.pedal_controls_note_off);
        assert!(old.midi.auto_accept_controller);
        assert!(old.midi.send_all_notes_off);
    }
}

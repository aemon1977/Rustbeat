//! Audio hardware preferences, independent of song files.
use cpal::traits::{DeviceTrait, HostTrait};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub output_device: Option<String>,
    pub input_device: Option<String>,
    /// Par de canales de salida del dispositivo (0 = salidas 1-2, 1 = 3-4...)
    pub output_pair: u16,
    pub sample_rate: Option<u32>,
    pub buffer_frames: Option<u32>,
    /// Positivo = adelantar la toma en la Playlist. Ajuste manual de la cadena de grabación.
    pub recording_offset_ms: f32,
    pub recording_directory: Option<std::path::PathBuf>,
    /// Mantiene el comportamiento manual cuando se desactiva la alineación por timestamps.
    pub disable_recording_alignment: bool,
    /// La cuenta atrás de un compás antes de grabar está activada salvo que se desmarque
    pub count_in_disabled: bool,
    pub count_in_two_bars: bool,
    /// Oír la entrada en directo (monitorizar), grabando o no, para probarla antes de grabar
    pub monitor_input: bool,
    /// Clic del metrónomo mientras se graba (desactivado por defecto), aunque el metrónomo del proyecto esté apagado
    pub record_click: bool,
    /// La guía rápida se abre sola la primera vez
    pub guide_seen: bool,
    /// Windows, con la feature "asio" compilada y un driver ASIO instalado: usarlo en vez de
    /// WASAPI. Nunca se activa solo: si cambia a mitad de uso, los nombres de dispositivo
    /// guardados (de un host distinto) dejan de existir y hay que volver a elegirlos.
    pub use_asio: bool,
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
        Some(rate) if rate != default.sample_rate() => ranges
            .filter(|r| r.min_sample_rate() <= rate && rate <= r.max_sample_rate())
            .min_by_key(|r| r.sample_format() != cpal::SampleFormat::F32)
            .map(|r| r.with_sample_rate(rate))
            .ok_or_else(|| format!("El dispositivo de entrada no admite {rate} Hz"))?,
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

fn validate(settings: &Settings) -> Result<(), String> {
    let host = preferred_host(settings);
    let output = if let Some(name) = &settings.output_device {
        find_device(false, name, settings)
    } else {
        host.default_output_device()
    }
    .ok_or("No está disponible la salida seleccionada")?;
    output_config(&output, settings)?;
    if let Some(name) = &settings.input_device {
        if find_device(true, name, settings).is_none() {
            return Err(format!("No está disponible la entrada: {name}"));
        }
    }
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
    /// Retardo total de salida+plugins (en frames de salida) que se compensa al grabar
    pub compensation_frames: u32,
    /// Si `compensation_frames` se recortó porque superaba el máximo compensable
    pub compensation_limited: bool,
}

impl Dialog {
    pub fn new() -> Self {
        let settings = Settings::load();
        let devices = device_labels(false, &settings);
        let inputs = device_labels(true, &settings);
        let default_output = default_label(false, &settings);
        let default_input = default_label(true, &settings);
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
        }
    }

    /// true una vez tras guardar con éxito: el programa reinicia el audio con la nueva configuración
    pub fn take_saved(&mut self) -> bool {
        std::mem::take(&mut self.saved)
    }

    pub fn show(&mut self, ctx: &egui::Context, in_use: &str, live: LiveTelemetry) -> bool {
        let mut open = true;
        // La telemetría en directo cambia sola; sin esto solo se repintaría con un evento de ratón/teclado.
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        egui::Window::new("Configuración de audio")
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(egui::RichText::new(format!("En uso ahora: {in_use}")).strong());
                #[cfg(all(windows, feature = "asio"))]
                {
                    if ui
                        .checkbox(&mut self.settings.use_asio, "Usar ASIO en vez de WASAPI")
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
                egui::ComboBox::from_label("Salida")
                    .selected_text(
                        self.settings
                            .output_device
                            .as_deref()
                            .unwrap_or(&system_output),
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
                egui::ComboBox::from_label("Par de salidas")
                    .selected_text(format!(
                        "{}-{}",
                        self.settings.output_pair * 2 + 1,
                        self.settings.output_pair * 2 + 2
                    ))
                    .show_ui(ui, |ui| {
                        for pair in 0..8u16 {
                            ui.selectable_value(
                                &mut self.settings.output_pair,
                                pair,
                                format!("{}-{}", pair * 2 + 1, pair * 2 + 2),
                            );
                        }
                    });
                ui.label("Salidas 1-2 salvo que el dispositivo tenga más canales y elijas otro par.");
                egui::ComboBox::from_label("Entrada de grabación")
                    .selected_text(
                        self.settings
                            .input_device
                            .as_deref()
                            .unwrap_or(&system_input),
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
                egui::ComboBox::from_label("Frecuencia")
                    .selected_text(
                        self.settings
                            .sample_rate
                            .map(|r| format!("{r} Hz"))
                            .unwrap_or("Automática".into()),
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
                egui::ComboBox::from_label("Búfer")
                    .selected_text(
                        self.settings
                            .buffer_frames
                            .map(|n| format!("{n} muestras"))
                            .unwrap_or("Automático".into()),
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
                if let (Some(n), Some(rate)) =
                    (self.settings.buffer_frames, self.settings.sample_rate)
                {
                    ui.label(format!(
                        "Duración del búfer: {:.2} ms (no incluye entrada, drivers ni plugins)",
                        n as f32 * 1000.0 / rate as f32
                    ));
                }
                let mut automatic = !self.settings.disable_recording_alignment;
                if ui
                    .checkbox(
                        &mut automatic,
                        "Compensar grabación con tiempos del dispositivo",
                    )
                    .changed()
                {
                    self.settings.disable_recording_alignment = !automatic;
                }
                ui.horizontal(|ui| {
                    ui.label("Adelantar grabación");
                    ui.add(
                        egui::DragValue::new(&mut self.settings.recording_offset_ms)
                            .range(-2000.0..=2000.0)
                            .speed(0.5)
                            .suffix(" ms"),
                    );
                });
                ui.label("Ajuste manual: positivo adelanta la toma; negativo la retrasa.");
                ui.checkbox(&mut self.settings.monitor_input, "Escuchar lo que grabo (monitorizar la entrada)")
                    .on_hover_text("Oyes la entrada en directo, grabando o no, para probarla. Usa auriculares: con altavoces el sonido se cuela en el micrófono. Al guardar se aplica.");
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
                let out_ms = |frames: u32| frames as f32 * 1000.0 / live.output_sample_rate.max(1) as f32;
                ui.label(format!(
                    "Latencia de salida: {} muestras ({:.1} ms). Salida + plugins: {} muestras ({:.1} ms){}.",
                    live.output_buffer_frames,
                    out_ms(live.output_buffer_frames),
                    live.compensation_frames,
                    out_ms(live.compensation_frames),
                    if live.compensation_limited { ", recortada al máximo compensable" } else { "" },
                ));
                match live.input_sample_rate {
                    Some(rate) if rate > 0 => {
                        let queue_ms = live.monitor_queue_frames as f32 * 1000.0 / rate as f32;
                        ui.label(format!(
                            "Latencia de entrada: {} muestras ({:.1} ms), cola del monitor {} muestras ({queue_ms:.1} ms).",
                            live.input_buffer_frames,
                            live.input_buffer_frames as f32 * 1000.0 / rate as f32,
                            live.monitor_queue_frames,
                        ));
                    }
                    _ => {
                        ui.label("Sin entrada activa (activa «Escuchar» o graba para ver el búfer real y la cola del monitor).");
                    }
                }
                ui.label(format!(
                    "Xruns reales del driver — salida: {}, entrada: {}. Otros errores de la salida: {}. Perdidos/recortados en la cola del monitor: {} (incluye los recortes normales de reajuste). Muestras descartadas por desbordamiento: {}.",
                    live.output_xruns,
                    live.input_xruns,
                    live.output_stream_errors,
                    live.monitor_lost_frames,
                    live.dropped_samples,
                ));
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
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}

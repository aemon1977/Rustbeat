//! Instrumentos y efectos VST3. El control, estado y editor permanecen en la interfaz;
//! el hilo de audio nunca espera si el plugin está ocupado con una operación de control.
use crate::clap_host::PluginInfo;
use crate::model::{PluginParam, PluginRef};
use base64::{Engine, engine::general_purpose::STANDARD};
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use vst3_host::midi::{MidiChannel, MidiEvent};
use vst3_host::prelude::{AudioBuffers, Plugin, Vst3Host};

pub const BLOCK: usize = 64;
const MAX_PARAMS: usize = 256;
// VST3 ParameterInfo::kIsHidden: los puentes MIDI internos no son controles de sonido.
const PARAM_IS_HIDDEN: u32 = 1 << 4;

pub fn is_vst3(path: &str) -> bool {
    path.ends_with(".vst3")
}

fn plugin_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("VST3_PATH")
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".vst3"));
    }
    dirs.extend(["/usr/lib/vst3", "/usr/local/lib/vst3"].map(PathBuf::from));
    // Windows: carpetas comunes de VST3 (por equipo y por usuario)
    if let Some(common) = std::env::var_os("COMMONPROGRAMFILES") {
        dirs.push(PathBuf::from(common).join("VST3"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("Programs/Common/VST3"));
    }
    dirs
}

/// La consulta de metadatos identifica instrumentos y efectos. Se ejecuta al buscar plugins.
pub fn scan() -> Vec<PluginInfo> {
    let mut paths = Vec::new();
    let mut host = match Vst3Host::builder().build() {
        Ok(h) => h,
        Err(_) => return Vec::new(),
    };
    for dir in plugin_dirs() {
        let _ = host.add_scan_path(dir);
    }
    paths.extend(host.scan_plugin_paths());
    paths.sort();
    paths.dedup();
    let mut found = Vec::new();
    for path in paths {
        if let Ok(info) = vst3_host::discovery::get_plugin_info(&path) {
            let instrument = info.category.contains("Instrument")
                || (info.audio_inputs == 0 && info.has_midi_input);
            found.push(PluginInfo {
                id: format!("vst3:{}", path.display()),
                name: format!("{} (VST3)", info.name),
                path,
                instrument,
            });
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

const STATE_HEADER: &[u8] = b"FLRSVST3\0";

#[derive(serde::Serialize, serde::Deserialize)]
struct Snapshot {
    uid: String,
    state: Vec<u8>,
    // Algunos plugins solo transfieren controles al componente al procesar el próximo bloque.
    params: Vec<(u32, f64)>,
}

/// El editor y las instantáneas solo se manipulan desde el hilo de la interfaz.
#[derive(Clone)]
pub struct Control {
    pub(crate) plugin: Arc<Mutex<Plugin>>,
    latency: Arc<std::sync::atomic::AtomicU32>,
}

impl Control {
    pub fn capture(&self, reference: &PluginRef) -> Result<String, String> {
        let mut plugin = self.plugin.lock();
        for p in &reference.params {
            plugin
                .set_parameter(p.id, p.value)
                .map_err(|e| e.to_string())?;
        }
        let snapshot = Snapshot {
            uid: plugin.info().uid.clone(),
            state: plugin.save_state().map_err(|e| e.to_string())?,
            params: reference.params.iter().map(|p| (p.id, p.value)).collect(),
        };
        let mut bytes = STATE_HEADER.to_vec();
        bytes.extend(serde_json::to_vec(&snapshot).map_err(|e| e.to_string())?);
        Ok(STANDARD.encode(bytes))
    }

    pub fn tick(&self, reference: &mut PluginRef) -> bool {
        let Some(mut plugin) = self.plugin.try_lock() else {
            return false;
        };
        plugin.service_run_loop();
        let _ = plugin.service_host_requests();
        self.latency.store(
            plugin.latency_samples(),
            std::sync::atomic::Ordering::Relaxed,
        );
        let changes = plugin.get_parameter_changes();
        let mut changed = false;
        for (id, value) in changes {
            if let Some(param) = reference.params.iter_mut().find(|p| p.id == id) {
                if param.value != value {
                    param.value = value;
                    changed = true;
                }
            }
        }
        changed
    }
}

pub struct Effect {
    control: Control,
    buffers: AudioBuffers,
    sent: Vec<(u32, f64)>,
    transport: Option<crate::instrument::PluginTransport>,
    main_inputs: usize,
    main_outputs: usize,
    /// `reset()` pedido mientras la UI tenía el mutex del plugin (`try_lock` falló): se aplica en
    /// cuanto `process` consiga el lock la próxima vez, antes de seguir procesando audio.
    pending_reset: bool,
}

impl Effect {
    pub fn load(path: &Path, sample_rate: f32) -> Result<Self, String> {
        Self::load_state(path, sample_rate, false, None)
    }

    pub fn load_state(
        path: &Path,
        sample_rate: f32,
        instrument: bool,
        state: Option<&str>,
    ) -> Result<Self, String> {
        let _guard = crate::guard::LoadGuard::enter(&path.to_string_lossy())?;
        let mut host = Vst3Host::builder()
            .sample_rate(sample_rate as f64)
            .block_size(BLOCK)
            .build()
            .map_err(|e| e.to_string())?;
        let mut plugin = host.load_plugin(path).map_err(|e| e.to_string())?;
        if plugin.info().audio_outputs == 0 || (!instrument && plugin.info().audio_inputs == 0) {
            return Err(
                "El plugin no tiene los puertos de audio necesarios para este destino".into(),
            );
        }
        if instrument && !plugin.info().has_midi_input {
            return Err("Este plugin no acepta notas MIDI".into());
        }
        if let Some(state) = state {
            let bytes = STANDARD
                .decode(state)
                .map_err(|e| format!("Estado VST3 dañado: {e}"))?;
            if let Some(payload) = bytes.strip_prefix(STATE_HEADER) {
                let snapshot: Snapshot = serde_json::from_slice(payload)
                    .map_err(|e| format!("Instantánea VST3 dañada: {e}"))?;
                if snapshot.uid != plugin.info().uid {
                    return Err("El estado pertenece a otro plugin VST3".into());
                }
                plugin
                    .load_state(&snapshot.state)
                    .map_err(|e| format!("No se pudo restaurar el VST3: {e}"))?;
                for (id, value) in snapshot.params {
                    plugin.set_parameter(id, value).map_err(|e| e.to_string())?;
                }
            } else {
                plugin
                    .load_state(&bytes)
                    .map_err(|e| format!("No se pudo restaurar el VST3: {e}"))?;
            }
        }
        let layout = plugin.audio_bus_layout().map_err(|e| e.to_string())?;
        let inputs = layout.inputs.iter().map(|b| b.channel_count).sum();
        let outputs = layout.outputs.iter().map(|b| b.channel_count).sum();
        if outputs == 0 {
            return Err("El plugin no ofrece canales de salida".into());
        }
        plugin.start_processing().map_err(|e| e.to_string())?;
        Ok(Self {
            control: Control {
                latency: Arc::new(std::sync::atomic::AtomicU32::new(plugin.latency_samples())),
                plugin: Arc::new(Mutex::new(plugin)),
            },
            main_inputs: layout.inputs.first().map_or(0, |b| b.channel_count),
            main_outputs: layout.outputs.first().map_or(0, |b| b.channel_count),
            buffers: AudioBuffers::new(inputs, outputs, BLOCK, sample_rate as f64),
            sent: Vec::new(),
            transport: None,
            pending_reset: false,
        })
    }

    pub fn set_transport(&mut self, transport: crate::instrument::PluginTransport) {
        self.transport = Some(transport);
    }

    /// Aproxima el reset de CLAP («Reiniciar plugins en transporte»): este host VST3 no expone un
    /// reset directo, así que para-y-arranca el procesado, que es la señal estándar de VST3 para
    /// avisar de una discontinuidad en el audio. No garantiza limpiar el estado interno en todos
    /// los plugins (depende de que el propio plugin lo haga al recibir esa señal), a diferencia del
    /// reset real de CLAP.
    pub fn reset(&mut self) {
        if let Some(mut plugin) = self.control.plugin.try_lock() {
            let _ = plugin.stop_processing();
            let _ = plugin.start_processing();
            self.pending_reset = false;
        } else {
            // La UI tiene el mutex ahora mismo (p. ej. pintando el editor): no perder el reset
            // pedido, aplicarlo en cuanto `process` consiga el lock la próxima vez.
            self.pending_reset = true;
        }
        self.sent.clear();
    }

    pub fn control(&self) -> Control {
        self.control.clone()
    }
    pub fn latency_samples(&self) -> usize {
        self.control
            .latency
            .load(std::sync::atomic::Ordering::Relaxed) as usize
    }

    /// Controles con su valor normalizado 0..1
    pub fn params(&self) -> Vec<PluginParam> {
        self.control
            .plugin
            .lock()
            .get_parameters()
            .unwrap_or_default()
            .into_iter()
            .filter(|p| {
                !p.is_read_only && !p.is_bypass && p.can_automate && p.flags & PARAM_IS_HIDDEN == 0
            })
            .take(MAX_PARAMS)
            .map(|p| PluginParam {
                id: p.id,
                name: p.name,
                min: 0.0,
                max: 1.0,
                value: p.value.clamp(0.0, 1.0),
                stepped: false,
            })
            .collect()
    }

    fn process(
        &mut self,
        reference: Option<&PluginRef>,
        frames: usize,
        events: &[(MidiEvent, i32)],
    ) -> Result<bool, String> {
        let Some(mut plugin) = self.control.plugin.try_lock() else {
            return Ok(false);
        };
        if self.pending_reset {
            let _ = plugin.stop_processing();
            let _ = plugin.start_processing();
            self.pending_reset = false;
            self.sent.clear();
        }
        if let Some(transport) = self.transport {
            let _ = plugin.set_tempo(transport.bpm);
            let _ = plugin.set_time_signature(transport.beats_per_bar as i32, 4);
            let _ = plugin.set_playing(transport.playing);
            let _ = plugin.set_transport_position(vst3_host::plugin::TransportPosition {
                samples: (transport.seconds * transport.sample_rate).round() as i64,
                quarter_notes: transport.beats,
            });
        }
        if let Some(reference) = reference {
            for (k, param) in reference.params.iter().enumerate() {
                if self.sent.get(k) == Some(&(param.id, param.value)) {
                    continue;
                }
                plugin
                    .set_parameter(param.id, param.value.clamp(0.0, 1.0))
                    .map_err(|e| e.to_string())?;
                match self.sent.get_mut(k) {
                    Some(slot) => *slot = (param.id, param.value),
                    None => self.sent.push((param.id, param.value)),
                }
            }
        }
        for &(event, offset) in events {
            plugin
                .send_midi_event_at(event, offset)
                .map_err(|e| e.to_string())?;
        }
        self.buffers.block_size = frames;
        for channel in &mut self.buffers.outputs {
            channel.fill(0.0);
        }
        plugin
            .process_audio(&mut self.buffers)
            .map_err(|e| e.to_string())?;
        Ok(true)
    }

    pub fn run(
        &mut self,
        reference: Option<&PluginRef>,
        input: &[[f32; BLOCK]; 2],
        output: &mut [[f32; BLOCK]; 2],
    ) -> bool {
        for (i, channel) in self.buffers.inputs.iter_mut().enumerate() {
            if i >= self.main_inputs {
                channel.fill(0.0);
            } else if self.main_inputs == 1 {
                for j in 0..BLOCK {
                    channel[j] = (input[0][j] + input[1][j]) * 0.5;
                }
            } else {
                channel.copy_from_slice(&input[i.min(1)]);
            }
        }
        match self.process(reference, BLOCK, &[]) {
            Ok(true) => {
                for (i, channel) in output.iter_mut().enumerate() {
                    channel.copy_from_slice(
                        &self.buffers.outputs[i.min(self.main_outputs.saturating_sub(1))][..BLOCK],
                    );
                }
                true
            }
            Ok(false) => {
                *output = *input;
                true
            }
            Err(_) => false,
        }
    }
}

pub struct Instrument {
    pub plugin_id: String,
    effect: Effect,
    held: Vec<(u8, Option<usize>)>,
    events: Vec<(MidiEvent, i32)>,
    output: [[f32; BLOCK]; 2],
    failed: bool,
}

impl Instrument {
    pub fn load(reference: &PluginRef, sample_rate: f32) -> Result<Self, String> {
        let effect = Effect::load_state(
            Path::new(&reference.path),
            sample_rate,
            true,
            reference.state.as_deref(),
        )?;
        Ok(Self {
            plugin_id: reference.id.clone(),
            effect,
            held: Vec::with_capacity(128),
            events: Vec::with_capacity(256),
            output: [[0.0; BLOCK]; 2],
            failed: false,
        })
    }
    pub fn set_transport(&mut self, transport: crate::instrument::PluginTransport) {
        self.effect.set_transport(transport);
    }
    pub fn control(&self) -> Control {
        self.effect.control()
    }
    pub fn params(&self) -> Vec<PluginParam> {
        self.effect.params()
    }
    pub fn latency_samples(&self) -> usize {
        self.effect.latency_samples()
    }
    pub fn note_on(&mut self, key: u8, velocity: f32, hold: usize) {
        if let Some(i) = self.held.iter().position(|(k, _)| *k == key) {
            self.held.remove(i);
            self.events.push((
                MidiEvent::NoteOff {
                    channel: MidiChannel::Ch1,
                    note: key,
                    velocity: 0,
                },
                0,
            ));
        }
        self.events.push((
            MidiEvent::NoteOn {
                channel: MidiChannel::Ch1,
                note: key,
                velocity: (velocity * 127.0).clamp(1.0, 127.0) as u8,
            },
            0,
        ));
        self.held.push((key, (hold > 0).then_some(hold)));
    }
    pub fn release_live(&mut self, key: u8) {
        if let Some(i) = self
            .held
            .iter()
            .position(|(k, left)| *k == key && left.is_none())
        {
            self.held.remove(i);
            self.events.push((
                MidiEvent::NoteOff {
                    channel: MidiChannel::Ch1,
                    note: key,
                    velocity: 0,
                },
                0,
            ));
        }
    }
    pub fn release_all(&mut self) {
        while let Some((note, _)) = self.held.pop() {
            self.events.push((
                MidiEvent::NoteOff {
                    channel: MidiChannel::Ch1,
                    note,
                    velocity: 0,
                },
                0,
            ));
        }
    }
    pub fn midi(&mut self, data: [u8; 3]) {
        if let Some(event) = MidiEvent::from_midi_bytes(&data) {
            self.events.push((event, 0));
        }
    }
    pub fn held_notes(&self) -> usize {
        self.held.len()
    }
    /// Reinicia el plugin («Reiniciar plugins en transporte»). Suelta las notas con un note-off
    /// real (no solo `held.clear()`), por si el reset de `Effect` no corta la voz de golpe; no
    /// vacía `events` para no perder note-offs ya encolados (p. ej. de un Stop justo antes).
    pub fn reset(&mut self) {
        self.release_all();
        self.effect.reset();
        self.output = [[0.0; BLOCK]; 2];
    }
    pub fn render(&mut self, reference: &PluginRef, frames: usize) -> &[[f32; BLOCK]; 2] {
        let frames = frames.min(BLOCK);
        self.output = [[0.0; BLOCK]; 2];
        if frames == 0 || self.failed {
            return &self.output;
        }
        let mut i = 0;
        while i < self.held.len() {
            if let Some(left) = self.held[i].1 {
                if left < frames {
                    let (note, _) = self.held.remove(i);
                    self.events.push((
                        MidiEvent::NoteOff {
                            channel: MidiChannel::Ch1,
                            note,
                            velocity: 0,
                        },
                        left as i32,
                    ));
                    continue;
                }
                self.held[i].1 = Some(left - frames);
            }
            i += 1;
        }
        self.events.sort_by_key(|(_, offset)| *offset);
        match self.effect.process(Some(reference), frames, &self.events) {
            Ok(true) => {
                self.events.clear();
                for (i, channel) in self.output.iter_mut().enumerate() {
                    channel[..frames].copy_from_slice(
                        &self.effect.buffers.outputs
                            [i.min(self.effect.main_outputs.saturating_sub(1))][..frames],
                    );
                }
            }
            Ok(false) => {
                for (_, offset) in &mut self.events {
                    *offset = 0;
                }
            }
            Err(error) => {
                eprintln!("Error de instrumento VST3 {}: {error}", self.plugin_id);
                self.failed = true;
                self.events.clear();
            }
        }
        for x in self.output.iter_mut().flatten() {
            if !x.is_finite() {
                *x = 0.0;
            }
        }
        &self.output
    }
}

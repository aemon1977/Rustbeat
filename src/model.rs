use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OscWaveform {
    Sine,
    Triangle,
    Sawtooth,
    Square,
}

impl OscWaveform {
    pub const ALL: [OscWaveform; 4] = [
        OscWaveform::Sine,
        OscWaveform::Triangle,
        OscWaveform::Sawtooth,
        OscWaveform::Square,
    ];

    pub fn label(self) -> &'static str {
        match self {
            OscWaveform::Sine => "Sen",
            OscWaveform::Triangle => "Tri",
            OscWaveform::Sawtooth => "Sierra",
            OscWaveform::Square => "Cuad",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DrumType {
    Kick808,
    KickPunch,
    SnareTrap,
    SnareAcoustic,
    Clap,
    HatClosed,
    HatOpen,
    Rim,
    Tom,
    Crash,
}

impl DrumType {
    pub const ALL: [DrumType; 10] = [
        DrumType::Kick808,
        DrumType::KickPunch,
        DrumType::SnareTrap,
        DrumType::SnareAcoustic,
        DrumType::Clap,
        DrumType::HatClosed,
        DrumType::HatOpen,
        DrumType::Rim,
        DrumType::Tom,
        DrumType::Crash,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DrumType::Kick808 => "Bombo 808",
            DrumType::KickPunch => "Bombo Punch",
            DrumType::SnareTrap => "Caja Trap",
            DrumType::SnareAcoustic => "Caja Acústica",
            DrumType::Clap => "Palmas (Clap)",
            DrumType::HatClosed => "Charles Cerrado",
            DrumType::HatOpen => "Charles Abierto",
            DrumType::Rim => "Aro (Rimshot)",
            DrumType::Tom => "Tom",
            DrumType::Crash => "Platillo Crash",
        }
    }

    pub fn default_color(self) -> [u8; 3] {
        match self {
            DrumType::Kick808 | DrumType::KickPunch => [225, 110, 75],
            DrumType::SnareTrap | DrumType::SnareAcoustic => [78, 168, 222],
            DrumType::Clap => [235, 165, 65],
            DrumType::HatClosed | DrumType::HatOpen => [110, 210, 140],
            DrumType::Rim => [180, 130, 220],
            DrumType::Tom => [210, 130, 90],
            DrumType::Crash => [240, 200, 90],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterType {
    LowPass,
    HighPass,
    BandPass,
}

impl FilterType {
    pub const ALL: [FilterType; 3] = [
        FilterType::LowPass,
        FilterType::HighPass,
        FilterType::BandPass,
    ];
    pub fn label(self) -> &'static str {
        match self {
            FilterType::LowPass => "PB",
            FilterType::HighPass => "PA",
            FilterType::BandPass => "PBa",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LfoTarget {
    None,
    Pitch,
    Filter,
}

impl LfoTarget {
    pub const ALL: [LfoTarget; 3] = [LfoTarget::None, LfoTarget::Pitch, LfoTarget::Filter];
    pub fn label(self) -> &'static str {
        match self {
            LfoTarget::None => "No",
            LfoTarget::Pitch => "Tono",
            LfoTarget::Filter => "Filtro",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SynthParams {
    pub preset_name: String,
    pub osc1_wave: OscWaveform,
    pub osc1_level: f32,
    pub osc1_detune: f32, // cents -100..100
    pub osc1_coarse: i32, // semitones -24..24
    pub osc2_wave: OscWaveform,
    pub osc2_level: f32,
    pub osc2_detune: f32,
    pub osc2_coarse: i32,
    pub osc3_wave: OscWaveform,
    pub osc3_level: f32,
    pub osc3_detune: f32,
    pub osc3_coarse: i32,
    pub attack: f32,  // seconds
    pub decay: f32,   // seconds
    pub sustain: f32, // 0..1
    pub release: f32, // seconds
    pub filter_type: FilterType,
    pub filter_cutoff: f32,     // Hz 60..18000
    pub filter_resonance: f32,  // 0.05..0.95
    pub filter_env_amount: f32, // Hz -6000..8000
    pub lfo_rate: f32,          // Hz 0.1..20
    pub lfo_amount: f32,        // 0..1
    pub lfo_target: LfoTarget,
}

impl SynthParams {
    pub fn preset(name: &str) -> Self {
        match name {
            "3xOsc Sub" => Self {
                preset_name: "3xOsc Sub".into(),
                osc1_wave: OscWaveform::Sine,
                osc1_level: 0.85,
                osc1_detune: 0.0,
                osc1_coarse: -12,
                osc2_wave: OscWaveform::Triangle,
                osc2_level: 0.45,
                osc2_detune: 4.0,
                osc2_coarse: -12,
                osc3_wave: OscWaveform::Sawtooth,
                osc3_level: 0.18,
                osc3_detune: -5.0,
                osc3_coarse: 0,
                attack: 0.005,
                decay: 0.25,
                sustain: 0.75,
                release: 0.14,
                filter_type: FilterType::LowPass,
                filter_cutoff: 620.0,
                filter_resonance: 0.25,
                filter_env_amount: 900.0,
                lfo_rate: 2.0,
                lfo_amount: 0.0,
                lfo_target: LfoTarget::None,
            },
            "Supersaw Lead" => Self {
                preset_name: "Supersaw Lead".into(),
                osc1_wave: OscWaveform::Sawtooth,
                osc1_level: 0.75,
                osc1_detune: 0.0,
                osc1_coarse: 0,
                osc2_wave: OscWaveform::Sawtooth,
                osc2_level: 0.65,
                osc2_detune: -14.0,
                osc2_coarse: 0,
                osc3_wave: OscWaveform::Sawtooth,
                osc3_level: 0.65,
                osc3_detune: 14.0,
                osc3_coarse: 0,
                attack: 0.01,
                decay: 0.25,
                sustain: 0.8,
                release: 0.22,
                filter_type: FilterType::LowPass,
                filter_cutoff: 5200.0,
                filter_resonance: 0.22,
                filter_env_amount: 2400.0,
                lfo_rate: 5.5,
                lfo_amount: 0.08,
                lfo_target: LfoTarget::Pitch,
            },
            "Pluck Bell" => Self {
                preset_name: "Pluck Bell".into(),
                osc1_wave: OscWaveform::Triangle,
                osc1_level: 0.8,
                osc1_detune: 0.0,
                osc1_coarse: 0,
                osc2_wave: OscWaveform::Sine,
                osc2_level: 0.55,
                osc2_detune: 5.0,
                osc2_coarse: 12,
                osc3_wave: OscWaveform::Square,
                osc3_level: 0.2,
                osc3_detune: -6.0,
                osc3_coarse: 19,
                attack: 0.002,
                decay: 0.38,
                sustain: 0.05,
                release: 0.35,
                filter_type: FilterType::LowPass,
                filter_cutoff: 1200.0,
                filter_resonance: 0.32,
                filter_env_amount: 5500.0,
                lfo_rate: 4.0,
                lfo_amount: 0.0,
                lfo_target: LfoTarget::None,
            },
            "Acid 303" => Self {
                preset_name: "Acid 303".into(),
                osc1_wave: OscWaveform::Sawtooth,
                osc1_level: 0.85,
                osc1_detune: 0.0,
                osc1_coarse: -12,
                osc2_wave: OscWaveform::Square,
                osc2_level: 0.35,
                osc2_detune: 3.0,
                osc2_coarse: -12,
                osc3_wave: OscWaveform::Sine,
                osc3_level: 0.0,
                osc3_detune: 0.0,
                osc3_coarse: 0,
                attack: 0.002,
                decay: 0.22,
                sustain: 0.12,
                release: 0.08,
                filter_type: FilterType::LowPass,
                filter_cutoff: 380.0,
                filter_resonance: 0.78,
                filter_env_amount: 4800.0,
                lfo_rate: 3.0,
                lfo_amount: 0.1,
                lfo_target: LfoTarget::Filter,
            },
            "Warm Pad" => Self {
                preset_name: "Warm Pad".into(),
                osc1_wave: OscWaveform::Sawtooth,
                osc1_level: 0.65,
                osc1_detune: -9.0,
                osc1_coarse: 0,
                osc2_wave: OscWaveform::Triangle,
                osc2_level: 0.7,
                osc2_detune: 9.0,
                osc2_coarse: 0,
                osc3_wave: OscWaveform::Sine,
                osc3_level: 0.45,
                osc3_detune: 0.0,
                osc3_coarse: -12,
                attack: 0.28,
                decay: 0.6,
                sustain: 0.82,
                release: 0.65,
                filter_type: FilterType::LowPass,
                filter_cutoff: 1650.0,
                filter_resonance: 0.2,
                filter_env_amount: 1200.0,
                lfo_rate: 0.8,
                lfo_amount: 0.22,
                lfo_target: LfoTarget::Filter,
            },
            _ => Self {
                preset_name: "Electric Keys".into(),
                osc1_wave: OscWaveform::Sine,
                osc1_level: 0.8,
                osc1_detune: 0.0,
                osc1_coarse: 0,
                osc2_wave: OscWaveform::Triangle,
                osc2_level: 0.42,
                osc2_detune: 3.0,
                osc2_coarse: 12,
                osc3_wave: OscWaveform::Sine,
                osc3_level: 0.25,
                osc3_detune: -3.0,
                osc3_coarse: 24,
                attack: 0.004,
                decay: 0.55,
                sustain: 0.28,
                release: 0.32,
                filter_type: FilterType::LowPass,
                filter_cutoff: 3200.0,
                filter_resonance: 0.15,
                filter_env_amount: 1800.0,
                lfo_rate: 4.5,
                lfo_amount: 0.06,
                lfo_target: LfoTarget::Pitch,
            },
        }
    }

    pub const PRESETS: [&'static str; 6] = [
        "3xOsc Sub",
        "Supersaw Lead",
        "Pluck Bell",
        "Acid 303",
        "Warm Pad",
        "Electric Keys",
    ];
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DrumParams {
    pub drum_type: DrumType,
    pub pitch: f32, // semitones -12..12
    pub decay: f32, // multiplier 0.2..2.5
    pub tone: f32,  // 0..1
    pub punch: f32, // 0..1
}

impl DrumParams {
    pub fn default_for(drum_type: DrumType) -> Self {
        Self {
            drum_type,
            pitch: 0.0,
            decay: 1.0,
            tone: 0.72,
            punch: 0.65,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SampleBuffer {
    pub name: String,
    pub sample_rate: u32,
    #[serde(with = "crate::formats::pcm_base64")]
    pub left: Vec<f32>,
    #[serde(with = "crate::formats::pcm_base64")]
    pub right: Vec<f32>,
}

/// Dos muestras compartidas (mismo Arc) se comparan al instante
impl PartialEq for SampleBuffer {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
            || (self.sample_rate == other.sample_rate
                && self.name == other.name
                && self.left == other.left
                && self.right == other.right)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SamplerParams {
    pub sample_id: String,
    pub sample_name: String,
    pub pitch: f32, // semitones -24..24
    pub attack: f32,
    pub release: f32,
    pub filter_cutoff: f32,
    /// > 1: la muestra se trocea y cada nota desde C4 dispara un trozo
    #[serde(default)]
    pub slices: u32,
    /// Inicio de cada trozo en muestras (slicer por golpes). Vacío: trozos iguales
    #[serde(default)]
    pub slice_points: Vec<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum ChannelInstrument {
    Drum(DrumParams),
    Synth(SynthParams),
    Sampler(SamplerParams),
    Fm(crate::fm::FmParams),
    /// Instrumento externo CLAP o VST3 (variante conservada para abrir proyectos anteriores)
    Clap(PluginRef),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub color: [u8; 3],
    pub volume: f32, // 0..1.2
    pub pan: f32,    // -1..1
    pub muted: bool,
    pub solo: bool,
    pub mixer_track: usize, // 0 = Master, 1..16 = Insert
    pub instrument: ChannelInstrument,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct StepData {
    pub active: bool,
    pub velocity: f32, // 0..1
    pub pan: f32,      // -1..1
    pub pitch_offset: i8,
}

impl Default for StepData {
    fn default() -> Self {
        Self {
            active: false,
            velocity: 0.82,
            pan: 0.0,
            pitch_offset: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct NoteEvent {
    pub id: u64,
    pub pitch: i32, // MIDI note (60 = C4)
    pub start_step: f32,
    pub duration_steps: f32,
    pub velocity: f32,
    pub pan: f32,
    /// Nota deslizante: no suena sola, lleva las notas activas del sintetizador hasta su tono
    #[serde(default)]
    pub slide: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PatternChannelData {
    pub steps: Vec<StepData>,
    pub notes: Vec<NoteEvent>,
    /// Curvas de bend por nota grabadas desde MPE: id de nota → (pasos desde su inicio, semitonos)
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub bend: HashMap<u64, Vec<(f32, f32)>>,
    /// Igual para la presión (0 a 1) y el «slide» (CC 74, 0 a 1) por nota; solo suenan en plugins CLAP
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub pressure: HashMap<u64, Vec<(f32, f32)>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub slide: HashMap<u64, Vec<(f32, f32)>>,
}

impl PatternChannelData {
    pub fn new(len: usize) -> Self {
        Self {
            steps: vec![StepData::default(); len],
            notes: Vec::new(),
            bend: HashMap::new(),
            pressure: HashMap::new(),
            slide: HashMap::new(),
        }
    }

    pub fn ensure_len(&mut self, len: usize) {
        if self.steps.len() < len {
            self.steps.resize(len, StepData::default());
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Pattern {
    pub id: String,
    pub name: String,
    pub color: [u8; 3],
    pub length_steps: usize, // 16, 32, 64
    pub channels: HashMap<String, PatternChannelData>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PlaylistClip {
    pub id: u64,
    pub pattern_id: String,
    pub track_index: usize,
    pub start_step: f32,
    pub length_steps: f32,
    #[serde(default)]
    pub kind: ClipKind,
    /// Parte del contenido que se salta al principio (clips cortados)
    #[serde(default)]
    pub offset_steps: f32,
    #[serde(default)]
    pub muted: bool,
    /// Fundidos de entrada y salida de un clip de audio, en pasos
    #[serde(default)]
    pub fade_in: f32,
    #[serde(default)]
    pub fade_out: f32,
    /// Ganancia del clip en dB (0 = sin cambio)
    #[serde(default)]
    pub gain_db: f32,
    /// Grupo de tomas (0 = ninguno): clips grabados sobre la misma zona. Solo suena lo que no está silenciado.
    #[serde(default)]
    pub take_group: u64,
    #[serde(default)]
    pub automation_curve: AutomationCurve,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub enum ClipKind {
    #[default]
    Pattern,
    Audio {
        sample_id: String,
        mixer_track: usize,
    },
    /// Puntos (paso relativo al clip, valor 0..1) ordenados por paso
    Automation {
        target: AutoTarget,
        points: Vec<(f32, f32)>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum AutoTarget {
    Unmapped { label: String },
    MasterPitch,
    SendLevel {
        from: usize,
        to: usize,
    },
    EqBand {
        track: usize,
        fx_id: u64,
        band: usize,
        parameter: crate::eq::EqParameter,
    },
    NativeParam {
        channel_id: String,
        parameter: crate::native_params::Parameter,
    },
    #[default]
    MasterVolume,
    Tempo,
    MixerVolume(usize),
    MixerPan(usize),
    ChannelVolume(String),
    ChannelPan(String),
    FxMix {
        track: usize,
        fx_id: u64,
    },
    FxParam {
        track: usize,
        fx_id: u64,
        param: usize,
    },
    PluginFxParam {
        track: usize,
        fx_id: u64,
        param_id: u32,
    },
    InstrumentParam {
        channel_id: String,
        param_id: u32,
    },
}

impl AutoTarget {
    /// Rango real del parámetro al que corresponde 0..1
    pub fn range(&self) -> (f32, f32) {
        match self {
            AutoTarget::Unmapped { .. } => (0.0, 1.0),
            AutoTarget::NativeParam { parameter, .. } => parameter.range(),
            AutoTarget::MasterPitch => (-12.0, 12.0),
            AutoTarget::SendLevel { .. } => (0.0, 1.0),
            AutoTarget::EqBand { parameter, .. } => parameter.range(),
            AutoTarget::Tempo => (40.0, 240.0),
            AutoTarget::MasterVolume | AutoTarget::MixerVolume(_) => (0.0, 1.25),
            AutoTarget::ChannelVolume(_) => (0.0, 1.2),
            AutoTarget::MixerPan(_) | AutoTarget::ChannelPan(_) => (-1.0, 1.0),
            AutoTarget::PluginFxParam { .. }
            | AutoTarget::InstrumentParam { .. }
            | AutoTarget::FxMix { .. }
            | AutoTarget::FxParam { .. } => (0.0, 1.0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutomationCurve {
    #[default]
    Linear,
    Smooth,
    Hold,
    Fast,
    Slow,
}

impl AutomationCurve {
    pub const ALL: [(Self, &'static str); 5] = [
        (Self::Linear, "Lineal"),
        (Self::Smooth, "Suave"),
        (Self::Hold, "Escalonada"),
        (Self::Fast, "Rápida"),
        (Self::Slow, "Lenta"),
    ];
}

/// Interpolación lineal entre puntos de automatización
#[cfg(test)]
pub fn automation_value(points: &[(f32, f32)], step: f32) -> Option<f32> {
    automation_value_with_curve(points, step, AutomationCurve::Linear)
}

pub fn automation_value_with_curve(
    points: &[(f32, f32)],
    step: f32,
    curve: AutomationCurve,
) -> Option<f32> {
    let first = points.first()?;
    if step <= first.0 {
        return Some(first.1);
    }
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        if step <= b.0 {
            let t = (step - a.0) / (b.0 - a.0).max(1e-6);
            let t = match curve {
                AutomationCurve::Linear => t,
                AutomationCurve::Smooth => t * t * (3.0 - 2.0 * t),
                AutomationCurve::Hold => {
                    if t < 1.0 {
                        0.0
                    } else {
                        1.0
                    }
                }
                AutomationCurve::Fast => t.sqrt(),
                AutomationCurve::Slow => t * t,
            };
            return Some(a.1 + (b.1 - a.1) * t);
        }
    }
    points.last().map(|p| p.1)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PlaylistTrack {
    pub index: usize,
    pub name: String,
    pub color: [u8; 3],
    pub muted: bool,
    pub solo: bool,
    /// Pertenece al grupo de la primera pista no agrupada que tiene encima
    #[serde(default)]
    pub grouped: bool,
    #[serde(default)]
    pub collapsed: bool,
    /// Las grabaciones de audio caen en esta pista (o en la siguiente libre)
    #[serde(default)]
    pub record_armed: bool,
    /// Inserción del mezclador a la que va el audio de esta pista (None = la de cada clip)
    #[serde(default)]
    pub mixer_track: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EffectType {
    Eq3,
    Delay,
    Reverb,
    Overdrive,
    Filter,
    Compressor,
    ParamEq,
    Chorus,
    Flanger,
    Phaser,
    Limiter,
    SoftClipper,
    /// Plugin CLAP externo (sus datos van en `MixerEffect::plugin`)
    Clap,
}

impl EffectType {
    pub const ALL: [EffectType; 12] = [
        EffectType::Chorus,
        EffectType::Flanger,
        EffectType::Phaser,
        EffectType::Limiter,
        EffectType::SoftClipper,
        EffectType::ParamEq,
        EffectType::Eq3,
        EffectType::Delay,
        EffectType::Reverb,
        EffectType::Overdrive,
        EffectType::Filter,
        EffectType::Compressor,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EffectType::Eq3 => "EQ Paramétrico (3B)",
            EffectType::Delay => "Retardo (Delay)",
            EffectType::Reverb => "Reverb",
            EffectType::Overdrive => "Distorsión Rápida",
            EffectType::Filter => "Filtro Resonante",
            EffectType::Compressor => "Limitador / Compresor",
            EffectType::ParamEq => "EQ Paramétrico (gráfico)",
            EffectType::Chorus => "Chorus",
            EffectType::Flanger => "Flanger",
            EffectType::Phaser => "Phaser",
            EffectType::Limiter => "Limitador",
            EffectType::SoftClipper => "Soft Clipper",
            EffectType::Clap => "Plugin externo",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PluginParam {
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub value: f64,
    pub stepped: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PluginRef {
    pub path: String,
    pub id: String,
    pub name: String,
    pub params: Vec<PluginParam>,
    /// Estado interno que entrega el plugin (base64); se recoge al guardar
    #[serde(default)]
    pub state: Option<String>,
}

/// El estado interno no cuenta como edición: algunos plugins no lo guardan igual dos veces y
/// los cambios que hace el usuario ya se ven en `params`.
impl PartialEq for PluginRef {
    fn eq(&self, other: &Self) -> bool {
        (&self.path, &self.id, &self.name, &self.params)
            == (&other.path, &other.id, &other.name, &other.params)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MixerEffect {
    pub id: u64,
    pub effect_type: EffectType,
    pub enabled: bool,
    pub mix: f32, // 0..1
    // Generic normalized/named parameters:
    pub p1: f32,
    pub p2: f32,
    pub p3: f32,
    pub p4: f32,
    /// Solo para el EQ gráfico
    #[serde(default)]
    pub bands: Vec<crate::eq::EqBand>,
    #[serde(default)]
    pub plugin: Option<PluginRef>,
}

impl MixerEffect {
    pub fn new(id: u64, effect_type: EffectType) -> Self {
        // (mezcla, p1, p2, p3, p4)
        let simple = |mix, p1, p2, p3, p4| Self {
            id,
            effect_type,
            enabled: true,
            mix,
            p1,
            p2,
            p3,
            p4,
            bands: Vec::new(),
            plugin: None,
        };
        match effect_type {
            EffectType::Clap => simple(1.0, 0.0, 0.0, 0.0, 0.0),
            EffectType::Chorus => simple(0.6, 0.2, 0.55, 0.0, 0.7),
            EffectType::Flanger => simple(0.7, 0.1, 0.7, 0.6, 0.5),
            EffectType::Phaser => simple(0.8, 0.15, 0.7, 0.5, 0.4),
            EffectType::Limiter => simple(1.0, 0.0, 0.95, 0.25, 0.0),
            EffectType::SoftClipper => simple(1.0, 0.65, 0.5, 0.0, 0.0),
            EffectType::ParamEq => Self {
                id,
                effect_type,
                enabled: true,
                mix: 1.0,
                p1: 0.5,
                p2: 0.5,
                p3: 0.5,
                p4: 0.5,
                bands: crate::eq::default_bands(),
                plugin: None,
            },
            EffectType::Eq3 => Self {
                id,
                effect_type,
                enabled: true,
                mix: 1.0,
                p1: 0.5, // Low gain (0..1 -> -12..+12 dB)
                p2: 0.5, // Mid gain
                p3: 0.5, // High gain
                p4: 0.5,
                bands: Vec::new(),
                plugin: None,
            },
            EffectType::Delay => Self {
                id,
                effect_type,
                enabled: true,
                mix: 0.3,
                p1: 0.35, // Time (0.05..0.85s)
                p2: 0.42, // Feedback (0..0.88)
                p3: 0.65, // Damp / Tone
                p4: 0.6,  // Stereo spread
                bands: Vec::new(),
                plugin: None,
            },
            EffectType::Reverb => Self {
                id,
                effect_type,
                enabled: true,
                mix: 0.28,
                p1: 0.6,  // Room size
                p2: 0.45, // Damping
                p3: 0.8,  // Width
                p4: 0.0,
                bands: Vec::new(),
                plugin: None,
            },
            EffectType::Overdrive => Self {
                id,
                effect_type,
                enabled: true,
                mix: 0.65,
                p1: 0.45, // Drive
                p2: 0.75, // Tone
                p3: 0.5,  // Post level
                p4: 0.0,
                bands: Vec::new(),
                plugin: None,
            },
            EffectType::Filter => Self {
                id,
                effect_type,
                enabled: true,
                mix: 1.0,
                p1: 0.65, // Cutoff
                p2: 0.25, // Resonance
                p3: 0.0,  // Mode (0=LP, 0.5=BP, 1=HP)
                p4: 0.0,
                bands: Vec::new(),
                plugin: None,
            },
            EffectType::Compressor => Self {
                id,
                effect_type,
                enabled: true,
                mix: 1.0,
                p1: 0.55, // Threshold
                p2: 0.45, // Ratio
                p3: 0.25, // Release
                p4: 0.3,  // Makeup
                bands: Vec::new(),
                plugin: None,
            },
        }
    }

    pub fn display_name(&self) -> &str {
        self.plugin
            .as_ref()
            .map_or_else(|| self.effect_type.label(), |p| &p.name)
    }

    pub fn param_labels(&self) -> [&'static str; 4] {
        match self.effect_type {
            EffectType::Eq3 => ["Graves", "Medios", "Agudos", "Salida"],
            EffectType::Delay => ["Tiempo", "Realim.", "Tono", "PingPong"],
            EffectType::Reverb => ["Tamaño", "Amort.", "Anchura", "Pre"],
            EffectType::Overdrive => ["Satur.", "Tono", "Nivel", "-"],
            EffectType::Filter => ["Corte", "Reso.", "Modo", "-"],
            EffectType::Compressor => ["Umbral", "Relac.", "Relaj.", "Gananc."],
            // ponytail: las bandas del EQ gráfico no son automatizables; añadir AutoTarget por banda si hace falta
            EffectType::ParamEq => ["-", "-", "-", "-"],
            EffectType::Chorus => ["Velocidad", "Profund.", "-", "Estéreo"],
            EffectType::Flanger => ["Velocidad", "Profund.", "Realim.", "Estéreo"],
            EffectType::Phaser => ["Velocidad", "Profund.", "Realim.", "Estéreo"],
            EffectType::Limiter => ["Ganancia", "Techo", "Relaj.", "-"],
            EffectType::SoftClipper => ["Umbral", "Salida", "-", "-"],
            EffectType::Clap => ["-", "-", "-", "-"],
        }
    }
}

fn default_stereo_width() -> f32 {
    1.0
}

fn default_route_to_master() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MixerTrack {
    /// Ecualizador integrado del inserto (3 bandas: graves, medios y agudos), como el de cada inserto de FL
    #[serde(default = "default_insert_eq")]
    pub eq_bands: Vec<crate::eq::EqBand>,
    pub index: usize, // 0 = Master, 1..16 = Insert
    pub name: String,
    pub color: [u8; 3],
    pub volume: f32, // 0..1.25 (1.0 = 0 dB)
    pub pan: f32,    // -1..1
    #[serde(default = "default_stereo_width")]
    pub stereo_width: f32, // 0 = mono, 1 = normal, 2 = wide
    #[serde(default)]
    pub invert_phase: bool,
    pub muted: bool,
    pub solo: bool,
    pub effects: Vec<MixerEffect>,
    /// (pista destino, nivel). El grafo de envíos no puede contener ciclos.
    #[serde(default)]
    pub sends: Vec<(usize, f32)>,
    #[serde(default = "default_route_to_master")]
    pub route_to_master: bool,
    /// Par de canales del dispositivo (0 = 1-2, 1 = 3-4...) al que sale la pista directamente, sin pasar
    /// por el Maestro. Solo al tocar por el dispositivo; la exportación la mezcla en el Maestro.
    #[serde(default)]
    pub output_pair: Option<u16>,
    /// Canal físico de entrada (base 0); None = pista no armada para grabar.
    #[serde(default)]
    pub record_input: Option<u16>,
    #[serde(default)]
    pub record_stereo: bool,
    #[serde(default)]
    pub input_monitor: bool,
    /// (pista que dispara, intensidad 0..1)
    #[serde(default)]
    pub sidechain: Option<(usize, f32)>,
    /// Muestra con la que se congeló la pista (ver `edit::freeze_track`); None = pista normal
    #[serde(default)]
    pub frozen: Option<String>,
    /// Retardo de la pista en milisegundos (0 = ninguno): su salida suena ese tiempo más tarde
    #[serde(default)]
    pub delay_ms: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoopMode {
    Pattern,
    Song,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScaleType {
    None,
    MinorNatural,
    Major,
    MinorPentatonic,
    Dorian,
    Phrygian,
}

impl ScaleType {
    pub const ALL: [ScaleType; 6] = [
        ScaleType::None,
        ScaleType::MinorNatural,
        ScaleType::Major,
        ScaleType::MinorPentatonic,
        ScaleType::Dorian,
        ScaleType::Phrygian,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ScaleType::None => "Desactivada",
            ScaleType::MinorNatural => "Menor Natural",
            ScaleType::Major => "Mayor",
            ScaleType::MinorPentatonic => "Pentatónica",
            ScaleType::Dorian => "Dórica",
            ScaleType::Phrygian => "Frigia",
        }
    }

    pub fn contains(self, pitch: i32, root: i32) -> bool {
        if self == ScaleType::None {
            return false;
        }
        let iv = ((pitch - root) % 12 + 12) % 12;
        match self {
            ScaleType::None => false,
            ScaleType::MinorNatural => matches!(iv, 0 | 2 | 3 | 5 | 7 | 8 | 10),
            ScaleType::Major => matches!(iv, 0 | 2 | 4 | 5 | 7 | 9 | 11),
            ScaleType::MinorPentatonic => matches!(iv, 0 | 3 | 5 | 7 | 10),
            ScaleType::Dorian => matches!(iv, 0 | 2 | 3 | 5 | 7 | 9 | 10),
            ScaleType::Phrygian => matches!(iv, 0 | 1 | 3 | 5 | 7 | 8 | 10),
        }
    }
}

fn default_beats() -> u32 {
    4
}

/// Maestro + 64 insertos
pub const MIXER_TRACKS: usize = 126;
/// Color de un inserto sin color propio: gris uniforme, como en FL
pub const NEUTRAL_TRACK: [u8; 3] = [78, 90, 102];
pub fn default_insert_eq() -> Vec<crate::eq::EqBand> {
    use crate::eq::{BandKind, EqBand};
    vec![
        EqBand { kind: BandKind::LowShelf, freq: 100.0, gain_db: 0.0, q: 0.7 },
        EqBand { kind: BandKind::Peak, freq: 1000.0, gain_db: 0.0, q: 1.0 },
        EqBand { kind: BandKind::HighShelf, freq: 6000.0, gain_db: 0.0, q: 0.7 },
    ]
}
fn default_mixer_visible() -> usize {
    16
}
pub const MAX_INSERT: usize = MIXER_TRACKS - 1;
pub const PLAYLIST_TRACKS: usize = 100;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectMetadata {
    pub author: String,
    pub genre: String,
    pub comments: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlpNoteRef {
    pub event_index: usize,
    pub record_index: usize,
    pub channel: u16,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlpClipRef {
    pub event_index: usize,
    pub record_index: usize,
    pub record_size: usize,
    pub item: u16,
    pub automation_channel: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlpSource {
    pub original: Vec<u8>,
    pub baseline: String,
    pub ppq: u16,
    pub version: (u32, u32),
    pub channels: HashMap<String, u16>,
    pub patterns: HashMap<String, u16>,
    pub notes: HashMap<u64, FlpNoteRef>,
    pub clips: HashMap<u64, FlpClipRef>,
    pub automation_events: HashMap<u16, usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ProjectState {
    pub name: String,
    #[serde(default)]
    pub metadata: ProjectMetadata,
    pub bpm: f32,
    /// Pulsos (negras) por compás: 4 = 4/4, 3 = 3/4
    #[serde(default = "default_beats")]
    pub beats_per_bar: u32,
    pub swing: f32, // 0..0.75
    pub master_volume: f32,
    #[serde(default)]
    pub master_pitch: f32, // -12..12 semitones
    pub metronome_enabled: bool,
    pub loop_mode: LoopMode,
    #[serde(default)]
    pub song_loop_start: Option<f32>,
    #[serde(default)]
    pub song_loop_end: Option<f32>,
    pub active_pattern_id: String,
    pub selected_channel_id: String,
    pub selected_mixer_track: usize,
    /// Insertos que muestra el Mezclador (como en FL: 16 y el «+» añade más); los que se usan se ven siempre
    #[serde(default = "default_mixer_visible")]
    pub mixer_visible: usize,
    pub next_id: u64,
    pub channels: Vec<Channel>,
    pub patterns: Vec<Pattern>,
    pub playlist_tracks: Vec<PlaylistTrack>,
    pub playlist_clips: Vec<PlaylistClip>,
    #[serde(default)]
    pub markers: Vec<(f32, String)>,
    pub mixer_tracks: Vec<MixerTrack>,
    #[serde(default)]
    pub midi_bindings: Vec<crate::midi_control::MidiBinding>,
    #[serde(default)]
    // Audio float32 comprimido sin pérdida dentro del .flrs.
    pub samples: HashMap<String, Arc<SampleBuffer>>,
    #[serde(default)]
    pub flp_source: Option<FlpSource>,
}

impl ProjectState {
    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn active_pattern(&self) -> Option<&Pattern> {
        self.patterns
            .iter()
            .find(|p| p.id == self.active_pattern_id)
    }

    pub fn active_pattern_mut(&mut self) -> Option<&mut Pattern> {
        let id = self.active_pattern_id.clone();
        self.patterns.iter_mut().find(|p| p.id == id)
    }

    pub fn selected_channel(&self) -> Option<&Channel> {
        self.channels
            .iter()
            .find(|c| c.id == self.selected_channel_id)
    }

    pub fn automation_get(&mut self, target: &AutoTarget) -> Option<&mut f32> {
        match target {
            AutoTarget::Unmapped { .. } => None,
            AutoTarget::PluginFxParam { .. } | AutoTarget::InstrumentParam { .. } => None,
            AutoTarget::NativeParam {
                channel_id,
                parameter,
            } => self.native_parameter(channel_id, *parameter),
            AutoTarget::MasterPitch => Some(&mut self.master_pitch),
            AutoTarget::SendLevel { from, to } => self
                .mixer_tracks
                .get_mut(*from)?
                .sends
                .iter_mut()
                .find(|s| s.0 == *to)
                .map(|s| &mut s.1),
            AutoTarget::EqBand {
                track,
                fx_id,
                band,
                parameter,
            } => {
                let fx = self
                    .mixer_tracks
                    .get_mut(*track)?
                    .effects
                    .iter_mut()
                    .find(|f| f.id == *fx_id && f.effect_type == EffectType::ParamEq)?;
                let band = fx.bands.get_mut(*band)?;
                Some(match parameter {
                    crate::eq::EqParameter::Frequency => &mut band.freq,
                    crate::eq::EqParameter::Gain => &mut band.gain_db,
                    crate::eq::EqParameter::Q => &mut band.q,
                })
            }
            AutoTarget::MasterVolume => Some(&mut self.master_volume),
            AutoTarget::Tempo => Some(&mut self.bpm),
            AutoTarget::MixerVolume(t) => self.mixer_tracks.get_mut(*t).map(|m| &mut m.volume),
            AutoTarget::MixerPan(t) => self.mixer_tracks.get_mut(*t).map(|m| &mut m.pan),
            AutoTarget::ChannelVolume(id) => self
                .channels
                .iter_mut()
                .find(|c| &c.id == id)
                .map(|c| &mut c.volume),
            AutoTarget::ChannelPan(id) => self
                .channels
                .iter_mut()
                .find(|c| &c.id == id)
                .map(|c| &mut c.pan),
            AutoTarget::FxMix { track, fx_id } => self
                .mixer_tracks
                .get_mut(*track)?
                .effects
                .iter_mut()
                .find(|f| f.id == *fx_id)
                .map(|f| &mut f.mix),
            AutoTarget::FxParam {
                track,
                fx_id,
                param,
            } => {
                let fx = self
                    .mixer_tracks
                    .get_mut(*track)?
                    .effects
                    .iter_mut()
                    .find(|f| f.id == *fx_id)?;
                Some(match param {
                    0 => &mut fx.p1,
                    1 => &mut fx.p2,
                    2 => &mut fx.p3,
                    _ => &mut fx.p4,
                })
            }
        }
    }

    fn automation_plugin_param(&mut self, target: &AutoTarget) -> Option<&mut PluginParam> {
        let (plugin, param_id) = match target {
            AutoTarget::PluginFxParam {
                track,
                fx_id,
                param_id,
            } => (
                self.mixer_tracks
                    .get_mut(*track)?
                    .effects
                    .iter_mut()
                    .find(|f| f.id == *fx_id)?
                    .plugin
                    .as_mut()?,
                *param_id,
            ),
            AutoTarget::InstrumentParam {
                channel_id,
                param_id,
            } => {
                let ChannelInstrument::Clap(plugin) = &mut self
                    .channels
                    .iter_mut()
                    .find(|c| &c.id == channel_id)?
                    .instrument
                else {
                    return None;
                };
                (plugin, *param_id)
            }
            _ => return None,
        };
        plugin.params.iter_mut().find(|p| p.id == param_id)
    }

    pub fn automation_read(&mut self, target: &AutoTarget) -> Option<f32> {
        if let Some(p) = self.automation_plugin_param(target) {
            return Some(
                ((p.value - p.min) / (p.max - p.min).max(f64::EPSILON)).clamp(0.0, 1.0) as f32,
            );
        }
        self.automation_get(target).copied()
    }

    pub fn automation_write(&mut self, target: &AutoTarget, normalized: f32) {
        let normalized = normalized.clamp(0.0, 1.0);
        if let Some(p) = self.automation_plugin_param(target) {
            let value = p.min + normalized as f64 * (p.max - p.min);
            p.value = if p.stepped { value.round() } else { value }.clamp(p.min, p.max);
            return;
        }
        let (min, max) = target.range();
        if let Some(slot) = self.automation_get(target) {
            *slot = min + normalized * (max - min);
        }
    }

    /// Pistas visibles de la Playlist (las de un grupo plegado se ocultan)
    pub fn visible_tracks(&self) -> Vec<usize> {
        let mut hidden = false;
        self.playlist_tracks
            .iter()
            .enumerate()
            .filter(|(i, t)| {
                if !t.grouped || *i == 0 {
                    hidden = t.collapsed;
                    true
                } else {
                    !hidden
                }
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// Escribe en los parámetros el valor de los clips de automatización activos en `step`
    pub fn apply_automation(&mut self, step: f32) {
        let any_solo = self.playlist_tracks.iter().any(|t| t.solo);
        let mut values = Vec::new();
        for clip in &self.playlist_clips {
            let ClipKind::Automation { target, points } = &clip.kind else {
                continue;
            };
            let muted = clip.muted
                || self
                    .playlist_tracks
                    .get(clip.track_index)
                    .is_some_and(|t| t.muted || (any_solo && !t.solo));
            let local = step - clip.start_step;
            if muted || local < 0.0 || local >= clip.length_steps {
                continue;
            }
            if let Some(v) = automation_value_with_curve(
                points,
                local + clip.offset_steps,
                clip.automation_curve,
            ) {
                values.push((target.clone(), v));
            }
        }
        if let Some(bpm) = self.bpm_at(step) {
            self.bpm = bpm;
        }
        for (target, v) in values {
            if target == AutoTarget::Tempo {
                continue;
            }
            self.automation_write(&target, v);
        }
    }

    pub fn automation_label(&self, target: &AutoTarget) -> String {
        let track = |t: &usize| {
            self.mixer_tracks
                .get(*t)
                .map(|m| m.name.clone())
                .unwrap_or_default()
        };
        let channel = |id: &String| {
            self.channels
                .iter()
                .find(|c| &c.id == id)
                .map(|c| c.name.clone())
                .unwrap_or_default()
        };
        let fx = |t: &usize, id: &u64| {
            self.mixer_tracks
                .get(*t)
                .and_then(|m| m.effects.iter().find(|f| f.id == *id))
        };
        match target {
            AutoTarget::Unmapped { label } => format!("Automatización sin destino - {label}"),
            AutoTarget::NativeParam {
                channel_id,
                parameter,
            } => format!("{} - {}", channel(channel_id), parameter.label()),
            AutoTarget::MasterPitch => "Tono Maestro".into(),
            AutoTarget::SendLevel { from, to } => {
                format!("{} → {} - Envío", track(from), track(to))
            }
            AutoTarget::EqBand {
                track: t,
                band,
                parameter,
                ..
            } => format!(
                "{} - EQ banda {} - {}",
                track(t),
                band + 1,
                parameter.label()
            ),
            AutoTarget::MasterVolume => "Volumen Maestro".into(),
            AutoTarget::Tempo => "Tempo".into(),
            AutoTarget::MixerVolume(t) => format!("{} - Volumen", track(t)),
            AutoTarget::MixerPan(t) => format!("{} - Panoramización", track(t)),
            AutoTarget::ChannelVolume(id) => format!("{} - Volumen de canal", channel(id)),
            AutoTarget::ChannelPan(id) => format!("{} - Pan de canal", channel(id)),
            AutoTarget::PluginFxParam {
                track: t,
                fx_id,
                param_id,
            } => {
                let effect = fx(t, fx_id).and_then(|f| f.plugin.as_ref());
                let name = effect
                    .and_then(|p| p.params.iter().find(|p| p.id == *param_id))
                    .map(|p| p.name.as_str())
                    .unwrap_or("Parámetro eliminado");
                format!(
                    "{} - {} - {name}",
                    track(t),
                    effect
                        .map(|p| p.name.as_str())
                        .unwrap_or("Plugin eliminado")
                )
            }
            AutoTarget::InstrumentParam {
                channel_id,
                param_id,
            } => {
                let name = self
                    .channels
                    .iter()
                    .find(|c| &c.id == channel_id)
                    .and_then(|c| match &c.instrument {
                        ChannelInstrument::Clap(p) => p
                            .params
                            .iter()
                            .find(|p| p.id == *param_id)
                            .map(|p| p.name.as_str()),
                        _ => None,
                    })
                    .unwrap_or("Parámetro eliminado");
                format!("{} - {name}", channel(channel_id))
            }
            AutoTarget::FxMix { track: t, fx_id } => format!(
                "{} - {} - Mezcla",
                track(t),
                fx(t, fx_id).map(|f| f.effect_type.label()).unwrap_or("FX")
            ),
            AutoTarget::FxParam {
                track: t,
                fx_id,
                param,
            } => match fx(t, fx_id) {
                Some(f) => format!(
                    "{} - {} - {}",
                    track(t),
                    f.effect_type.label(),
                    f.param_labels()[(*param).min(3)]
                ),
                None => "FX eliminado".into(),
            },
        }
    }

    /// Primera pista de la Playlist libre en el rango dado
    pub fn free_playlist_track(&self, start: f32, len: f32) -> usize {
        self.free_playlist_track_from(0, start, len)
    }

    pub fn free_playlist_track_from(&self, from: usize, start: f32, len: f32) -> usize {
        (from.min(self.playlist_tracks.len())..self.playlist_tracks.len())
            .find(|t| {
                !self.playlist_clips.iter().any(|c| {
                    c.track_index == *t
                        && c.start_step < start + len
                        && start < c.start_step + c.length_steps
                })
            })
            .unwrap_or(0)
    }

    pub fn add_audio_clip(&mut self, sample_id: &str, start: f32, mixer_track: usize) -> bool {
        self.add_audio_clip_from(sample_id, start, mixer_track, 0)
    }

    /// Una grabación: cae en la pista armada (o la siguiente libre) en vez de la primera libre
    pub fn add_recorded_clip(&mut self, sample_id: &str, start: f32, mixer_track: usize) -> bool {
        let from = self.playlist_tracks.iter().position(|t| t.record_armed).unwrap_or(0);
        self.add_audio_clip_from(sample_id, start, mixer_track, from)
    }

    fn add_audio_clip_from(&mut self, sample_id: &str, start: f32, mixer_track: usize, from: usize) -> bool {
        let Some(buf) = self.samples.get(sample_id) else {
            return false;
        };
        let seconds = buf.left.len() as f32 / buf.sample_rate.max(1) as f32;
        let length_steps = (seconds * self.bpm.max(30.0) / 60.0 * 4.0).max(1.0);
        let id = self.alloc_id();
        let track_index = self.free_playlist_track_from(from, start, length_steps);
        self.playlist_clips.push(PlaylistClip {
            id,
            pattern_id: String::new(),
            track_index,
            start_step: start,
            length_steps,
            kind: ClipKind::Audio {
                sample_id: sample_id.into(),
                mixer_track,
            },
            offset_steps: 0.0,
            muted: false,
            fade_in: 0.0,
            fade_out: 0.0,
            gain_db: 0.0,
            take_group: 0,
            automation_curve: crate::model::AutomationCurve::Linear,
        });
        true
    }

    pub fn add_automation_clip(&mut self, target: AutoTarget, start: f32) {
        let (min, max) = target.range();
        let Some(current) = self.automation_read(&target) else {
            return;
        };
        let value = ((current - min) / (max - min)).clamp(0.0, 1.0);
        let length_steps = self.steps_per_bar() * 4.0;
        let id = self.alloc_id();
        let track_index = self.free_playlist_track(start, length_steps);
        self.playlist_clips.push(PlaylistClip {
            id,
            pattern_id: String::new(),
            track_index,
            start_step: start,
            length_steps,
            kind: ClipKind::Automation {
                target,
                points: vec![(0.0, value), (length_steps, value)],
            },
            offset_steps: 0.0,
            muted: false,
            fade_in: 0.0,
            fade_out: 0.0,
            gain_db: 0.0,
            take_group: 0,
            automation_curve: crate::model::AutomationCurve::Linear,
        });
    }

    /// Igualdad de lo que se guarda como obra: ignora qué está seleccionado en pantalla
    pub fn same_content(&self, other: &Self) -> bool {
        let Self {
            name,
            metadata,
            bpm,
            beats_per_bar,
            swing,
            master_volume,
            master_pitch,
            metronome_enabled,
            loop_mode: _,
            song_loop_start,
            song_loop_end,
            active_pattern_id: _,
            selected_channel_id: _,
            selected_mixer_track: _,
            mixer_visible: _,
            next_id: _,
            channels,
            patterns,
            playlist_tracks,
            playlist_clips,
            markers,
            mixer_tracks,
            midi_bindings,
            samples,
            flp_source: _,
        } = self;
        *name == other.name
            && *metadata == other.metadata
            && *bpm == other.bpm
            && *beats_per_bar == other.beats_per_bar
            && *swing == other.swing
            && *master_volume == other.master_volume
            && *master_pitch == other.master_pitch
            && *metronome_enabled == other.metronome_enabled
            && *song_loop_start == other.song_loop_start
            && *song_loop_end == other.song_loop_end
            && *channels == other.channels
            && *patterns == other.patterns
            && *playlist_tracks == other.playlist_tracks
            && *playlist_clips == other.playlist_clips
            && *markers == other.markers
            && *midi_bindings == other.midi_bindings
            && *mixer_tracks == other.mixer_tracks
            && *samples == other.samples
    }

    /// Quita las muestras que ningún canal ni clip de audio utiliza
    pub fn drop_unused_samples(&mut self) {
        let used: std::collections::HashSet<&String> = self
            .channels
            .iter()
            .filter_map(|c| match &c.instrument {
                ChannelInstrument::Sampler(s) => Some(&s.sample_id),
                _ => None,
            })
            .chain(self.playlist_clips.iter().filter_map(|c| match &c.kind {
                ClipKind::Audio { sample_id, .. } => Some(sample_id),
                _ => None,
            }))
            .collect();
        self.samples.retain(|id, _| used.contains(id));
    }

    /// Completa proyectos guardados con versiones anteriores
    pub fn upgrade(&mut self) {
        // proyectos antiguos: los nombres de serie «Inserto N» pasan a «Inserción N» (como lo llama FL)
        for (i, track) in self.mixer_tracks.iter_mut().enumerate() {
            if track.name == format!("Inserto {i}") {
                track.name = format!("Inserción {i}");
            }
        }
        for track in Self::default_mixer_tracks()
            .into_iter()
            .skip(self.mixer_tracks.len())
        {
            self.mixer_tracks.push(track);
        }
        for track in Self::default_playlist_tracks()
            .into_iter()
            .skip(self.playlist_tracks.len())
        {
            self.playlist_tracks.push(track);
        }
    }

    pub fn steps_per_bar(&self) -> f32 {
        (self.beats_per_bar.clamp(1, 16) * 4) as f32
    }

    /// Desplaza una posición musical por tiempo real, incluyendo los clips de tempo.
    pub fn shift_step_seconds(&self, start: f32, seconds: f32) -> f32 {
        if !start.is_finite() || !seconds.is_finite() {
            return start;
        }
        let direction = seconds.signum();
        let mut step = start;
        let mut remaining = seconds.abs().min(3600.0);
        while remaining > 0.000001 {
            let delta = 1.0 / 16.0;
            let bpm = self
                .bpm_at(step + direction * delta * 0.5)
                .unwrap_or(self.bpm)
                .max(30.0);
            let duration = delta * 15.0 / bpm;
            if duration >= remaining {
                step += direction * remaining * bpm / 15.0;
                break;
            }
            step += direction * delta;
            remaining -= duration;
        }
        step
    }

    /// Inicio del compás que contiene `step`
    pub fn bar_start(&self, step: f32) -> f32 {
        (step / self.steps_per_bar()).floor() * self.steps_per_bar()
    }

    /// Tempo que marcan los clips de automatización en `step` (se mantiene el último valor).
    /// `None` si no hay ningún clip de tempo.
    pub fn bpm_at(&self, step: f32) -> Option<f32> {
        let any_solo = self.playlist_tracks.iter().any(|t| t.solo);
        let (mut current, mut first): (Option<(f32, f32)>, Option<(f32, f32)>) = (None, None);
        for clip in &self.playlist_clips {
            let ClipKind::Automation {
                target: AutoTarget::Tempo,
                points,
            } = &clip.kind
            else {
                continue;
            };
            let muted = clip.muted
                || self
                    .playlist_tracks
                    .get(clip.track_index)
                    .is_some_and(|t| t.muted || (any_solo && !t.solo));
            if muted {
                continue;
            }
            let (min, max) = AutoTarget::Tempo.range();
            let local = (step - clip.start_step).clamp(0.0, clip.length_steps) + clip.offset_steps;
            let Some(value) = automation_value_with_curve(points, local, clip.automation_curve)
            else {
                continue;
            };
            let entry = (clip.start_step, min + value.clamp(0.0, 1.0) * (max - min));
            if clip.start_step <= step && current.is_none_or(|c| clip.start_step >= c.0) {
                current = Some(entry);
            }
            if first.is_none_or(|f| clip.start_step < f.0) {
                first = Some(entry);
            }
        }
        current.or(first).map(|c| c.1)
    }

    pub fn song_length_steps(&self) -> f32 {
        let max_end = self
            .playlist_clips
            .iter()
            .map(|c| c.start_step + c.length_steps)
            .fold(self.steps_per_bar() * 4.0, f32::max);
        (max_end / self.steps_per_bar()).ceil() * self.steps_per_bar()
    }

    /// Pistas del Mezclador que se dibujan (Maestro incluido): las visibles y todas hasta la última en uso
    pub fn mixer_shown(&self) -> usize {
        let used = |idx: usize, t: &MixerTrack| {
            t.name != format!("Inserción {idx}")
                || t.color != NEUTRAL_TRACK
                || !t.effects.is_empty()
                || !t.sends.is_empty()
                || t.volume != 1.0
                || t.pan != 0.0
                || t.muted
                || t.solo
                || !t.route_to_master
                || t.output_pair.is_some()
                || t.record_input.is_some()
                || t.input_monitor
                || t.frozen.is_some()
                || t.sidechain.is_some()
                || self.channels.iter().any(|c| c.mixer_track == idx)
        };
        let last = self
            .mixer_tracks
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(i, t)| used(*i, t))
            .map(|(i, _)| i)
            .max()
            .unwrap_or(0);
        (self.mixer_visible + 1)
            .max(last + 1)
            .max(self.selected_mixer_track + 1)
            .min(self.mixer_tracks.len())
    }

    pub fn default_mixer_tracks() -> Vec<MixerTrack> {
        let colors = [
            [255, 140, 40],
            [225, 110, 75],
            [78, 168, 222],
            [110, 210, 140],
            [235, 165, 65],
            [185, 125, 230],
            [75, 200, 195],
            [225, 95, 145],
            [160, 195, 90],
        ];
        (0..MIXER_TRACKS)
            .map(|i| MixerTrack {
                eq_bands: default_insert_eq(),
                index: i,
                name: if i == 0 {
                    "Maestro".into()
                } else {
                    format!("Inserción {}", i)
                },
                color: if i == 0 { colors[0] } else { NEUTRAL_TRACK },
                volume: 1.0,
                pan: 0.0,
                stereo_width: 1.0,
                invert_phase: false,
                muted: false,
                solo: false,
                effects: Vec::new(),
                sends: Vec::new(),
                route_to_master: true,
                output_pair: None,
                frozen: None,
                delay_ms: 0.0,
                record_input: None,
                record_stereo: false,
                input_monitor: false,
                sidechain: None,
            })
            .collect()
    }

    pub fn default_playlist_tracks() -> Vec<PlaylistTrack> {
        let colors = [
            [225, 110, 75],
            [78, 168, 222],
            [110, 210, 140],
            [235, 165, 65],
            [185, 125, 230],
            [75, 200, 195],
            [225, 95, 145],
            [160, 195, 90],
        ];
        (0..PLAYLIST_TRACKS)
            .map(|i| PlaylistTrack {
                index: i,
                name: format!("Pista {}", i + 1),
                color: colors[i % colors.len()],
                muted: false,
                solo: false,
                grouped: false,
                collapsed: false,
                record_armed: false,
                mixer_track: None,
            })
            .collect()
    }

    /// Manda un canal a una inserción; si esta sigue con su nombre de fábrica, toma el del canal
    pub fn route_channel(&mut self, channel_index: usize, insert: usize) {
        let insert = insert.min(MIXER_TRACKS - 1);
        let Some(channel) = self.channels.get_mut(channel_index) else {
            return;
        };
        channel.mixer_track = insert;
        let name = channel.name.clone();
        self.name_free_insert(insert, &name);
    }

    /// Si cambias el nombre de lo que mandaste a una inserción y esta aún se llama como antes, la renombra también
    pub fn follow_rename(&mut self, insert: Option<usize>, old: &str, new: &str) {
        let Some(insert) = insert.filter(|i| *i > 0) else {
            return;
        };
        let factory = format!("Inserción {insert}");
        if let Some(track) = self.mixer_tracks.get_mut(insert) {
            // con el nombre vacío (mientras se reescribe) la inserción vuelve a su nombre de fábrica sin perder el enlace
            let linked = track.name == old || (old.trim().is_empty() && track.name == factory);
            if linked {
                track.name = if new.trim().is_empty() { factory } else { new.to_string() };
            }
        }
    }

    /// Una inserción con nombre de fábrica («Inserción N») pasa a llamarse como lo que se le manda
    pub fn name_free_insert(&mut self, insert: usize, name: &str) {
        if insert == 0 {
            return;
        }
        if let Some(track) = self.mixer_tracks.get_mut(insert) {
            if track.name == format!("Inserción {insert}") && !name.trim().is_empty() {
                track.name = name.to_string();
            }
        }
    }

    pub fn add_channel_drum(&mut self, drum: DrumType) -> String {
        let num = self.channels.len() + 1;
        let id = format!("ch_{}_{}", num, self.alloc_id());
        let ch = Channel {
            id: id.clone(),
            name: drum.label().to_string(),
            color: drum.default_color(),
            volume: 0.85,
            pan: 0.0,
            muted: false,
            solo: false,
            // los canales nuevos van al Maestro: las inserciones quedan libres hasta que se les mande algo
            mixer_track: 0,
            instrument: ChannelInstrument::Drum(DrumParams::default_for(drum)),
        };
        self.channels.push(ch);
        for pat in &mut self.patterns {
            pat.channels
                .insert(id.clone(), PatternChannelData::new(pat.length_steps));
        }
        self.selected_channel_id = id.clone();
        id
    }

    pub fn add_channel_synth(&mut self, preset: &str) -> String {
        let num = self.channels.len() + 1;
        let id = format!("ch_{}_{}", num, self.alloc_id());
        let palette = [
            [185, 125, 230],
            [75, 200, 195],
            [78, 168, 222],
            [240, 190, 75],
            [225, 95, 145],
        ];
        let color = palette[num % palette.len()];
        let ch = Channel {
            id: id.clone(),
            name: preset.to_string(),
            color,
            volume: 0.75,
            pan: 0.0,
            muted: false,
            solo: false,
            // los canales nuevos van al Maestro: las inserciones quedan libres hasta que se les mande algo
            mixer_track: 0,
            instrument: ChannelInstrument::Synth(SynthParams::preset(preset)),
        };
        self.channels.push(ch);
        for pat in &mut self.patterns {
            pat.channels
                .insert(id.clone(), PatternChannelData::new(pat.length_steps));
        }
        self.selected_channel_id = id.clone();
        id
    }

    pub fn add_channel_sampler(&mut self, sample_id: String, sample: Arc<SampleBuffer>) -> String {
        let num = self.channels.len() + 1;
        let id = format!("ch_{}_{}", num, self.alloc_id());
        let name = sample.name.clone();
        self.samples.insert(sample_id.clone(), sample);
        let ch = Channel {
            id: id.clone(),
            name: name.clone(),
            color: [245, 155, 65],
            volume: 0.85,
            pan: 0.0,
            muted: false,
            solo: false,
            // los canales nuevos van al Maestro: las inserciones quedan libres hasta que se les mande algo
            mixer_track: 0,
            instrument: ChannelInstrument::Sampler(SamplerParams {
                sample_id,
                sample_name: name.clone(),
                pitch: 0.0,
                attack: 0.002,
                release: 0.08,
                filter_cutoff: 18000.0,
                slices: 0,
                slice_points: Vec::new(),
            }),
        };
        self.channels.push(ch);
        for pat in &mut self.patterns {
            pat.channels
                .insert(id.clone(), PatternChannelData::new(pat.length_steps));
        }
        self.selected_channel_id = id.clone();
        id
    }

    pub fn add_channel_fm(&mut self, preset: &str) -> String {
        // mismo alta que un 3xOsc (mixer libre, patrones...) y luego se cambia el instrumento
        let id = self.add_channel_synth(SynthParams::PRESETS[0]);
        let params = crate::fm::FmParams::preset(preset);
        let name = params.preset_name.clone();
        if let Some(channel) = self.channels.iter_mut().find(|c| c.id == id) {
            let old = std::mem::replace(&mut channel.name, name.clone());
            channel.instrument = ChannelInstrument::Fm(params);
            let mixer = channel.mixer_track;
            if let Some(track) = self.mixer_tracks.get_mut(mixer).filter(|t| t.name == old) {
                track.name = name;
            }
        }
        id
    }

    pub fn add_channel_clap(&mut self, plugin: PluginRef) -> String {
        let id = self.add_channel_fm(crate::fm::FmParams::PRESETS[0]);
        let name = plugin.name.clone();
        if let Some(channel) = self.channels.iter_mut().find(|c| c.id == id) {
            let old = std::mem::replace(&mut channel.name, name.clone());
            channel.instrument = ChannelInstrument::Clap(plugin);
            let mixer = channel.mixer_track;
            if let Some(track) = self.mixer_tracks.get_mut(mixer).filter(|t| t.name == old) {
                track.name = name;
            }
        }
        id
    }

    pub fn add_pattern(&mut self) -> String {
        let idx = self.patterns.len() + 1;
        let id = format!("pat_{}_{}", idx, self.alloc_id());
        let colors = [
            [255, 140, 40],
            [78, 168, 222],
            [110, 210, 140],
            [185, 125, 230],
            [235, 165, 65],
        ];
        let mut channels = HashMap::new();
        for ch in &self.channels {
            channels.insert(ch.id.clone(), PatternChannelData::new(16));
        }
        let length = self.steps_per_bar() as usize;
        for data in channels.values_mut() {
            data.ensure_len(length);
        }
        self.patterns.push(Pattern {
            id: id.clone(),
            name: self.next_pattern_name(),
            color: colors[(idx - 1) % colors.len()],
            length_steps: length,
            channels,
        });
        self.active_pattern_id = id.clone();
        id
    }

    /// «Patrón N» con N una unidad por encima del mayor que ya exista (así no se repite al borrar patrones)
    fn next_pattern_name(&self) -> String {
        let highest = self
            .patterns
            .iter()
            .filter_map(|p| p.name.strip_prefix("Patrón ")?.trim().parse::<usize>().ok())
            .max()
            .unwrap_or(0);
        format!("Patrón {}", highest.max(self.patterns.len()) + 1)
    }

    /// Borra un patrón y los clips de la Playlist que lo usan; el último que queda no se puede borrar
    pub fn delete_pattern(&mut self, id: &str) -> bool {
        if self.patterns.len() <= 1 || !self.patterns.iter().any(|p| p.id == id) {
            return false;
        }
        self.patterns.retain(|p| p.id != id);
        self.playlist_clips.retain(|c| c.pattern_id != id);
        if self.active_pattern_id == id {
            if let Some(first) = self.patterns.first() {
                self.active_pattern_id = first.id.clone();
            }
        }
        true
    }

    /// Deja un patrón sin notas, pasos ni curvas de expresión (conserva nombre, color y longitud)
    pub fn clear_pattern(&mut self, id: &str) {
        if let Some(pattern) = self.patterns.iter_mut().find(|p| p.id == id) {
            let length = pattern.length_steps;
            for data in pattern.channels.values_mut() {
                *data = PatternChannelData::new(length);
            }
        }
    }

    pub fn clone_active_pattern(&mut self) -> Option<String> {
        let id = self.active_pattern_id.clone();
        self.clone_pattern(&id)
    }

    pub fn clone_pattern(&mut self, source: &str) -> Option<String> {
        let orig = self.patterns.iter().find(|p| p.id == source)?.clone();
        let idx = self.patterns.len() + 1;
        let id = format!("pat_{}_{}", idx, self.alloc_id());
        let colors = [
            [255, 140, 40],
            [78, 168, 222],
            [110, 210, 140],
            [185, 125, 230],
            [235, 165, 65],
        ];
        let mut cloned = orig;
        cloned.id = id.clone();
        cloned.name = format!("{} (Copia)", cloned.name);
        cloned.color = colors[(idx - 1) % colors.len()];
        self.patterns.push(cloned);
        self.active_pattern_id = id.clone();
        Some(id)
    }

    pub fn delete_active_pattern(&mut self) -> bool {
        let id = self.active_pattern_id.clone();
        self.delete_pattern(&id)
    }

    pub fn preset_project(preset: &str) -> Self {
        match preset {
            "Empty" | "Vacío" => Self::new_empty(),
            "Synthwave 118" => Self::new_synthwave(),
            "House 126" => Self::new_house(),
            "Grabar voz" => Self::new_voice(),
            _ => Self::new_trap_demo(),
        }
    }

    /// Plantilla para grabar una voz: inserto «Voz» armado (entrada 1, mono) con EQ, compresor y
    /// un toque de reverb; la primera pista de la Playlist recibe las grabaciones.
    /// Escuchar la entrada empieza apagado: sin auriculares el altavoz se cuela en el micro.
    pub fn new_voice() -> Self {
        let mut p = Self::new_empty();
        p.name = "Grabar voz".into();
        p.bpm = 100.0;
        p.loop_mode = LoopMode::Song;
        p.channels.clear();
        p.patterns[0].channels.clear();
        p.selected_channel_id = String::new();
        p.selected_mixer_track = 1;
        for i in 2..=4 {
            p.mixer_tracks[i].name = format!("Inserción {i}");
        }
        let ids = [p.alloc_id(), p.alloc_id(), p.alloc_id()];
        let mut reverb = MixerEffect::new(ids[2], EffectType::Reverb);
        reverb.mix = 0.15;
        if let Some(m) = p.mixer_tracks.get_mut(1) {
            m.name = "Voz".into();
            m.record_input = Some(0);
            m.record_stereo = false;
            m.effects.push(MixerEffect::new(ids[0], EffectType::ParamEq));
            m.effects.push(MixerEffect::new(ids[1], EffectType::Compressor));
            m.effects.push(reverb);
        }
        if let Some(t) = p.playlist_tracks.first_mut() {
            t.name = "Voz".into();
            t.record_armed = true;
        }
        p
    }

    pub fn new_empty() -> Self {
        let mut proj = Self {
            name: "Sin título".into(),
            metadata: Default::default(),
            bpm: 130.0,
            beats_per_bar: 4,
            swing: 0.0,
            master_volume: 0.9,
            master_pitch: 0.0,
            metronome_enabled: false,
            loop_mode: LoopMode::Pattern,
            song_loop_start: None,
            song_loop_end: None,
            active_pattern_id: "pat_1".into(),
            selected_channel_id: String::new(),
            selected_mixer_track: 0,
            mixer_visible: 16,
            next_id: 100,
            channels: Vec::new(),
            patterns: vec![Pattern {
                id: "pat_1".into(),
                name: "Patrón 1".into(),
                color: [255, 140, 40],
                length_steps: 16,
                channels: HashMap::new(),
            }],
            playlist_tracks: Self::default_playlist_tracks(),
            playlist_clips: Vec::new(),
            markers: Vec::new(),
            mixer_tracks: Self::default_mixer_tracks(),
            midi_bindings: Vec::new(),
            samples: HashMap::new(),
            flp_source: None,
        };
        let k = proj.add_channel_drum(DrumType::KickPunch);
        proj.add_channel_drum(DrumType::Clap);
        proj.add_channel_drum(DrumType::HatClosed);
        proj.add_channel_drum(DrumType::SnareTrap);
        proj.selected_channel_id = k;
        proj
    }

    pub fn new_trap_demo() -> Self {
        let mut proj = Self {
            name: "Trap Demo 140".into(),
            metadata: Default::default(),
            bpm: 140.0,
            beats_per_bar: 4,
            swing: 0.08,
            master_volume: 0.92,
            master_pitch: 0.0,
            metronome_enabled: false,
            loop_mode: LoopMode::Pattern,
            song_loop_start: None,
            song_loop_end: None,
            active_pattern_id: "pat_1".into(),
            selected_channel_id: String::new(),
            selected_mixer_track: 0,
            mixer_visible: 16,
            next_id: 100,
            channels: Vec::new(),
            patterns: vec![
                Pattern {
                    id: "pat_1".into(),
                    name: "Batería Base".into(),
                    color: [255, 140, 40],
                    length_steps: 16,
                    channels: HashMap::new(),
                },
                Pattern {
                    id: "pat_2".into(),
                    name: "808 y Campana".into(),
                    color: [78, 168, 222],
                    length_steps: 32,
                    channels: HashMap::new(),
                },
                Pattern {
                    id: "pat_3".into(),
                    name: "Base Completa".into(),
                    color: [110, 210, 140],
                    length_steps: 32,
                    channels: HashMap::new(),
                },
            ],
            playlist_tracks: Self::default_playlist_tracks(),
            playlist_clips: Vec::new(),
            markers: Vec::new(),
            mixer_tracks: Self::default_mixer_tracks(),
            midi_bindings: Vec::new(),
            samples: HashMap::new(),
            flp_source: None,
        };

        let kick = proj.add_channel_drum(DrumType::KickPunch);
        let snare = proj.add_channel_drum(DrumType::SnareTrap);
        let clap = proj.add_channel_drum(DrumType::Clap);
        let hat = proj.add_channel_drum(DrumType::HatClosed);
        let ohat = proj.add_channel_drum(DrumType::HatOpen);
        let sub = proj.add_channel_synth("3xOsc Sub");
        let bell = proj.add_channel_synth("Pluck Bell");

        // Add subtle reverb & delay on Bell mixer track (insert 7) and limiter on Master
        let id1 = proj.alloc_id();
        let id2 = proj.alloc_id();
        if let Some(m) = proj.mixer_tracks.get_mut(7) {
            m.effects.push(MixerEffect::new(id1, EffectType::Delay));
            m.effects.push(MixerEffect::new(id2, EffectType::Reverb));
        }
        let id_comp = proj.alloc_id();
        if let Some(master) = proj.mixer_tracks.get_mut(0) {
            master
                .effects
                .push(MixerEffect::new(id_comp, EffectType::Compressor));
        }

        // Pattern 1: punchy trap beat + bell riff
        let set_steps = |pat: &mut Pattern, ch_id: &str, idxs: &[usize], vel: f32| {
            if let Some(d) = pat.channels.get_mut(ch_id) {
                for &i in idxs {
                    if i < d.steps.len() {
                        d.steps[i].active = true;
                        d.steps[i].velocity = vel;
                    }
                }
            }
        };

        if let Some(p1) = proj.patterns.iter_mut().find(|p| p.id == "pat_1") {
            set_steps(p1, &kick, &[0, 6, 10], 0.95);
            set_steps(p1, &snare, &[4, 12], 0.9);
            set_steps(p1, &clap, &[4, 12], 0.8);
            set_steps(p1, &hat, &[0, 2, 4, 6, 7, 8, 10, 11, 12, 14, 15], 0.72);
            set_steps(p1, &ohat, &[14], 0.6);
        }

        // Pattern 2: 808 + Bell Piano Roll (32 steps = 2 bars)
        let bell_notes = vec![
            (0.0, 2.0, 69, 0.82),  // A4
            (2.0, 2.0, 72, 0.78),  // C5
            (4.0, 2.0, 76, 0.85),  // E5
            (6.0, 2.0, 74, 0.75),  // D5
            (8.0, 2.0, 69, 0.82),  // A4
            (10.0, 2.0, 72, 0.76), // C5
            (12.0, 4.0, 71, 0.85), // B4
            (16.0, 2.0, 69, 0.84), // A4
            (18.0, 2.0, 72, 0.78), // C5
            (20.0, 2.0, 79, 0.88), // G5
            (22.0, 2.0, 76, 0.80), // E5
            (24.0, 3.0, 74, 0.82), // D5
            (27.0, 1.0, 72, 0.72), // C5
            (28.0, 4.0, 71, 0.84), // B4
        ];
        let sub_notes = vec![
            (0.0, 5.0, 45, 0.95),  // A2
            (6.0, 4.0, 45, 0.88),  // A2
            (10.0, 5.0, 43, 0.90), // G2
            (16.0, 5.0, 41, 0.94), // F2
            (22.0, 4.0, 41, 0.85), // F2
            (26.0, 6.0, 40, 0.92), // E2
        ];

        let mut next = proj.next_id;
        let mut build_notes = |list: &[(f32, f32, i32, f32)]| -> Vec<NoteEvent> {
            list.iter()
                .map(|&(start, dur, pitch, vel)| {
                    next += 1;
                    NoteEvent {
                        id: next,
                        pitch,
                        start_step: start,
                        duration_steps: dur,
                        velocity: vel,
                        pan: 0.0,
                        slide: false,
                    }
                })
                .collect()
        };

        let p2_bell = build_notes(&bell_notes);
        let p2_sub = build_notes(&sub_notes);
        let p1_bell = build_notes(&bell_notes[..7]);
        let p1_sub = build_notes(&sub_notes[..3]);

        if let Some(p1) = proj.patterns.iter_mut().find(|p| p.id == "pat_1") {
            if let Some(d) = p1.channels.get_mut(&bell) {
                d.notes = p1_bell;
            }
            if let Some(d) = p1.channels.get_mut(&sub) {
                d.notes = p1_sub;
            }
        }
        if let Some(p2) = proj.patterns.iter_mut().find(|p| p.id == "pat_2") {
            if let Some(d) = p2.channels.get_mut(&bell) {
                d.notes = p2_bell.clone();
            }
            if let Some(d) = p2.channels.get_mut(&sub) {
                d.notes = p2_sub.clone();
            }
        }
        if let Some(p3) = proj.patterns.iter_mut().find(|p| p.id == "pat_3") {
            set_steps(p3, &kick, &[0, 6, 10, 16, 22, 26, 29], 0.95);
            set_steps(p3, &snare, &[4, 12, 20, 28], 0.9);
            set_steps(p3, &clap, &[4, 12, 20, 28], 0.82);
            set_steps(
                p3,
                &hat,
                &[
                    0, 2, 4, 6, 7, 8, 10, 11, 12, 14, 15, 16, 18, 20, 22, 23, 24, 25, 26, 27, 28,
                    30, 31,
                ],
                0.72,
            );
            set_steps(p3, &ohat, &[14, 30], 0.62);
            if let Some(d) = p3.channels.get_mut(&bell) {
                d.notes = p2_bell;
            }
            if let Some(d) = p3.channels.get_mut(&sub) {
                d.notes = p2_sub;
            }
        }

        // Playlist arrangement
        let clips = vec![
            ("pat_2", 0, 0.0, 32.0),
            ("pat_1", 1, 16.0, 16.0),
            ("pat_3", 2, 32.0, 32.0),
            ("pat_3", 2, 64.0, 32.0),
        ];
        for (pat_id, tr, start, len) in clips {
            next += 1;
            proj.playlist_clips.push(PlaylistClip {
                id: next,
                pattern_id: pat_id.into(),
                track_index: tr,
                start_step: start,
                length_steps: len,
                kind: ClipKind::Pattern,
                offset_steps: 0.0,
                muted: false,
                fade_in: 0.0,
                fade_out: 0.0,
                gain_db: 0.0,
                take_group: 0,
                automation_curve: crate::model::AutomationCurve::Linear,
            });
        }
        proj.next_id = next + 10;
        proj.selected_channel_id = kick;
        proj
    }

    pub fn new_synthwave() -> Self {
        let mut proj = Self {
            name: "Synthwave 118".into(),
            metadata: Default::default(),
            bpm: 118.0,
            beats_per_bar: 4,
            swing: 0.0,
            master_volume: 0.9,
            master_pitch: 0.0,
            metronome_enabled: false,
            loop_mode: LoopMode::Pattern,
            song_loop_start: None,
            song_loop_end: None,
            active_pattern_id: "pat_1".into(),
            selected_channel_id: String::new(),
            selected_mixer_track: 0,
            mixer_visible: 16,
            next_id: 100,
            channels: Vec::new(),
            patterns: vec![Pattern {
                id: "pat_1".into(),
                name: "Ritmo Neón".into(),
                color: [225, 95, 145],
                length_steps: 16,
                channels: HashMap::new(),
            }],
            playlist_tracks: Self::default_playlist_tracks(),
            playlist_clips: Vec::new(),
            markers: Vec::new(),
            mixer_tracks: Self::default_mixer_tracks(),
            midi_bindings: Vec::new(),
            samples: HashMap::new(),
            flp_source: None,
        };
        let kick = proj.add_channel_drum(DrumType::KickPunch);
        let snare = proj.add_channel_drum(DrumType::SnareAcoustic);
        let hat = proj.add_channel_drum(DrumType::HatClosed);
        let bass = proj.add_channel_synth("Acid 303");
        let pad = proj.add_channel_synth("Warm Pad");
        let lead = proj.add_channel_synth("Supersaw Lead");

        let id_rev = proj.alloc_id();
        if let Some(m) = proj.mixer_tracks.get_mut(2) {
            m.effects.push(MixerEffect::new(id_rev, EffectType::Reverb));
        }
        let id_del = proj.alloc_id();
        if let Some(m) = proj.mixer_tracks.get_mut(6) {
            m.effects.push(MixerEffect::new(id_del, EffectType::Delay));
        }

        let mut next = proj.next_id;
        if let Some(p) = proj.patterns.get_mut(0) {
            for i in [0, 4, 8, 12] {
                p.channels.get_mut(&kick).unwrap().steps[i].active = true;
            }
            for i in [4, 12] {
                p.channels.get_mut(&snare).unwrap().steps[i].active = true;
            }
            for i in (0..16).step_by(2) {
                p.channels.get_mut(&hat).unwrap().steps[i].active = true;
            }
            // Driving 16th-note synthwave bassline
            let bass_pitches = [
                45, 45, 57, 45, 45, 45, 57, 45, 41, 41, 53, 41, 43, 43, 55, 43,
            ];
            for (i, &pitch) in bass_pitches.iter().enumerate() {
                next += 1;
                p.channels.get_mut(&bass).unwrap().notes.push(NoteEvent {
                    id: next,
                    pitch,
                    start_step: i as f32,
                    duration_steps: 0.85,
                    velocity: if i % 2 == 0 { 0.88 } else { 0.65 },
                    pan: 0.0,
                    slide: false,
                });
            }
            for &pitch in &[60, 64, 69] {
                next += 1;
                p.channels.get_mut(&pad).unwrap().notes.push(NoteEvent {
                    id: next,
                    pitch,
                    start_step: 0.0,
                    duration_steps: 16.0,
                    velocity: 0.62,
                    pan: 0.0,
                    slide: false,
                });
            }
            for &(s, d, pitch) in &[
                (0.0, 3.0, 76),
                (3.0, 3.0, 74),
                (6.0, 2.0, 72),
                (8.0, 4.0, 71),
                (12.0, 4.0, 72),
            ] {
                next += 1;
                p.channels.get_mut(&lead).unwrap().notes.push(NoteEvent {
                    id: next,
                    pitch,
                    start_step: s,
                    duration_steps: d,
                    velocity: 0.78,
                    pan: 0.0,
                    slide: false,
                });
            }
        }
        next += 1;
        proj.playlist_clips.push(PlaylistClip {
            id: next,
            pattern_id: "pat_1".into(),
            track_index: 0,
            start_step: 0.0,
            length_steps: 16.0,
            kind: ClipKind::Pattern,
            offset_steps: 0.0,
            muted: false,
            fade_in: 0.0,
            fade_out: 0.0,
            gain_db: 0.0,
            take_group: 0,
            automation_curve: crate::model::AutomationCurve::Linear,
        });
        next += 1;
        proj.playlist_clips.push(PlaylistClip {
            id: next,
            pattern_id: "pat_1".into(),
            track_index: 0,
            start_step: 16.0,
            length_steps: 16.0,
            kind: ClipKind::Pattern,
            offset_steps: 0.0,
            muted: false,
            fade_in: 0.0,
            fade_out: 0.0,
            gain_db: 0.0,
            take_group: 0,
            automation_curve: crate::model::AutomationCurve::Linear,
        });
        proj.next_id = next + 10;
        proj.selected_channel_id = kick;
        proj
    }

    pub fn new_house() -> Self {
        let mut proj = Self {
            name: "House 126".into(),
            metadata: Default::default(),
            bpm: 126.0,
            beats_per_bar: 4,
            swing: 0.12,
            master_volume: 0.9,
            master_pitch: 0.0,
            metronome_enabled: false,
            loop_mode: LoopMode::Pattern,
            song_loop_start: None,
            song_loop_end: None,
            active_pattern_id: "pat_1".into(),
            selected_channel_id: String::new(),
            selected_mixer_track: 0,
            mixer_visible: 16,
            next_id: 100,
            channels: Vec::new(),
            patterns: vec![Pattern {
                id: "pat_1".into(),
                name: "Base House".into(),
                color: [75, 200, 195],
                length_steps: 16,
                channels: HashMap::new(),
            }],
            playlist_tracks: Self::default_playlist_tracks(),
            playlist_clips: Vec::new(),
            markers: Vec::new(),
            mixer_tracks: Self::default_mixer_tracks(),
            midi_bindings: Vec::new(),
            samples: HashMap::new(),
            flp_source: None,
        };
        let kick = proj.add_channel_drum(DrumType::KickPunch);
        let clap = proj.add_channel_drum(DrumType::Clap);
        let ohat = proj.add_channel_drum(DrumType::HatOpen);
        let chat = proj.add_channel_drum(DrumType::HatClosed);
        let keys = proj.add_channel_synth("Electric Keys");
        let sub = proj.add_channel_synth("3xOsc Sub");

        let id_rev = proj.alloc_id();
        if let Some(m) = proj.mixer_tracks.get_mut(5) {
            m.effects.push(MixerEffect::new(id_rev, EffectType::Reverb));
        }

        let mut next = proj.next_id;
        if let Some(p) = proj.patterns.get_mut(0) {
            for i in [0, 4, 8, 12] {
                p.channels.get_mut(&kick).unwrap().steps[i].active = true;
            }
            for i in [4, 12] {
                p.channels.get_mut(&clap).unwrap().steps[i].active = true;
            }
            for i in [2, 6, 10, 14] {
                p.channels.get_mut(&ohat).unwrap().steps[i].active = true;
            }
            for i in [3, 7, 11, 15] {
                let st = &mut p.channels.get_mut(&chat).unwrap().steps[i];
                st.active = true;
                st.velocity = 0.55;
            }
            // House chord stabs
            for &(start, dur) in &[(0.0, 2.0), (3.0, 1.5), (6.0, 2.0), (10.0, 2.0), (14.0, 1.5)] {
                for &pitch in &[60, 63, 67, 70] {
                    next += 1;
                    p.channels.get_mut(&keys).unwrap().notes.push(NoteEvent {
                        id: next,
                        pitch,
                        start_step: start,
                        duration_steps: dur,
                        velocity: 0.72,
                        pan: 0.0,
                        slide: false,
                    });
                }
            }
            for &(start, dur, pitch) in &[
                (0.0, 2.5, 48),
                (3.0, 2.5, 48),
                (6.0, 2.0, 51),
                (8.0, 2.0, 43),
                (10.0, 3.0, 46),
            ] {
                next += 1;
                p.channels.get_mut(&sub).unwrap().notes.push(NoteEvent {
                    id: next,
                    pitch,
                    start_step: start,
                    duration_steps: dur,
                    velocity: 0.9,
                    pan: 0.0,
                    slide: false,
                });
            }
        }
        next += 1;
        proj.playlist_clips.push(PlaylistClip {
            id: next,
            pattern_id: "pat_1".into(),
            track_index: 0,
            start_step: 0.0,
            length_steps: 16.0,
            kind: ClipKind::Pattern,
            offset_steps: 0.0,
            muted: false,
            fade_in: 0.0,
            fade_out: 0.0,
            gain_db: 0.0,
            take_group: 0,
            automation_curve: crate::model::AutomationCurve::Linear,
        });
        proj.next_id = next + 10;
        proj.selected_channel_id = kick;
        proj
    }
}

pub fn midi_to_freq(midi: f32) -> f32 {
    440.0 * 2.0f32.powf((midi - 69.0) / 12.0)
}

pub fn midi_note_name(midi: i32) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let idx = ((midi % 12) + 12) % 12;
    let octave = midi.div_euclid(12) - 1;
    format!("{}{}", NAMES[idx as usize], octave)
}

pub fn is_black_key(midi: i32) -> bool {
    matches!(((midi % 12) + 12) % 12, 1 | 3 | 6 | 8 | 10)
}

//! Parámetros continuos de los instrumentos internos, compartidos por automatización y MIDI.
use crate::model::{ChannelInstrument, ProjectState};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Parameter {
    SynthAttack,
    SynthDecay,
    SynthSustain,
    SynthRelease,
    SynthCutoff,
    SynthResonance,
    SynthFilterEnv,
    SynthLfoRate,
    SynthLfoAmount,
    DrumPitch,
    DrumDecay,
    DrumTone,
    DrumPunch,
    SamplePitch,
    SampleAttack,
    SampleRelease,
    SampleCutoff,
    FmFeedback,
    OscLevel(u8),
    FmLevel(u8),
    FmAttack(u8),
    FmDecay(u8),
    FmSustain(u8),
    FmRelease(u8),
}
impl Parameter {
    pub fn range(self) -> (f32, f32) {
        match self {
            Self::SynthAttack => (0.001, 1.2),
            Self::SynthDecay => (0.01, 1.5),
            Self::SynthSustain => (0.0, 1.0),
            Self::SynthRelease => (0.01, 2.0),
            Self::SynthCutoff => (80.0, 16000.0),
            Self::SynthResonance => (0.05, 0.92),
            Self::SynthFilterEnv => (-4000.0, 7000.0),
            Self::SynthLfoRate => (0.1, 16.0),
            Self::SynthLfoAmount => (0.0, 1.0),
            Self::DrumPitch => (-12.0, 12.0),
            Self::DrumDecay => (0.2, 2.5),
            Self::DrumTone => (0.05, 1.0),
            Self::DrumPunch => (0.0, 1.0),
            Self::SamplePitch => (-24.0, 24.0),
            Self::SampleAttack => (0.001, 0.5),
            Self::SampleRelease => (0.01, 1.5),
            Self::SampleCutoff => (200.0, 18000.0),
            Self::FmFeedback => (0.0, 1.0),
            Self::OscLevel(_) => (0.0, 1.0),
            Self::FmLevel(_) => (0.0, 1.0),
            Self::FmAttack(_) => (0.001, 2.0),
            Self::FmDecay(_) => (0.005, 4.0),
            Self::FmSustain(_) => (0.0, 1.0),
            Self::FmRelease(_) => (0.005, 4.0),
        }
    }
    pub fn label(self) -> String {
        match self {
            Self::SynthAttack => "Ataque".into(),
            Self::SynthDecay => "Caída".into(),
            Self::SynthSustain => "Sostén".into(),
            Self::SynthRelease => "Relajación".into(),
            Self::SynthCutoff => "Corte del filtro".into(),
            Self::SynthResonance => "Resonancia".into(),
            Self::SynthFilterEnv => "Envolvente del filtro".into(),
            Self::SynthLfoRate => "Velocidad LFO".into(),
            Self::SynthLfoAmount => "Intensidad LFO".into(),
            Self::DrumPitch => "Tono de batería".into(),
            Self::DrumDecay => "Caída de batería".into(),
            Self::DrumTone => "Brillo de batería".into(),
            Self::DrumPunch => "Pegada".into(),
            Self::SamplePitch => "Tono de muestra".into(),
            Self::SampleAttack => "Ataque de muestra".into(),
            Self::SampleRelease => "Relajación de muestra".into(),
            Self::SampleCutoff => "Filtro de muestra".into(),
            Self::FmFeedback => "Realimentación FM".into(),
            Self::OscLevel(i) => format!("Mezcla OSC {}", i as u16 + 1),
            Self::FmLevel(i) => format!("OP {} - Nivel", i as u16 + 1),
            Self::FmAttack(i) => format!("OP {} - Ataque", i as u16 + 1),
            Self::FmDecay(i) => format!("OP {} - Caída", i as u16 + 1),
            Self::FmSustain(i) => format!("OP {} - Sostén", i as u16 + 1),
            Self::FmRelease(i) => format!("OP {} - Relajación", i as u16 + 1),
        }
    }
}
impl ProjectState {
    pub(crate) fn native_parameter(
        &mut self,
        channel_id: &str,
        parameter: Parameter,
    ) -> Option<&mut f32> {
        let instrument = &mut self
            .channels
            .iter_mut()
            .find(|c| c.id == channel_id)?
            .instrument;
        match (instrument, parameter) {
            (ChannelInstrument::Synth(p), Parameter::SynthAttack) => Some(&mut p.attack),
            (ChannelInstrument::Synth(p), Parameter::SynthDecay) => Some(&mut p.decay),
            (ChannelInstrument::Synth(p), Parameter::SynthSustain) => Some(&mut p.sustain),
            (ChannelInstrument::Synth(p), Parameter::SynthRelease) => Some(&mut p.release),
            (ChannelInstrument::Synth(p), Parameter::SynthCutoff) => Some(&mut p.filter_cutoff),
            (ChannelInstrument::Synth(p), Parameter::SynthResonance) => {
                Some(&mut p.filter_resonance)
            }
            (ChannelInstrument::Synth(p), Parameter::SynthFilterEnv) => {
                Some(&mut p.filter_env_amount)
            }
            (ChannelInstrument::Synth(p), Parameter::SynthLfoRate) => Some(&mut p.lfo_rate),
            (ChannelInstrument::Synth(p), Parameter::SynthLfoAmount) => Some(&mut p.lfo_amount),
            (ChannelInstrument::Drum(p), Parameter::DrumPitch) => Some(&mut p.pitch),
            (ChannelInstrument::Drum(p), Parameter::DrumDecay) => Some(&mut p.decay),
            (ChannelInstrument::Drum(p), Parameter::DrumTone) => Some(&mut p.tone),
            (ChannelInstrument::Drum(p), Parameter::DrumPunch) => Some(&mut p.punch),
            (ChannelInstrument::Sampler(p), Parameter::SamplePitch) => Some(&mut p.pitch),
            (ChannelInstrument::Sampler(p), Parameter::SampleAttack) => Some(&mut p.attack),
            (ChannelInstrument::Sampler(p), Parameter::SampleRelease) => Some(&mut p.release),
            (ChannelInstrument::Sampler(p), Parameter::SampleCutoff) => Some(&mut p.filter_cutoff),
            (ChannelInstrument::Fm(p), Parameter::FmFeedback) => Some(&mut p.feedback),
            (ChannelInstrument::Synth(p), Parameter::OscLevel(i)) => match i {
                0 => Some(&mut p.osc1_level),
                1 => Some(&mut p.osc2_level),
                2 => Some(&mut p.osc3_level),
                _ => None,
            },
            (ChannelInstrument::Fm(p), Parameter::FmLevel(i)) => {
                p.operators.get_mut(i as usize).map(|p| &mut p.level)
            }
            (ChannelInstrument::Fm(p), Parameter::FmAttack(i)) => {
                p.operators.get_mut(i as usize).map(|p| &mut p.attack)
            }
            (ChannelInstrument::Fm(p), Parameter::FmDecay(i)) => {
                p.operators.get_mut(i as usize).map(|p| &mut p.decay)
            }
            (ChannelInstrument::Fm(p), Parameter::FmSustain(i)) => {
                p.operators.get_mut(i as usize).map(|p| &mut p.sustain)
            }
            (ChannelInstrument::Fm(p), Parameter::FmRelease(i)) => {
                p.operators.get_mut(i as usize).map(|p| &mut p.release)
            }
            _ => None,
        }
    }
}

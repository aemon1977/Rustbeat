//! Procesamiento común para instrumentos externos sin alterar el formato de los proyectos.
use crate::model::PluginRef;

pub enum HostedInstrument {
    Clap(crate::clap_instrument::Instrument),
    Vst3(crate::vst3_fx::Instrument),
    /// Instrumento CLAP en un proceso aparte
    Remote(RemoteInstrument),
}

pub struct RemoteInstrument {
    pub plugin_id: String,
    audio: crate::remote::RemoteAudio,
    latency: usize,
    transport: Option<PluginTransport>,
    output: [[f32; 64]; 2],
}

impl RemoteInstrument {
    pub fn new(plugin_id: &str, audio: crate::remote::RemoteAudio, latency: usize) -> Self {
        Self { plugin_id: plugin_id.to_string(), audio, latency, transport: None, output: [[0.0; 64]; 2] }
    }

    fn render(&mut self, reference: &PluginRef, frames: usize) -> &[[f32; 64]; 2] {
        let mut out = [[0.0f32; 64]; 2];
        if !self.audio.render(&reference.params, self.transport, frames, &mut out)
            || out.iter().flatten().any(|v| !v.is_finite())
        {
            out = [[0.0; 64]; 2];
        }
        self.output = out;
        &self.output
    }
}

impl HostedInstrument {
    pub fn plugin_id(&self) -> &str {
        match self {
            Self::Clap(i) => &i.plugin_id,
            Self::Vst3(i) => &i.plugin_id,
            Self::Remote(i) => &i.plugin_id,
        }
    }
    pub fn set_transport(&mut self, transport: PluginTransport) {
        match self {
            Self::Clap(i) => i.set_transport(transport),
            Self::Vst3(i) => i.set_transport(transport),
            Self::Remote(i) => i.transport = Some(transport),
        }
    }
    pub fn note_on(&mut self, key: u8, velocity: f32, hold: usize) {
        match self {
            Self::Clap(i) => i.note_on(key, velocity, hold),
            Self::Vst3(i) => i.note_on(key, velocity, hold),
            Self::Remote(i) => i.audio.note_on(key, velocity, hold),
        }
    }
    pub fn release_live(&mut self, key: u8) {
        match self {
            Self::Clap(i) => i.release_live(key),
            Self::Vst3(i) => i.release_live(key),
            Self::Remote(i) => i.audio.release_live(key),
        }
    }
    pub fn release_all(&mut self) {
        match self {
            Self::Clap(i) => i.release_all(),
            Self::Vst3(i) => i.release_all(),
            Self::Remote(i) => i.audio.release_all(),
        }
    }
    /// Expresión de una sola nota (MPE): `kind` es EXPR_*; afinación en semitonos, el resto de 0 a 1.
    /// Solo la entienden los plugins CLAP; los demás la ignoran.
    pub fn note_expression(&mut self, key: u8, kind: u8, value: f32) {
        match self {
            Self::Clap(i) => i.note_expression(key, kind, value as f64),
            Self::Vst3(_) => {}
            Self::Remote(i) => i.audio.note_expression(key, kind, value),
        }
    }
    pub fn midi(&mut self, data: [u8; 3]) {
        match self {
            Self::Clap(i) => i.midi(data),
            Self::Vst3(i) => i.midi(data),
            Self::Remote(i) => i.audio.midi(data),
        }
    }
    pub fn latency_samples(&self) -> usize {
        match self {
            Self::Clap(i) => i.latency_samples(),
            Self::Vst3(i) => i.latency_samples(),
            Self::Remote(i) => i.latency,
        }
    }
    pub fn held_notes(&self) -> usize {
        match self {
            Self::Clap(i) => i.held_notes(),
            Self::Vst3(i) => i.held_notes(),
            Self::Remote(i) => i.audio.held_notes(),
        }
    }
    /// Reinicia envolventes, LFOs, filtros y voces del plugin («Reiniciar plugins en transporte»).
    pub fn reset(&mut self) {
        match self {
            Self::Clap(i) => i.reset(),
            Self::Vst3(i) => i.reset(),
            Self::Remote(i) => i.audio.reset(),
        }
    }
    pub fn render(&mut self, reference: &PluginRef, frames: usize) -> &[[f32; 64]; 2] {
        match self {
            Self::Clap(i) => i.render(reference, frames),
            Self::Vst3(i) => i.render(reference, frames),
            Self::Remote(i) => i.render(reference, frames),
        }
    }
}

#[derive(Clone, Copy)]
pub struct PluginTransport {
    pub bpm: f64,
    pub beats: f64,
    pub seconds: f64,
    pub sample_rate: f64,
    pub beats_per_bar: u16,
    pub playing: bool,
    pub recording: bool,
}

impl PluginTransport {
    pub fn clap(self) -> clack_host::events::event_types::TransportEvent {
        use clack_host::events::event_types::{TransportEvent, TransportFlags};
        use clack_host::events::{EventFlags, EventHeader};
        use clack_host::utils::{BeatTime, SecondsTime};
        let mut flags = TransportFlags::HAS_TEMPO
            | TransportFlags::HAS_TIME_SIGNATURE
            | TransportFlags::HAS_BEATS_TIMELINE
            | TransportFlags::HAS_SECONDS_TIMELINE;
        if self.playing {
            flags |= TransportFlags::IS_PLAYING;
        }
        if self.recording {
            flags |= TransportFlags::IS_RECORDING;
        }
        let bar = (self.beats / self.beats_per_bar.max(1) as f64).floor();
        TransportEvent {
            header: EventHeader::new_core(0, EventFlags::empty()),
            flags,
            song_pos_beats: BeatTime::from_float(self.beats),
            song_pos_seconds: SecondsTime::from_float(self.seconds),
            tempo: self.bpm,
            tempo_inc: 0.0,
            loop_start_beats: BeatTime::from_int(0),
            loop_end_beats: BeatTime::from_int(0),
            loop_start_seconds: SecondsTime::from_int(0),
            loop_end_seconds: SecondsTime::from_int(0),
            bar_start: BeatTime::from_float(bar * self.beats_per_bar as f64),
            bar_number: bar as i32,
            time_signature_numerator: self.beats_per_bar,
            time_signature_denominator: 4,
        }
    }
}

#[cfg(test)]
mod transport_tests {
    use super::*;
    use clack_host::events::event_types::TransportFlags;

    #[test]
    fn transport_reports_musical_position_signature_and_play_state() {
        let event = PluginTransport {
            bpm: 90.0,
            beats: 7.5,
            seconds: 5.0,
            sample_rate: 48000.0,
            beats_per_bar: 3,
            playing: true,
            recording: true,
        }
        .clap();
        assert_eq!(event.song_pos_beats.to_float(), 7.5);
        assert_eq!(event.song_pos_seconds.to_float(), 5.0);
        assert_eq!(event.bar_number, 2);
        assert_eq!(event.bar_start.to_float(), 6.0);
        assert_eq!(
            (
                event.time_signature_numerator,
                event.time_signature_denominator
            ),
            (3, 4)
        );
        assert!(
            event
                .flags
                .contains(TransportFlags::IS_PLAYING | TransportFlags::IS_RECORDING)
        );
    }
}

pub const EXPR_TUNING: u8 = 0;
pub const EXPR_PRESSURE: u8 = 1;
pub const EXPR_BRIGHTNESS: u8 = 2;

//! Instrumentos CLAP: una instancia por canal; el plugin gestiona su propia polifonía.
use crate::clap_host::{Host, ParamSender};
use crate::model::PluginRef;
use clack_host::events::event_types::{MidiEvent, NoteOffEvent, NoteOnEvent};
use clack_host::prelude::*;

pub const MAX_BLOCK: usize = 64;

struct Held {
    key: u8,
    /// muestras hasta soltarla; `None`: tocada en directo, hasta que llegue la orden
    left: Option<usize>,
}

pub struct Instrument {
    pub plugin_id: String,
    audio: PluginAudioProcessor<Host>,
    /// `false`: el plugin solo entiende MIDI
    clap_notes: bool,
    channels: usize,
    output: [[f32; MAX_BLOCK]; 2],
    held: Vec<Held>,
    params: ParamSender,
    events: EventBuffer,
    output_events: EventBuffer,
    input_ports: AudioPorts,
    output_ports: AudioPorts,
    failed: bool,
    latency: usize,
    transport: Option<clack_host::events::event_types::TransportEvent>,
}

impl Instrument {
    pub(crate) fn new(
        plugin_id: &str,
        audio: PluginAudioProcessor<Host>,
        clap_notes: bool,
        channels: usize,
        latency: usize,
    ) -> Self {
        Self {
            plugin_id: plugin_id.to_string(),
            audio,
            clap_notes,
            channels: channels.clamp(1, 2),
            output: [[0.0; MAX_BLOCK]; 2],
            held: Vec::with_capacity(64),
            params: ParamSender::default(),
            events: EventBuffer::with_capacity(4096),
            output_events: EventBuffer::with_capacity(4096),
            input_ports: AudioPorts::with_capacity(2, 1),
            output_ports: AudioPorts::with_capacity(2, 1),
            failed: false,
            latency,
            transport: None,
        }
    }

    /// Para descargarlo en el hilo que lo creó
    pub(crate) fn into_audio(self) -> PluginAudioProcessor<Host> {
        self.audio
    }

    fn push_note(&mut self, key: u8, velocity: Option<f32>) {
        self.push_note_at(key, velocity, 0);
    }

    fn push_note_at(&mut self, key: u8, velocity: Option<f32>, time: u32) {
        if self.clap_notes {
            let target = Pckn::new(
                0u16,
                0u16,
                key as u16,
                clack_host::events::Match::<u32>::All,
            );
            match velocity {
                Some(v) => self.events.push(&NoteOnEvent::new(time, target, v as f64)),
                None => self.events.push(&NoteOffEvent::new(time, target, 0.0)),
            }
        } else {
            let data = match velocity {
                Some(v) => [0x90, key, (v * 127.0).clamp(1.0, 127.0) as u8],
                None => [0x80, key, 0],
            };
            self.events.push(&MidiEvent::new(time, 0, data));
        }
    }

    /// `hold` en muestras; 0 = hasta `release_live`
    pub fn note_on(&mut self, key: u8, velocity: f32, hold: usize) {
        if let Some(i) = self.held.iter().position(|h| h.key == key) {
            self.held.remove(i);
            self.push_note(key, None);
        }
        self.push_note(key, Some(velocity.clamp(0.01, 1.0)));
        self.held.push(Held {
            key,
            left: (hold > 0).then_some(hold),
        });
    }

    /// Suelta una nota tocada en directo (las del patrón se sueltan solas)
    pub fn release_live(&mut self, key: u8) {
        if let Some(i) = self
            .held
            .iter()
            .position(|h| h.key == key && h.left.is_none())
        {
            self.held.remove(i);
            self.push_note(key, None);
        }
    }

    pub fn release_all(&mut self) {
        while let Some(held) = self.held.pop() {
            self.push_note(held.key, None);
        }
    }

    /// Expresión de una nota concreta (la que se tocó con esa tecla): MPE en plugins que usan notas CLAP
    pub fn note_expression(&mut self, key: u8, kind: u8, value: f64) {
        if !self.clap_notes {
            return;
        }
        use clack_host::events::event_types::{NoteExpressionEvent, NoteExpressionType};
        let kind = match kind {
            crate::instrument::EXPR_TUNING => NoteExpressionType::Tuning,
            crate::instrument::EXPR_PRESSURE => NoteExpressionType::Pressure,
            _ => NoteExpressionType::Brightness,
        };
        let target = Pckn::new(
            0u16,
            0u16,
            clack_host::events::Match::Specific(key as u16),
            clack_host::events::Match::<u32>::All,
        );
        self.events.push(&NoteExpressionEvent::new(0, target, kind, value));
    }

    pub fn midi(&mut self, data: [u8; 3]) {
        if self.clap_notes && data[0] & 0xf0 == 0xe0 {
            use clack_host::events::event_types::{NoteExpressionEvent, NoteExpressionType};
            let raw = data[1] as u16 | ((data[2] as u16) << 7);
            let value = (raw as f64 - 8192.0) / if raw < 8192 { 8192.0 } else { 8191.0 } * 2.0;
            let target = Pckn::new(
                0u16,
                0u16,
                clack_host::events::Match::<u16>::All,
                clack_host::events::Match::<u32>::All,
            );
            self.events.push(&NoteExpressionEvent::new(
                0,
                target,
                NoteExpressionType::Tuning,
                value,
            ));
        } else {
            self.events.push(&MidiEvent::new(0, 0, data));
        }
    }

    pub fn set_transport(&mut self, transport: crate::instrument::PluginTransport) {
        self.transport = Some(transport.clap());
    }

    pub fn latency_samples(&self) -> usize {
        self.latency
    }

    pub fn held_notes(&self) -> usize {
        self.held.len()
    }

    /// Reinicia envolventes, LFOs, filtros y voces del plugin («Reiniciar plugins en transporte»).
    /// Suelta las notas con un note-off real además de pedir el reset: así, si el plugin no corta
    /// la voz de golpe al recibir el reset (no todos lo implementan), no se queda sonando para
    /// siempre, porque el note-off sí llega en el siguiente bloque.
    pub fn reset(&mut self) {
        self.release_all();
        self.audio.reset();
        self.output = [[0.0; MAX_BLOCK]; 2];
    }

    /// Genera `frames` (≤ 64) muestras estéreo
    pub fn render(&mut self, plugin: &PluginRef, frames: usize) -> &[[f32; MAX_BLOCK]; 2] {
        let frames = frames.min(MAX_BLOCK);
        let mut i = 0;
        while i < self.held.len() {
            match &mut self.held[i].left {
                Some(left) if *left < frames => {
                    let time = *left as u32;
                    let key = self.held.remove(i).key;
                    self.push_note_at(key, None, time);
                }
                Some(left) => {
                    *left -= frames;
                    i += 1;
                }
                None => i += 1,
            }
        }
        self.params.push_changes(plugin, &mut self.events);
        self.events.sort();
        self.output = [[0.0; MAX_BLOCK]; 2];
        if !self.failed && frames > 0 && self.run(frames).is_err() {
            self.failed = true;
            self.output = [[0.0; MAX_BLOCK]; 2];
        }
        self.events.clear();
        if self.channels == 1 {
            self.output[1] = self.output[0];
        }
        for value in self.output.iter_mut().flatten() {
            if !value.is_finite() {
                *value = 0.0;
            }
        }
        &self.output
    }

    fn run(&mut self, frames: usize) -> Result<(), PluginInstanceError> {
        let processor = self.audio.ensure_processing_started()?;
        let inputs = InputAudioBuffers::empty();
        let _ = &mut self.input_ports;
        let channels = self.channels;
        let mut outputs = self.output_ports.with_output_buffers([AudioPortBuffer {
            latency: 0,
            channels: AudioPortBufferType::f32_output_only(
                self.output
                    .iter_mut()
                    .take(channels)
                    .map(|c| &mut c[..frames]),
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
        Ok(())
    }
}

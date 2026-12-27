//! Sintetizador FM de 4 operadores (modulación de fase).
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FmOperator {
    /// Múltiplo de la frecuencia de la nota
    pub ratio: f32,
    /// Salida si es portadora; intensidad de modulación si es moduladora (0..1)
    pub level: f32,
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
}

/// (nombre, para cada operador: máscara de operadores que lo modulan, máscara de portadoras)
pub const ALGORITHMS: [(&str, [u8; 4], u8); 4] = [
    ("En serie 4→3→2→1", [0b0010, 0b0100, 0b1000, 0], 0b0001),
    ("Dos parejas 2→1, 4→3", [0b0010, 0, 0b1000, 0], 0b0101),
    ("Tres moduladores a 1", [0b1110, 0, 0, 0], 0b0001),
    ("Aditivo (sin FM)", [0, 0, 0, 0], 0b1111),
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FmParams {
    pub preset_name: String,
    pub algorithm: usize,
    /// Realimentación del operador 4 sobre sí mismo
    pub feedback: f32,
    pub operators: [FmOperator; 4],
}

const fn op(
    ratio: f32,
    level: f32,
    attack: f32,
    decay: f32,
    sustain: f32,
    release: f32,
) -> FmOperator {
    FmOperator {
        ratio,
        level,
        attack,
        decay,
        sustain,
        release,
    }
}

impl FmParams {
    pub const PRESETS: [&'static str; 4] =
        ["Piano eléctrico", "Campana FM", "Bajo FM", "Órgano FM"];

    pub fn preset(name: &str) -> Self {
        let (algorithm, feedback, operators) = match name {
            "Campana FM" => (
                1,
                0.0,
                [
                    op(1.0, 0.8, 0.002, 2.2, 0.0, 1.5),
                    op(3.5, 0.45, 0.002, 1.4, 0.0, 1.0),
                    op(2.0, 0.4, 0.002, 1.6, 0.0, 1.2),
                    op(7.0, 0.3, 0.002, 0.7, 0.0, 0.5),
                ],
            ),
            "Bajo FM" => (
                0,
                0.2,
                [
                    op(1.0, 0.9, 0.003, 0.5, 0.6, 0.12),
                    op(1.0, 0.45, 0.002, 0.22, 0.2, 0.1),
                    op(2.0, 0.25, 0.002, 0.15, 0.1, 0.1),
                    op(1.0, 0.15, 0.002, 0.1, 0.0, 0.1),
                ],
            ),
            "Órgano FM" => (
                3,
                0.0,
                [
                    op(1.0, 0.5, 0.01, 0.1, 1.0, 0.08),
                    op(2.0, 0.3, 0.01, 0.1, 1.0, 0.08),
                    op(3.0, 0.18, 0.01, 0.1, 1.0, 0.08),
                    op(4.0, 0.12, 0.01, 0.1, 1.0, 0.08),
                ],
            ),
            _ => (
                1,
                0.05,
                [
                    op(1.0, 0.75, 0.003, 1.4, 0.25, 0.35),
                    op(1.0, 0.28, 0.002, 0.9, 0.1, 0.3),
                    op(1.0, 0.45, 0.003, 0.9, 0.15, 0.3),
                    op(14.0, 0.16, 0.002, 0.18, 0.0, 0.1),
                ],
            ),
        };
        let name = Self::PRESETS
            .iter()
            .find(|p| **p == name)
            .copied()
            .unwrap_or(Self::PRESETS[0]);
        Self {
            preset_name: name.into(),
            algorithm,
            feedback,
            operators,
        }
    }
}

pub struct FmVoice {
    pub channel_id: String,
    pub pan_offset: f32,
    velocity: f32,
    pub mixer_track: usize,
    pub note: i32,
    pub note_id: Option<u64>,
    pub source_note: i32,
    pub midi_bend: f32,
    pub master_fine: f32,
    params: FmParams,
    gain: [f32; 2],
    phase: [f32; 4],
    env: [f32; 4],
    attacking: [bool; 4],
    output: [f32; 4],
    held: usize,
    /// 0 = hasta que llegue la orden de soltar
    hold: usize,
    releasing: bool,
}

impl FmVoice {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        channel_id: String,
        mixer_track: usize,
        note: i32,
        note_id: Option<u64>,
        velocity: f32,
        pan: f32,
        volume: f32,
        params: FmParams,
        hold: usize,
    ) -> Self {
        let angle = (pan.clamp(-1.0, 1.0) + 1.0) * 0.25 * std::f32::consts::PI;
        let amp = velocity * volume * 0.5 * std::f32::consts::SQRT_2;
        Self {
            source_note: note,
            pan_offset: 0.0,
            velocity,
            midi_bend: 0.0,
            master_fine: 0.0,
            channel_id,
            mixer_track,
            note,
            note_id,
            params,
            gain: [angle.cos() * amp, angle.sin() * amp],
            phase: [0.0; 4],
            env: [0.0; 4],
            attacking: [true; 4],
            output: [0.0; 4],
            held: 0,
            hold,
            releasing: false,
        }
    }

    pub fn update_controls(&mut self, volume: f32, pan: f32, params: &FmParams) {
        let angle = (pan.clamp(-1.0, 1.0) + 1.0) * 0.25 * std::f32::consts::PI;
        let amp = self.velocity * volume * 0.5 * std::f32::consts::SQRT_2;
        self.gain = [angle.cos() * amp, angle.sin() * amp];
        if &self.params != params {
            self.params.clone_from(params);
        }
    }

    pub fn trigger_release(&mut self) {
        self.releasing = true;
    }

    pub fn is_done(&self) -> bool {
        let (_, _, carriers) = ALGORITHMS[self.params.algorithm.min(3)];
        // sin portadoras audibles (soltada o caída hasta cero)
        (0..4).all(|i| carriers & (1 << i) == 0 || (!self.attacking[i] && self.env[i] <= 0.0005))
    }

    pub fn next_sample(&mut self, sample_rate: f32) -> (f32, f32) {
        if self.hold > 0 && self.held >= self.hold {
            self.releasing = true;
        }
        self.held += 1;
        let base =
            440.0 * 2f32.powf((self.note as f32 - 69.0 + self.midi_bend + self.master_fine) / 12.0);
        let (_, modulators, carriers) = ALGORITHMS[self.params.algorithm.min(3)];
        let mut mix = 0.0;
        // de 4 a 1: cada operador usa las moduladoras ya calculadas
        for i in (0..4).rev() {
            let o = self.params.operators[i];
            if self.releasing {
                self.attacking[i] = false;
                self.env[i] = (self.env[i]
                    - self.env[i].max(0.02) / (o.release.max(0.005) * sample_rate))
                    .max(0.0);
            } else if self.attacking[i] {
                self.env[i] += 1.0 / (o.attack.max(0.001) * sample_rate);
                if self.env[i] >= 1.0 {
                    self.env[i] = 1.0;
                    self.attacking[i] = false;
                }
            } else {
                let step = (1.0 - o.sustain) / (o.decay.max(0.005) * sample_rate);
                self.env[i] = (self.env[i] - step).max(o.sustain);
            }
            let mut modulation: f32 = (0..4)
                .filter(|m| modulators[i] & (1 << m) != 0)
                .map(|m| self.output[m] * 8.0)
                .sum();
            if i == 3 {
                modulation += self.output[3] * self.params.feedback * 3.0;
            }
            self.phase[i] = (self.phase[i] + base * o.ratio / sample_rate).fract();
            self.output[i] = (self.phase[i] * TAU + modulation).sin() * self.env[i] * o.level;
            if carriers & (1 << i) != 0 {
                mix += self.output[i];
            }
        }
        (mix * self.gain[0], mix * self.gain[1])
    }
}

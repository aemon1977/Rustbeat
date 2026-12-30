//! Chorus, flanger, phaser, limitador y soft clipper. Parámetros p1..p4 normalizados 0..1.
use crate::model::{EffectType, MixerEffect};
use std::f32::consts::{PI, TAU};

/// Retardo modulado por un LFO: con retardo largo es chorus; corto y realimentado, flanger.
pub struct ModDelayDsp {
    buffer: [Vec<f32>; 2],
    write: usize,
    phase: f32,
}

impl ModDelayDsp {
    pub fn new(sr: f32) -> Self {
        let size = (sr * 0.06) as usize;
        Self { buffer: [vec![0.0; size], vec![0.0; size]], write: 0, phase: 0.0 }
    }

    /// Vacía el búfer en el sitio (sin reservar memoria nueva): válido en el hilo de audio.
    pub fn reset(&mut self) {
        self.buffer[0].fill(0.0);
        self.buffer[1].fill(0.0);
        self.write = 0;
        self.phase = 0.0;
    }

    pub fn process(&mut self, input: [f32; 2], fx: &MixerEffect, sr: f32) -> [f32; 2] {
        let flanger = fx.effect_type == EffectType::Flanger;
        let rate = 0.05 + fx.p1 * if flanger { 3.0 } else { 4.0 };
        let (base, swing) = if flanger { (0.001, 0.004 * fx.p2) } else { (0.018, 0.008 * fx.p2) };
        let feedback = if flanger { fx.p3.clamp(0.0, 1.0) * 0.9 } else { 0.0 };
        let spread = fx.p4 * PI;
        self.phase = (self.phase + rate / sr).fract();
        let size = self.buffer[0].len();
        let mut out = input;
        for (ch, sample) in out.iter_mut().enumerate() {
            let lfo = (self.phase * TAU + ch as f32 * spread).sin();
            let delay = ((base + swing * (lfo * 0.5 + 0.5)) * sr).clamp(1.0, (size - 2) as f32);
            let at = (self.write as f32 + size as f32 - delay) % size as f32;
            let (i, frac) = (at as usize % size, at.fract());
            let wet = self.buffer[ch][i] * (1.0 - frac) + self.buffer[ch][(i + 1) % size] * frac;
            self.buffer[ch][self.write] = input[ch] + wet * feedback;
            *sample = (input[ch] + wet) * 0.6;
        }
        self.write = (self.write + 1) % size;
        out
    }
}

#[derive(Default)]
pub struct PhaserDsp {
    /// memoria [canal][etapa]
    stages: [[f32; 6]; 2],
    last: [f32; 2],
    phase: f32,
}

impl PhaserDsp {
    pub fn process(&mut self, input: [f32; 2], fx: &MixerEffect, sr: f32) -> [f32; 2] {
        self.phase = (self.phase + (0.05 + fx.p1 * 3.0) / sr).fract();
        let mut out = input;
        for (ch, sample) in out.iter_mut().enumerate() {
            let lfo = (self.phase * TAU + ch as f32 * fx.p4 * PI).sin() * 0.5 + 0.5;
            let hz = 200.0 * (1.0 + lfo * fx.p2 * 20.0);
            let t = (PI * hz.min(sr * 0.45) / sr).tan();
            let a = (t - 1.0) / (t + 1.0);
            let mut x = input[ch] + self.last[ch] * fx.p3 * 0.85;
            for z in &mut self.stages[ch] {
                let y = a * x + *z;
                *z = x - a * y;
                x = y;
            }
            self.last[ch] = x;
            *sample = (input[ch] + x) * 0.5;
        }
        out
    }
}

/// Limitador de pico: ataque instantáneo, así nunca supera el techo
#[derive(Default)]
pub struct LimiterDsp {
    reduction: f32,
}

impl LimiterDsp {
    pub fn process(&mut self, input: [f32; 2], fx: &MixerEffect, sr: f32) -> [f32; 2] {
        let gain = 10f32.powf(fx.p1 * 24.0 / 20.0);
        let ceiling = 10f32.powf((fx.p2 - 1.0) * 12.0 / 20.0);
        let release = 0.01 + fx.p3 * 0.5;
        let boosted = [input[0] * gain, input[1] * gain];
        let peak = boosted[0].abs().max(boosted[1].abs());
        let needed = if peak > ceiling { 1.0 - ceiling / peak } else { 0.0 };
        self.reduction = needed.max(self.reduction * (1.0 - 1.0 / (release * sr)));
        [boosted[0] * (1.0 - self.reduction), boosted[1] * (1.0 - self.reduction)]
    }
}

/// Lineal hasta el umbral y curva suave por encima, sin pasar de 1.0
pub fn soft_clip(input: [f32; 2], fx: &MixerEffect) -> [f32; 2] {
    let threshold = 0.1 + fx.p1.clamp(0.0, 1.0) * 0.85;
    let level = fx.p2 * 2.0;
    input.map(|x| {
        let a = x.abs();
        let y = if a <= threshold {
            a
        } else {
            threshold + (1.0 - threshold) * ((a - threshold) / (1.0 - threshold)).tanh()
        };
        y.copysign(x) * level
    })
}

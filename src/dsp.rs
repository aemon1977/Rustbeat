use crate::model::{
    DrumParams, DrumType, EffectType, FilterType, LfoTarget, MixerEffect, OscWaveform,
    SampleBuffer, SynthParams, midi_to_freq,
};
use std::f32::consts::TAU;
use std::sync::Arc;

/// Interpolación cúbica de Catmull-Rom entre `p1` y `p2` (con los vecinos `p0`/`p3` para la
/// tangente), `t` en 0..1. Menos aliasing que la lineal al reproducir una muestra transpuesta.
#[inline]
fn catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let a = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
    let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
    let c = -0.5 * p0 + 0.5 * p2;
    let d = p1;
    ((a * t + b) * t + c) * t + d
}

#[inline]
pub fn osc_sample(wave: OscWaveform, phase: f32) -> f32 {
    let p = phase.fract();
    match wave {
        OscWaveform::Sine => (p * TAU).sin(),
        OscWaveform::Triangle => 1.0 - 4.0 * (p - 0.5).abs(),
        OscWaveform::Sawtooth => 2.0 * p - 1.0,
        OscWaveform::Square => {
            if p < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct FastRng {
    state: u32,
}

impl FastRng {
    pub fn new(seed: u32) -> Self {
        Self { state: seed.max(1) }
    }

    #[inline]
    pub fn next_f32(&mut self) -> f32 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.state = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

#[derive(Clone, Debug)]
pub struct SvfFilter {
    lp: f32,
    bp: f32,
}

impl SvfFilter {
    pub fn new() -> Self {
        Self { lp: 0.0, bp: 0.0 }
    }

    #[inline]
    pub fn process(
        &mut self,
        input: f32,
        cutoff_hz: f32,
        resonance: f32,
        sample_rate: f32,
        mode: FilterType,
    ) -> f32 {
        let cutoff = cutoff_hz.clamp(30.0, sample_rate * 0.44);
        let f = 2.0 * (std::f32::consts::PI * cutoff / sample_rate).sin();
        let q = (1.0 - resonance.clamp(0.02, 0.94)).max(0.06);
        let hp = input - self.lp - q * self.bp;
        self.bp += f * hp;
        self.lp += f * self.bp;
        // Clamp against numerical blowup at high resonance
        self.bp = self.bp.clamp(-8.0, 8.0);
        self.lp = self.lp.clamp(-8.0, 8.0);
        match mode {
            FilterType::LowPass => self.lp,
            FilterType::BandPass => self.bp,
            FilterType::HighPass => hp,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EnvStage {
    Attack,
    Decay,
    Sustain,
    Release,
    Done,
}

#[derive(Clone)]
pub struct SynthVoice {
    pub pan_offset: f32,
    pub channel_id: String,
    pub mixer_track: usize,
    pub note: i32,
    pub source_note: i32,
    pub midi_bend: f32,
    pub master_fine: f32,
    pub note_id: Option<u64>,
    pub velocity: f32,
    pub pan: f32,
    pub channel_vol: f32,
    pub params: SynthParams,
    phase1: f32,
    phase2: f32,
    phase3: f32,
    lfo_phase: f32,
    env: f32,
    stage: EnvStage,
    samples_held: usize,
    hold_samples: usize,
    filter_l: SvfFilter,
    filter_r: SvfFilter,
    /// Desplazamiento de tono en semitonos (notas deslizantes)
    bend: f32,
    bend_step: f32,
    bend_samples: usize,
}

impl SynthVoice {
    #[cfg(test)]
    pub fn bend_semitones(&self) -> f32 {
        self.bend
    }

    /// Desliza hasta la nota MIDI `target` en `samples` muestras
    pub fn slide_to(&mut self, target: f32, samples: f32) {
        self.bend_samples = samples.max(1.0) as usize;
        self.bend_step = (target - self.note as f32 - self.bend) / self.bend_samples as f32;
    }

    pub fn new(
        channel_id: String,
        mixer_track: usize,
        note: i32,
        note_id: Option<u64>,
        velocity: f32,
        pan: f32,
        channel_vol: f32,
        params: SynthParams,
        hold_samples: usize,
    ) -> Self {
        Self {
            channel_id,
            mixer_track,
            note,
            note_id,
            velocity,
            pan,
            channel_vol,
            params,
            source_note: note,
            pan_offset: 0.0,
            midi_bend: 0.0,
            master_fine: 0.0,
            phase1: 0.0,
            phase2: 0.0,
            phase3: 0.0,
            lfo_phase: 0.0,
            env: 0.0,
            stage: EnvStage::Attack,
            samples_held: 0,
            hold_samples,
            filter_l: SvfFilter::new(),
            filter_r: SvfFilter::new(),
            bend: 0.0,
            bend_step: 0.0,
            bend_samples: 0,
        }
    }

    pub fn trigger_release(&mut self) {
        if self.stage != EnvStage::Done {
            self.stage = EnvStage::Release;
        }
    }

    pub fn is_done(&self) -> bool {
        self.stage == EnvStage::Done
    }

    #[inline]
    pub fn next_sample(&mut self, sample_rate: f32) -> (f32, f32) {
        if self.stage == EnvStage::Done {
            return (0.0, 0.0);
        }

        if self.hold_samples > 0
            && self.samples_held >= self.hold_samples
            && self.stage != EnvStage::Release
        {
            self.stage = EnvStage::Release;
        }
        self.samples_held += 1;

        match self.stage {
            EnvStage::Attack => {
                let atk = (self.params.attack * sample_rate).max(1.0);
                self.env += 1.0 / atk;
                if self.env >= 1.0 {
                    self.env = 1.0;
                    self.stage = EnvStage::Decay;
                }
            }
            EnvStage::Decay => {
                let dec = (self.params.decay * sample_rate).max(1.0);
                self.env -= (1.0 - self.params.sustain) / dec;
                if self.env <= self.params.sustain {
                    self.env = self.params.sustain;
                    self.stage = EnvStage::Sustain;
                }
            }
            EnvStage::Sustain => {
                self.env = self.params.sustain;
            }
            EnvStage::Release => {
                let rel = (self.params.release * sample_rate).max(1.0);
                self.env -= (self.env.max(0.001)) / rel + 0.00002;
                if self.env <= 0.0005 {
                    self.env = 0.0;
                    self.stage = EnvStage::Done;
                    return (0.0, 0.0);
                }
            }
            EnvStage::Done => return (0.0, 0.0),
        }

        self.lfo_phase = (self.lfo_phase + self.params.lfo_rate / sample_rate).fract();
        let lfo = (self.lfo_phase * TAU).sin();

        let pitch_mod = if self.params.lfo_target == LfoTarget::Pitch {
            lfo * self.params.lfo_amount * 2.0 // up to +/- 2 semitones
        } else {
            0.0
        };

        if self.bend_samples > 0 {
            self.bend += self.bend_step;
            self.bend_samples -= 1;
        }
        let pitch_mod = pitch_mod + self.bend + self.midi_bend + self.master_fine;

        let f1 = midi_to_freq(
            self.note as f32
                + self.params.osc1_coarse as f32
                + self.params.osc1_detune * 0.01
                + pitch_mod,
        );
        let f2 = midi_to_freq(
            self.note as f32
                + self.params.osc2_coarse as f32
                + self.params.osc2_detune * 0.01
                + pitch_mod,
        );
        let f3 = midi_to_freq(
            self.note as f32
                + self.params.osc3_coarse as f32
                + self.params.osc3_detune * 0.01
                + pitch_mod,
        );

        self.phase1 = (self.phase1 + f1 / sample_rate).fract();
        self.phase2 = (self.phase2 + f2 / sample_rate).fract();
        self.phase3 = (self.phase3 + f3 / sample_rate).fract();

        let s1 = osc_sample(self.params.osc1_wave, self.phase1) * self.params.osc1_level;
        let s2 = osc_sample(self.params.osc2_wave, self.phase2) * self.params.osc2_level;
        let s3 = osc_sample(self.params.osc3_wave, self.phase3) * self.params.osc3_level;

        // Slight stereo width from detuned oscillators
        let raw_l = (s1 + s2 * 1.1 + s3 * 0.9) * 0.35;
        let raw_r = (s1 + s2 * 0.9 + s3 * 1.1) * 0.35;

        let filter_mod = if self.params.lfo_target == LfoTarget::Filter {
            lfo * self.params.lfo_amount * 2500.0
        } else {
            0.0
        };
        let cutoff =
            (self.params.filter_cutoff + self.env * self.params.filter_env_amount + filter_mod)
                .clamp(50.0, 18500.0);

        let fl = self.filter_l.process(
            raw_l,
            cutoff,
            self.params.filter_resonance,
            sample_rate,
            self.params.filter_type,
        );
        let fr = self.filter_r.process(
            raw_r,
            cutoff,
            self.params.filter_resonance,
            sample_rate,
            self.params.filter_type,
        );

        let amp = self.env * self.velocity * self.channel_vol * 0.7;
        let pan_angle = (self.pan.clamp(-1.0, 1.0) + 1.0) * 0.25 * std::f32::consts::PI;
        (fl * amp * pan_angle.cos(), fr * amp * pan_angle.sin())
    }
}

#[derive(Clone)]
pub struct DrumVoice {
    pub note_offset: f32,
    pub channel_id: Option<String>,
    pub pan_offset: f32,
    pub mixer_track: usize,
    pub params: DrumParams,
    pub velocity: f32,
    pub pan: f32,
    pub channel_vol: f32,
    time_s: f32,
    phase: f32,
    phase2: f32,
    rng: FastRng,
    hp_prev: f32,
    lp_prev: f32,
    done: bool,
}

impl DrumVoice {
    pub fn new(
        mixer_track: usize,
        params: DrumParams,
        velocity: f32,
        pan: f32,
        channel_vol: f32,
        seed: u32,
    ) -> Self {
        Self {
            channel_id: None,
            pan_offset: 0.0,
            note_offset: 0.0,
            mixer_track,
            params,
            velocity,
            pan,
            channel_vol,
            time_s: 0.0,
            phase: 0.0,
            phase2: 0.0,
            rng: FastRng::new(seed),
            hp_prev: 0.0,
            lp_prev: 0.0,
            done: false,
        }
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    #[inline]
    pub fn next_sample(&mut self, sample_rate: f32) -> (f32, f32) {
        if self.done {
            return (0.0, 0.0);
        }
        let dt = 1.0 / sample_rate;
        let t = self.time_s;
        self.time_s += dt;

        let pitch_mult = 2.0f32.powf(self.params.pitch / 12.0);
        let dec = self.params.decay.clamp(0.15, 2.8);
        let tone = self.params.tone.clamp(0.05, 1.0);
        let punch = self.params.punch.clamp(0.0, 1.0);
        let noise = self.rng.next_f32();

        let mono = match self.params.drum_type {
            DrumType::Kick808 => {
                let max_t = 0.75 * dec;
                if t > max_t {
                    self.done = true;
                    return (0.0, 0.0);
                }
                let freq = (48.0 + 135.0 * (-t * 36.0).exp()) * pitch_mult;
                self.phase = (self.phase + freq * dt).fract();
                let amp = (-t / (0.28 * dec)).exp();
                let click = if t < 0.008 {
                    (1.0 - t / 0.008) * punch * 0.45
                } else {
                    0.0
                };
                let body = (self.phase * TAU).sin() + click;
                (body * (1.0 + punch * 1.4)).tanh() * amp * 0.95
            }
            DrumType::KickPunch => {
                let max_t = 0.42 * dec;
                if t > max_t {
                    self.done = true;
                    return (0.0, 0.0);
                }
                let freq = (54.0 + 210.0 * (-t * 58.0).exp()) * pitch_mult;
                self.phase = (self.phase + freq * dt).fract();
                let amp = (-t / (0.14 * dec)).exp();
                let transient = (-t * 220.0).exp() * noise * punch * 0.35;
                let s = (self.phase * TAU).sin() + transient;
                (s * (1.1 + punch * 1.6)).tanh() * amp * 0.95
            }
            DrumType::SnareTrap => {
                let max_t = 0.32 * dec;
                if t > max_t {
                    self.done = true;
                    return (0.0, 0.0);
                }
                let f = (175.0 + 140.0 * (-t * 60.0).exp()) * pitch_mult;
                self.phase = (self.phase + f * dt).fract();
                let body = (self.phase * TAU).sin() * (-t / (0.06 * dec)).exp() * 0.65;
                let hp = noise - self.hp_prev * 0.85;
                self.hp_prev = noise;
                let snap = hp * (-t / (0.095 * dec)).exp() * (0.55 + tone * 0.6);
                (body + snap * (0.7 + punch * 0.5)).tanh() * 0.85
            }
            DrumType::SnareAcoustic => {
                let max_t = 0.36 * dec;
                if t > max_t {
                    self.done = true;
                    return (0.0, 0.0);
                }
                let f1 = 190.0 * pitch_mult;
                let f2 = 315.0 * pitch_mult;
                self.phase = (self.phase + f1 * dt).fract();
                self.phase2 = (self.phase2 + f2 * dt).fract();
                let shell = ((self.phase * TAU).sin() * 0.6 + (self.phase2 * TAU).sin() * 0.35)
                    * (-t / (0.075 * dec)).exp();
                let hp = noise - self.hp_prev * 0.72;
                self.hp_prev = noise;
                let wires = hp * (-t / (0.12 * dec)).exp() * (0.45 + tone * 0.55);
                (shell + wires).tanh() * 0.82
            }
            DrumType::Clap => {
                let max_t = 0.35 * dec;
                if t > max_t {
                    self.done = true;
                    return (0.0, 0.0);
                }
                let burst = if t < 0.011 {
                    (-t * 160.0).exp()
                } else if t < 0.022 {
                    (-(t - 0.011) * 160.0).exp()
                } else if t < 0.034 {
                    (-(t - 0.022) * 160.0).exp()
                } else {
                    (-(t - 0.034) / (0.09 * dec)).exp() * 0.85
                };
                let hp = noise - self.hp_prev * 0.78;
                self.hp_prev = noise;
                self.lp_prev += (hp - self.lp_prev) * (0.25 + tone * 0.65);
                self.lp_prev * burst * (0.9 + punch * 0.4)
            }
            DrumType::HatClosed => {
                let max_t = 0.09 * dec;
                if t > max_t {
                    self.done = true;
                    return (0.0, 0.0);
                }
                let f1 = 340.0 * pitch_mult;
                let f2 = 510.0 * pitch_mult;
                self.phase = (self.phase + f1 * dt).fract();
                self.phase2 = (self.phase2 + f2 * dt).fract();
                let metal = (osc_sample(OscWaveform::Square, self.phase)
                    * osc_sample(OscWaveform::Square, self.phase2))
                    * 0.4
                    + noise * 0.75;
                let hp = metal - self.hp_prev * 0.92;
                self.hp_prev = metal;
                hp * (-t / (0.024 * dec)).exp() * (0.45 + tone * 0.5)
            }
            DrumType::HatOpen => {
                let max_t = 0.48 * dec;
                if t > max_t {
                    self.done = true;
                    return (0.0, 0.0);
                }
                let f1 = 335.0 * pitch_mult;
                let f2 = 505.0 * pitch_mult;
                self.phase = (self.phase + f1 * dt).fract();
                self.phase2 = (self.phase2 + f2 * dt).fract();
                let metal = (osc_sample(OscWaveform::Square, self.phase)
                    * osc_sample(OscWaveform::Square, self.phase2))
                    * 0.4
                    + noise * 0.75;
                let hp = metal - self.hp_prev * 0.90;
                self.hp_prev = metal;
                hp * (-t / (0.16 * dec)).exp() * (0.4 + tone * 0.48)
            }
            DrumType::Rim => {
                let max_t = 0.08 * dec;
                if t > max_t {
                    self.done = true;
                    return (0.0, 0.0);
                }
                let f = 490.0 * pitch_mult;
                self.phase = (self.phase + f * dt).fract();
                self.phase2 = (self.phase2 + f * 2.13 * dt).fract();
                let wood = (self.phase * TAU).sin() * 0.65 + (self.phase2 * TAU).sin() * 0.35;
                wood * (-t / (0.016 * dec)).exp() * (0.8 + punch * 0.4)
            }
            DrumType::Tom => {
                let max_t = 0.42 * dec;
                if t > max_t {
                    self.done = true;
                    return (0.0, 0.0);
                }
                let f = (105.0 + 95.0 * (-t * 28.0).exp()) * pitch_mult;
                self.phase = (self.phase + f * dt).fract();
                (self.phase * TAU).sin() * (-t / (0.14 * dec)).exp() * 0.85
            }
            DrumType::Crash => {
                let max_t = 1.2 * dec;
                if t > max_t {
                    self.done = true;
                    return (0.0, 0.0);
                }
                let f1 = 360.0 * pitch_mult;
                let f2 = 547.0 * pitch_mult;
                self.phase = (self.phase + f1 * dt).fract();
                self.phase2 = (self.phase2 + f2 * dt).fract();
                let metal = (osc_sample(OscWaveform::Square, self.phase)
                    * osc_sample(OscWaveform::Square, self.phase2))
                    * 0.35
                    + noise * 0.8;
                let hp = metal - self.hp_prev * 0.88;
                self.hp_prev = metal;
                hp * (-t / (0.42 * dec)).exp() * (0.35 + tone * 0.45)
            }
        };

        let amp = self.velocity * self.channel_vol;
        let pan_angle = (self.pan.clamp(-1.0, 1.0) + 1.0) * 0.25 * std::f32::consts::PI;
        (mono * amp * pan_angle.cos(), mono * amp * pan_angle.sin())
    }
}

#[derive(Clone)]
pub struct SamplerVoice {
    /// Nota del patrón que la disparó (para su curva de bend grabada)
    pub note_id: Option<u64>,
    pub pan_offset: f32,
    pub channel_id: Option<String>,
    pub source_note: i32,
    pub live: bool,
    midi_bend: f32,
    base_pitch: f32,
    pub mixer_track: usize,
    pub sample: Arc<SampleBuffer>,
    pub pos: f64,
    pub speed: f64,
    pub velocity: f32,
    pub pan: f32,
    pub channel_vol: f32,
    pub attack: f32,
    pub release: f32,
    pub filter_cutoff: f32,
    env: f32,
    releasing: bool,
    hold_samples: usize,
    samples_held: usize,
    filter_l: SvfFilter,
    filter_r: SvfFilter,
    done: bool,
    /// Límites del tramo seleccionado (`set_slice`/`set_range`): los taps externos de la
    /// interpolación cúbica no deben leer fuera de `[start, end)`, aunque la muestra entera sea
    /// más larga (ver `next_sample`).
    start: usize,
    end: usize,
    quality: crate::audio_settings::ResamplingQuality,
}

impl SamplerVoice {
    pub fn new(
        mixer_track: usize,
        sample: Arc<SampleBuffer>,
        note: i32,
        pitch_offset: f32,
        velocity: f32,
        pan: f32,
        channel_vol: f32,
        attack: f32,
        release: f32,
        filter_cutoff: f32,
        hold_samples: usize,
        output_sr: f32,
        quality: crate::audio_settings::ResamplingQuality,
    ) -> Self {
        let ratio = 2.0f64.powf(((note - 60) as f64 + pitch_offset as f64) / 12.0);
        let speed = ratio * (sample.sample_rate as f64 / output_sr as f64);
        let end = sample.left.len();
        Self {
            note_id: None,
            pan_offset: 0.0,
            base_pitch: pitch_offset,
            channel_id: None,
            source_note: note,
            live: hold_samples == 0,
            midi_bend: 0.0,
            start: 0,
            end,
            mixer_track,
            sample,
            pos: 0.0,
            speed,
            velocity,
            pan,
            channel_vol,
            attack: attack.max(0.001),
            release: release.max(0.01),
            filter_cutoff,
            env: 0.0,
            releasing: false,
            hold_samples,
            samples_held: 0,
            filter_l: SvfFilter::new(),
            filter_r: SvfFilter::new(),
            done: false,
            quality,
        }
    }

    /// Reproduce solo el trozo `index` de `count`, al tono original más la transposición del canal
    pub fn set_slice(&mut self, index: usize, count: usize, pitch_offset: f32, output_sr: f32) {
        let size = self.sample.left.len() / count.max(1);
        self.start = index * size;
        self.pos = self.start as f64;
        self.end = (index + 1) * size;
        self.base_pitch = pitch_offset;
        self.speed = 2.0f64.powf(pitch_offset as f64 / 12.0)
            * (self.sample.sample_rate as f64 / output_sr as f64);
        // el trozo suena entero aunque la nota sea corta
        self.hold_samples = 0;
        self.live = false;
    }

    pub fn trigger_release(&mut self) {
        self.releasing = true;
    }
    pub fn update_pitch(&mut self, value: f32) {
        if self.base_pitch != value {
            self.speed *= 2.0f64.powf((value - self.base_pitch) as f64 / 12.0);
            self.base_pitch = value;
        }
    }

    pub fn set_midi_bend(&mut self, value: f32) {
        self.speed *= 2.0f64.powf((value - self.midi_bend) as f64 / 12.0);
        self.midi_bend = value;
    }

    pub fn set_range(&mut self, start: usize, end: usize) {
        self.start = start;
        self.pos = start as f64;
        self.end = end;
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    #[inline]
    pub fn next_sample(&mut self, sample_rate: f32) -> (f32, f32) {
        if self.done || self.sample.left.is_empty() {
            self.done = true;
            return (0.0, 0.0);
        }
        let idx = self.pos as usize;
        if idx + 1 >= self.end.min(self.sample.left.len()) {
            self.done = true;
            return (0.0, 0.0);
        }
        let frac = (self.pos - idx as f64) as f32;
        let (l, r) = match self.quality {
            crate::audio_settings::ResamplingQuality::Linear => (
                self.sample.left[idx] * (1.0 - frac) + self.sample.left[idx + 1] * frac,
                self.sample.right[idx] * (1.0 - frac) + self.sample.right[idx + 1] * frac,
            ),
            crate::audio_settings::ResamplingQuality::Cubic => {
                let len = self.sample.left.len();
                // Acotados al tramo seleccionado (`start`/`end`), no al tamaño total de la
                // muestra: si no, un tramo recortado puede oír audio de fuera de su rango justo
                // en sus bordes.
                let hi = self.end.min(len).saturating_sub(1);
                let i0 = idx.saturating_sub(1).max(self.start);
                let i3 = (idx + 2).min(hi);
                (
                    catmull_rom(self.sample.left[i0], self.sample.left[idx], self.sample.left[idx + 1], self.sample.left[i3], frac),
                    catmull_rom(self.sample.right[i0], self.sample.right[idx], self.sample.right[idx + 1], self.sample.right[i3], frac),
                )
            }
        };
        self.pos += self.speed;

        if self.hold_samples > 0 && self.samples_held >= self.hold_samples {
            self.releasing = true;
        }
        self.samples_held += 1;

        if !self.releasing {
            self.env = (self.env + 1.0 / (self.attack * sample_rate)).min(1.0);
        } else {
            self.env -= 1.0 / (self.release * sample_rate);
            if self.env <= 0.0005 {
                self.done = true;
                return (0.0, 0.0);
            }
        }

        let fl =
            self.filter_l
                .process(l, self.filter_cutoff, 0.1, sample_rate, FilterType::LowPass);
        let fr =
            self.filter_r
                .process(r, self.filter_cutoff, 0.1, sample_rate, FilterType::LowPass);
        let amp = self.env * self.velocity * self.channel_vol;
        let pan_angle = (self.pan.clamp(-1.0, 1.0) + 1.0) * 0.25 * std::f32::consts::PI;
        (fl * amp * pan_angle.cos(), fr * amp * pan_angle.sin())
    }
}

#[derive(Clone)]
pub struct MetronomeVoice {
    time_s: f32,
    phase: f32,
    accent: bool,
    done: bool,
}

impl MetronomeVoice {
    pub fn new(accent: bool) -> Self {
        Self {
            time_s: 0.0,
            phase: 0.0,
            accent,
            done: false,
        }
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    #[inline]
    pub fn next_sample(&mut self, sample_rate: f32) -> (f32, f32) {
        if self.done || self.time_s > 0.055 {
            self.done = true;
            return (0.0, 0.0);
        }
        let freq = if self.accent { 1480.0 } else { 980.0 };
        self.phase = (self.phase + freq / sample_rate).fract();
        let env = (-self.time_s * 120.0).exp();
        self.time_s += 1.0 / sample_rate;
        let s = (self.phase * TAU).sin() * env * if self.accent { 0.34 } else { 0.22 };
        (s, s)
    }
}

// =========================================================
// MIXER DSP EFFECTS
// =========================================================

pub struct DelayDsp {
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    write_idx: usize,
    lp_l: f32,
    lp_r: f32,
}

impl DelayDsp {
    pub fn new(sample_rate: usize) -> Self {
        let len = (sample_rate * 2).max(4096);
        Self {
            buf_l: vec![0.0; len],
            buf_r: vec![0.0; len],
            write_idx: 0,
            lp_l: 0.0,
            lp_r: 0.0,
        }
    }

    /// Vacía el búfer en el sitio (sin reservar memoria nueva): válido en el hilo de audio.
    pub fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.write_idx = 0;
        self.lp_l = 0.0;
        self.lp_r = 0.0;
    }

    pub fn process(&mut self, l: f32, r: f32, fx: &MixerEffect, sr: f32) -> (f32, f32) {
        let delay_s = 0.04 + fx.p1.clamp(0.0, 1.0) * 0.78;
        let delay_samples = ((delay_s * sr) as usize).clamp(1, self.buf_l.len() - 1);
        let fb = fx.p2.clamp(0.0, 0.88);
        let tone = 0.1 + fx.p3.clamp(0.0, 1.0) * 0.88;
        let ping_pong = fx.p4.clamp(0.0, 1.0);

        let read_idx = (self.write_idx + self.buf_l.len() - delay_samples) % self.buf_l.len();
        let dl = self.buf_l[read_idx];
        let dr = self.buf_r[read_idx];

        self.lp_l += (dl - self.lp_l) * tone;
        self.lp_r += (dr - self.lp_r) * tone;

        let fb_l = self.lp_l * (1.0 - ping_pong) + self.lp_r * ping_pong;
        let fb_r = self.lp_r * (1.0 - ping_pong) + self.lp_l * ping_pong;

        self.buf_l[self.write_idx] = l + fb_l * fb;
        self.buf_r[self.write_idx] = r + fb_r * fb;
        self.write_idx = (self.write_idx + 1) % self.buf_l.len();

        let mix = fx.mix.clamp(0.0, 1.0);
        (
            l * (1.0 - mix) + self.lp_l * mix,
            r * (1.0 - mix) + self.lp_r * mix,
        )
    }
}

struct CombFilter {
    buf: Vec<f32>,
    idx: usize,
    damp_store: f32,
}

impl CombFilter {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
            damp_store: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32, damp: f32) -> f32 {
        let out = self.buf[self.idx];
        self.damp_store = out * (1.0 - damp) + self.damp_store * damp;
        self.buf[self.idx] = input + self.damp_store * feedback;
        self.idx = (self.idx + 1) % self.buf.len();
        out
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
        self.damp_store = 0.0;
    }
}

struct AllpassFilter {
    buf: Vec<f32>,
    idx: usize,
}

impl AllpassFilter {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let buf_out = self.buf[self.idx];
        let out = -input + buf_out;
        self.buf[self.idx] = input + buf_out * 0.5;
        self.idx = (self.idx + 1) % self.buf.len();
        out
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
    }
}

pub struct ReverbDsp {
    combs_l: [CombFilter; 4],
    combs_r: [CombFilter; 4],
    allpass_l: [AllpassFilter; 2],
    allpass_r: [AllpassFilter; 2],
}

impl ReverbDsp {
    pub fn new(sr: f32) -> Self {
        let scale = sr / 44100.0;
        let s = |n: usize| ((n as f32 * scale) as usize).max(8);
        Self {
            combs_l: [
                CombFilter::new(s(1116)),
                CombFilter::new(s(1277)),
                CombFilter::new(s(1422)),
                CombFilter::new(s(1557)),
            ],
            combs_r: [
                CombFilter::new(s(1139)),
                CombFilter::new(s(1300)),
                CombFilter::new(s(1445)),
                CombFilter::new(s(1580)),
            ],
            allpass_l: [AllpassFilter::new(s(556)), AllpassFilter::new(s(441))],
            allpass_r: [AllpassFilter::new(s(579)), AllpassFilter::new(s(464))],
        }
    }

    pub fn process(&mut self, l: f32, r: f32, fx: &MixerEffect) -> (f32, f32) {
        let feedback = 0.58 + fx.p1.clamp(0.0, 1.0) * 0.34;
        let damp = 0.1 + fx.p2.clamp(0.0, 1.0) * 0.65;
        let width = fx.p3.clamp(0.0, 1.0);
        let mono_in = (l + r) * 0.28;

        let mut out_l = 0.0;
        let mut out_r = 0.0;
        for c in &mut self.combs_l {
            out_l += c.process(mono_in, feedback, damp);
        }
        for c in &mut self.combs_r {
            out_r += c.process(mono_in, feedback, damp);
        }
        for a in &mut self.allpass_l {
            out_l = a.process(out_l);
        }
        for a in &mut self.allpass_r {
            out_r = a.process(out_r);
        }

        let wet1 = out_l * 0.25 * (0.5 + width * 0.5) + out_r * 0.25 * (0.5 - width * 0.5);
        let wet2 = out_r * 0.25 * (0.5 + width * 0.5) + out_l * 0.25 * (0.5 - width * 0.5);

        let mix = fx.mix.clamp(0.0, 1.0);
        (l * (1.0 - mix) + wet1 * mix, r * (1.0 - mix) + wet2 * mix)
    }

    /// Vacía todas las colas en el sitio (sin reservar memoria nueva): válido en el hilo de audio.
    pub fn reset(&mut self) {
        for c in self.combs_l.iter_mut().chain(self.combs_r.iter_mut()) {
            c.reset();
        }
        for a in self.allpass_l.iter_mut().chain(self.allpass_r.iter_mut()) {
            a.reset();
        }
    }
}

pub struct Eq3Dsp {
    lp_l: f32,
    lp_r: f32,
    hp_l: f32,
    hp_r: f32,
}

impl Eq3Dsp {
    pub fn new() -> Self {
        Self {
            lp_l: 0.0,
            lp_r: 0.0,
            hp_l: 0.0,
            hp_r: 0.0,
        }
    }

    pub fn process(&mut self, l: f32, r: f32, fx: &MixerEffect, sr: f32) -> (f32, f32) {
        let low_alpha = (TAU * 220.0 / sr).min(0.6);
        let high_alpha = (TAU * 3600.0 / sr).min(0.85);

        self.lp_l += (l - self.lp_l) * low_alpha;
        self.lp_r += (r - self.lp_r) * low_alpha;
        self.hp_l += (l - self.hp_l) * high_alpha;
        self.hp_r += (r - self.hp_r) * high_alpha;

        let low_l = self.lp_l;
        let low_r = self.lp_r;
        let high_l = l - self.hp_l;
        let high_r = r - self.hp_r;
        let mid_l = l - low_l - high_l;
        let mid_r = r - low_r - high_r;

        let g_low = 2.0f32.powf((fx.p1 - 0.5) * 2.0); // +/- 12dB approx
        let g_mid = 2.0f32.powf((fx.p2 - 0.5) * 2.0);
        let g_high = 2.0f32.powf((fx.p3 - 0.5) * 2.0);
        let out_gain = 0.5 + fx.p4;

        let wet_l = (low_l * g_low + mid_l * g_mid + high_l * g_high) * out_gain;
        let wet_r = (low_r * g_low + mid_r * g_mid + high_r * g_high) * out_gain;

        let mix = fx.mix.clamp(0.0, 1.0);
        (l * (1.0 - mix) + wet_l * mix, r * (1.0 - mix) + wet_r * mix)
    }
}

pub struct CompressorDsp {
    env: f32,
}

impl CompressorDsp {
    pub fn new() -> Self {
        Self { env: 0.0 }
    }

    pub fn process(&mut self, l: f32, r: f32, fx: &MixerEffect, sr: f32) -> (f32, f32) {
        let thresh = 0.1 + (1.0 - fx.p1.clamp(0.0, 1.0)) * 0.85;
        let ratio = 1.0 + fx.p2.clamp(0.0, 1.0) * 11.0;
        let rel = 0.02 + fx.p3.clamp(0.0, 1.0) * 0.45;
        let makeup = 0.7 + fx.p4.clamp(0.0, 1.0) * 1.4;

        let level = l.abs().max(r.abs());
        let coeff = if level > self.env {
            1.0 / (0.003 * sr).max(1.0)
        } else {
            1.0 / (rel * sr).max(1.0)
        };
        self.env += (level - self.env) * coeff;

        let gain = if self.env > thresh {
            let over = self.env / thresh;
            let compressed = over.powf(1.0 / ratio - 1.0);
            compressed
        } else {
            1.0
        };

        let wet_l = l * gain * makeup;
        let wet_r = r * gain * makeup;
        let mix = fx.mix.clamp(0.0, 1.0);
        (l * (1.0 - mix) + wet_l * mix, r * (1.0 - mix) + wet_r * mix)
    }
}

pub enum EffectDspInstance {
    Eq3(Eq3Dsp),
    Delay(DelayDsp),
    Reverb(ReverbDsp),
    Overdrive {
        lp_l: f32,
        lp_r: f32,
    },
    Filter {
        l: SvfFilter,
        r: SvfFilter,
    },
    Compressor(CompressorDsp),
    ParamEq(Box<crate::eq::ParamEqDsp>),
    ModDelay(EffectType, Box<crate::effects::ModDelayDsp>),
    Phaser(Box<crate::effects::PhaserDsp>),
    Limiter(crate::effects::LimiterDsp),
    SoftClipper,
    /// El sonido lo procesa `AudioCore::plugins`
    Clap,
}

impl EffectDspInstance {
    pub fn new(effect_type: EffectType, sr: f32) -> Self {
        match effect_type {
            EffectType::Eq3 => Self::Eq3(Eq3Dsp::new()),
            EffectType::Delay => Self::Delay(DelayDsp::new(sr as usize)),
            EffectType::Reverb => Self::Reverb(ReverbDsp::new(sr)),
            EffectType::Overdrive => Self::Overdrive {
                lp_l: 0.0,
                lp_r: 0.0,
            },
            EffectType::Filter => Self::Filter {
                l: SvfFilter::new(),
                r: SvfFilter::new(),
            },
            EffectType::Compressor => Self::Compressor(CompressorDsp::new()),
            EffectType::ParamEq => Self::ParamEq(Default::default()),
            EffectType::Chorus | EffectType::Flanger => {
                Self::ModDelay(effect_type, Box::new(crate::effects::ModDelayDsp::new(sr)))
            }
            EffectType::Phaser => Self::Phaser(Default::default()),
            EffectType::Limiter => Self::Limiter(Default::default()),
            EffectType::SoftClipper => Self::SoftClipper,
            EffectType::Clap => Self::Clap,
        }
    }

    pub fn matches(&self, effect_type: EffectType) -> bool {
        if let Self::ModDelay(kind, _) = self {
            return *kind == effect_type;
        }
        matches!(
            (self, effect_type),
            (Self::Eq3(_), EffectType::Eq3)
                | (Self::Delay(_), EffectType::Delay)
                | (Self::Reverb(_), EffectType::Reverb)
                | (Self::Overdrive { .. }, EffectType::Overdrive)
                | (Self::Filter { .. }, EffectType::Filter)
                | (Self::Compressor(_), EffectType::Compressor)
                | (Self::ParamEq(_), EffectType::ParamEq)
                | (Self::Phaser(_), EffectType::Phaser)
                | (Self::Limiter(_), EffectType::Limiter)
                | (Self::SoftClipper, EffectType::SoftClipper)
                | (Self::Clap, EffectType::Clap)
        )
    }

    /// Reinicia búferes, envolventes y fases a como estaban recién creado, sin reservar memoria
    /// nueva (vale llamarlo desde el hilo de audio). Los plugins CLAP no tienen nada que hacer
    /// aquí: su estado real vive en `AudioCore::plugins` y se reinicia aparte.
    pub fn reset(&mut self) {
        match self {
            Self::Eq3(eq) => *eq = Eq3Dsp::new(),
            Self::Delay(d) => d.reset(),
            Self::Reverb(r) => r.reset(),
            Self::Overdrive { lp_l, lp_r } => {
                *lp_l = 0.0;
                *lp_r = 0.0;
            }
            Self::Filter { l, r } => {
                *l = SvfFilter::new();
                *r = SvfFilter::new();
            }
            Self::Compressor(c) => *c = CompressorDsp::new(),
            Self::ParamEq(eq) => **eq = Default::default(),
            Self::ModDelay(_, d) => d.reset(),
            Self::Phaser(p) => **p = Default::default(),
            Self::Limiter(l) => *l = Default::default(),
            Self::SoftClipper | Self::Clap => {}
        }
    }

    pub fn process(&mut self, l: f32, r: f32, fx: &MixerEffect, sr: f32) -> (f32, f32) {
        if !fx.enabled {
            return (l, r);
        }
        match self {
            Self::Eq3(eq) => eq.process(l, r, fx, sr),
            Self::Delay(d) => d.process(l, r, fx, sr),
            Self::Reverb(rev) => rev.process(l, r, fx),
            Self::Overdrive { lp_l, lp_r } => {
                let drive = 1.0 + fx.p1.clamp(0.0, 1.0) * 14.0;
                let tone = 0.08 + fx.p2.clamp(0.0, 1.0) * 0.9;
                let level = 0.35 + fx.p3.clamp(0.0, 1.0) * 1.1;
                let dl = (l * drive).tanh() * level;
                let dr = (r * drive).tanh() * level;
                *lp_l += (dl - *lp_l) * tone;
                *lp_r += (dr - *lp_r) * tone;
                let mix = fx.mix.clamp(0.0, 1.0);
                (l * (1.0 - mix) + *lp_l * mix, r * (1.0 - mix) + *lp_r * mix)
            }
            Self::Filter { l: fl, r: fr } => {
                let cutoff = 60.0 * (18000.0f32 / 60.0).powf(fx.p1.clamp(0.0, 1.0));
                let reso = fx.p2.clamp(0.05, 0.9);
                let mode = if fx.p3 < 0.33 {
                    FilterType::LowPass
                } else if fx.p3 < 0.66 {
                    FilterType::BandPass
                } else {
                    FilterType::HighPass
                };
                let wl = fl.process(l, cutoff, reso, sr, mode);
                let wr = fr.process(r, cutoff, reso, sr, mode);
                let mix = fx.mix.clamp(0.0, 1.0);
                (l * (1.0 - mix) + wl * mix, r * (1.0 - mix) + wr * mix)
            }
            Self::Compressor(c) => c.process(l, r, fx, sr),
            Self::ModDelay(_, dsp) => blend([l, r], dsp.process([l, r], fx, sr), fx.mix),
            Self::Phaser(dsp) => blend([l, r], dsp.process([l, r], fx, sr), fx.mix),
            Self::Limiter(dsp) => blend([l, r], dsp.process([l, r], fx, sr), fx.mix),
            Self::Clap => (l, r),
            Self::SoftClipper => blend([l, r], crate::effects::soft_clip([l, r], fx), fx.mix),
            Self::ParamEq(eq) => {
                let (wl, wr) = eq.process(l, r, &fx.bands, sr);
                let mix = fx.mix.clamp(0.0, 1.0);
                (l * (1.0 - mix) + wl * mix, r * (1.0 - mix) + wr * mix)
            }
        }
    }
}

/// Mezcla seco / procesado
fn blend(dry: [f32; 2], wet: [f32; 2], mix: f32) -> (f32, f32) {
    let m = mix.clamp(0.0, 1.0);
    (
        dry[0] * (1.0 - m) + wet[0] * m,
        dry[1] * (1.0 - m) + wet[1] * m,
    )
}

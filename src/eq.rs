//! EQ paramétrico de 7 bandas: filtros biquad (fórmulas RBJ). La misma matemática dibuja la curva y filtra.
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EqParameter {
    Frequency,
    Gain,
    Q,
}
impl EqParameter {
    pub fn range(self) -> (f32, f32) {
        match self {
            Self::Frequency => (20.0, 20000.0),
            Self::Gain => (-18.0, 18.0),
            Self::Q => (0.1, 18.0),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Frequency => "Frecuencia",
            Self::Gain => "Ganancia",
            Self::Q => "Anchura Q",
        }
    }
}

pub const MAX_BANDS: usize = 7;
pub const MAX_GAIN_DB: f32 = 18.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum BandKind {
    Peak,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
}

impl BandKind {
    pub fn next(self) -> Self {
        match self {
            BandKind::Peak => BandKind::LowShelf,
            BandKind::LowShelf => BandKind::HighShelf,
            BandKind::HighShelf => BandKind::LowPass,
            BandKind::LowPass => BandKind::HighPass,
            BandKind::HighPass => BandKind::Peak,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            BandKind::Peak => "Campana",
            BandKind::LowShelf => "Estante grave",
            BandKind::HighShelf => "Estante agudo",
            BandKind::LowPass => "Paso bajo",
            BandKind::HighPass => "Paso alto",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EqBand {
    pub kind: BandKind,
    pub freq: f32,
    pub gain_db: f32,
    pub q: f32,
}

impl EqBand {
    /// Una banda de campana o estante a 0 dB no modifica el sonido
    pub fn is_flat(&self) -> bool {
        !matches!(self.kind, BandKind::LowPass | BandKind::HighPass) && self.gain_db.abs() < 0.05
    }
}

pub fn default_bands() -> Vec<EqBand> {
    [50.0, 120.0, 300.0, 800.0, 2000.0, 5000.0, 10000.0]
        .iter()
        .enumerate()
        .map(|(i, &freq)| EqBand {
            kind: match i {
                0 => BandKind::LowShelf,
                6 => BandKind::HighShelf,
                _ => BandKind::Peak,
            },
            freq,
            gain_db: 0.0,
            q: 1.0,
        })
        .collect()
}

/// Coeficientes normalizados [b0, b1, b2, a1, a2]
pub fn coefficients(band: &EqBand, sr: f32) -> [f32; 5] {
    if band.is_flat() {
        return [1.0, 0.0, 0.0, 0.0, 0.0];
    }
    let w = TAU * band.freq.clamp(10.0, sr * 0.45) / sr;
    let (sin, cos) = w.sin_cos();
    let a = 10f32.powf(band.gain_db / 40.0);
    let alpha = sin / (2.0 * band.q.clamp(0.1, 18.0));
    let shelf = 2.0 * a.sqrt() * alpha;
    let (b0, b1, b2, a0, a1, a2) = match band.kind {
        BandKind::Peak => (
            1.0 + alpha * a,
            -2.0 * cos,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos,
            1.0 - alpha / a,
        ),
        BandKind::LowShelf => (
            a * ((a + 1.0) - (a - 1.0) * cos + shelf),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
            a * ((a + 1.0) - (a - 1.0) * cos - shelf),
            (a + 1.0) + (a - 1.0) * cos + shelf,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos),
            (a + 1.0) + (a - 1.0) * cos - shelf,
        ),
        BandKind::HighShelf => (
            a * ((a + 1.0) + (a - 1.0) * cos + shelf),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
            a * ((a + 1.0) + (a - 1.0) * cos - shelf),
            (a + 1.0) - (a - 1.0) * cos + shelf,
            2.0 * ((a - 1.0) - (a + 1.0) * cos),
            (a + 1.0) - (a - 1.0) * cos - shelf,
        ),
        BandKind::LowPass => (
            (1.0 - cos) / 2.0,
            1.0 - cos,
            (1.0 - cos) / 2.0,
            1.0 + alpha,
            -2.0 * cos,
            1.0 - alpha,
        ),
        BandKind::HighPass => (
            (1.0 + cos) / 2.0,
            -(1.0 + cos),
            (1.0 + cos) / 2.0,
            1.0 + alpha,
            -2.0 * cos,
            1.0 - alpha,
        ),
    };
    [b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0]
}

/// Respuesta total en dB a la frecuencia `f`
pub fn magnitude_db(bands: &[EqBand], f: f32, sr: f32) -> f32 {
    let w = TAU * f / sr;
    let (s1, c1) = w.sin_cos();
    let (s2, c2) = (2.0 * w).sin_cos();
    bands
        .iter()
        .map(|band| {
            let [b0, b1, b2, a1, a2] = coefficients(band, sr);
            let num = (b0 + b1 * c1 + b2 * c2).powi(2) + (b1 * s1 + b2 * s2).powi(2);
            let den = (1.0 + a1 * c1 + a2 * c2).powi(2) + (a1 * s1 + a2 * s2).powi(2);
            10.0 * (num / den).max(1e-12).log10()
        })
        .sum()
}

#[derive(Default)]
pub struct ParamEqDsp {
    cached: [Option<(EqBand, [f32; 5])>; MAX_BANDS],
    /// memoria [banda][canal][z1, z2]
    state: [[[f32; 2]; 2]; MAX_BANDS],
}

impl ParamEqDsp {
    pub fn process(&mut self, l: f32, r: f32, bands: &[EqBand], sr: f32) -> (f32, f32) {
        let mut out = [l, r];
        for (i, band) in bands.iter().take(MAX_BANDS).enumerate() {
            // los coeficientes solo se recalculan cuando cambia la banda
            let c = match self.cached[i] {
                Some((old, c)) if old == *band => c,
                _ => {
                    let c = coefficients(band, sr);
                    self.cached[i] = Some((*band, c));
                    c
                }
            };
            for (x, z) in out.iter_mut().zip(&mut self.state[i]) {
                let y = c[0] * *x + z[0];
                z[0] = c[1] * *x - c[3] * y + z[1];
                z[1] = c[2] * *x - c[4] * y;
                *x = y;
            }
        }
        (out[0], out[1])
    }
}

pub const SPECTRUM_SIZE: usize = 2048;

/// Magnitud (dB, 0 = senoide a plena escala) de las primeras n/2 frecuencias. `samples.len()` potencia de 2.
// ponytail: FFT radix-2 de 20 líneas; usar rustfft si hiciera falta más resolución
pub fn spectrum_db(samples: &[f32]) -> Vec<f32> {
    let n = samples.len();
    let mut data: Vec<(f32, f32)> = samples
        .iter()
        .enumerate()
        .map(|(i, &s)| (s * (0.5 - 0.5 * (TAU * i as f32 / n as f32).cos()), 0.0))
        .collect();
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i {
            data.swap(i, j);
        }
    }
    let mut size = 2;
    while size <= n {
        let (wi, wr) = (-TAU / size as f32).sin_cos();
        for block in data.chunks_mut(size) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..size / 2 {
                let b = block[k + size / 2];
                let t = (b.0 * cr - b.1 * ci, b.0 * ci + b.1 * cr);
                let a = block[k];
                block[k] = (a.0 + t.0, a.1 + t.1);
                block[k + size / 2] = (a.0 - t.0, a.1 - t.1);
                (cr, ci) = (cr * wr - ci * wi, cr * wi + ci * wr);
            }
        }
        size *= 2;
    }
    data[..n / 2]
        .iter()
        .map(|c| {
            20.0 * ((c.0 * c.0 + c.1 * c.1).sqrt() * 4.0 / n as f32)
                .max(1e-6)
                .log10()
        })
        .collect()
}

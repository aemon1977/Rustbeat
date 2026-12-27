//! Afinar una voz o instrumento a una sola voz: detección YIN y desplazamiento PSOLA sin cambiar la duración.
// ponytail: corrección sencilla (sin formantes ni curva de ajuste); no es comparable a Pitcher o NewTone
use crate::model::{SampleBuffer, ScaleType};

const MIN_HZ: f32 = 70.0;
const MAX_HZ: f32 = 1000.0;
const HOP: usize = 512;

/// Periodo en muestras (con decimales) de la señal a partir de `start`; `None` si no es tonal
pub fn detect_period(signal: &[f32], start: usize, sample_rate: f32) -> Option<f32> {
    let max_lag = (sample_rate / MIN_HZ) as usize;
    let min_lag = ((sample_rate / MAX_HZ) as usize).max(2);
    let window = max_lag * 2;
    if start + window + max_lag >= signal.len() {
        return None;
    }
    let frame = &signal[start..];
    if frame[..window].iter().map(|v| v * v).sum::<f32>() / (window as f32) < 1e-5 {
        return None;
    }
    // YIN: diferencia normalizada por su media acumulada
    let mut normalized = vec![1.0f32; max_lag + 1];
    let mut sum = 0.0;
    for lag in 1..=max_lag {
        let d: f32 = (0..window).map(|i| (frame[i] - frame[i + lag]).powi(2)).sum();
        sum += d;
        normalized[lag] = if sum > 0.0 { d * lag as f32 / sum } else { 1.0 };
    }
    let mut lag = (min_lag..max_lag).find(|&l| normalized[l] < 0.15)?;
    while lag + 1 < max_lag && normalized[lag + 1] < normalized[lag] {
        lag += 1;
    }
    // interpolación parabólica
    let (a, b, c) = (normalized[lag - 1], normalized[lag], normalized[lag + 1]);
    let curve = a - 2.0 * b + c;
    Some(lag as f32 + if curve.abs() > 1e-9 { 0.5 * (a - c) / curve } else { 0.0 })
}

/// Factor para llevar `hz` a la nota más cercana de la escala (sin escala: semitono más cercano)
pub fn correction_ratio(hz: f32, scale: ScaleType, root: i32) -> f32 {
    let note = 69.0 + 12.0 * (hz / 440.0).log2();
    let target = (note.round() as i32 - 6..=note.round() as i32 + 6)
        .filter(|&n| scale == ScaleType::None || scale.contains(n, root))
        .min_by(|a, b| (*a as f32 - note).abs().total_cmp(&(*b as f32 - note).abs()))
        .unwrap_or(note.round() as i32);
    2f32.powf((target as f32 - note) / 12.0)
}

pub fn tune(src: &SampleBuffer, scale: ScaleType, root: i32) -> SampleBuffer {
    let sr = src.sample_rate.max(8000) as f32;
    let len = src.left.len().min(src.right.len());
    let mono: Vec<f32> = (0..len).map(|i| (src.left[i] + src.right[i]) * 0.5).collect();
    let unvoiced = (sr * 0.008, 1.0f32);
    // (periodo, factor) cada HOP muestras
    let frames: Vec<(f32, f32)> = (0..len.div_ceil(HOP))
        .map(|f| match detect_period(&mono, f * HOP, sr) {
            Some(p) => (p, correction_ratio(sr / p, scale, root)),
            None => unvoiced,
        })
        .collect();
    let at = |position: f64| frames.get(position.max(0.0) as usize / HOP).copied().unwrap_or(unvoiced);

    let (mut left, mut right, mut weight) = (vec![0.0f32; len], vec![0.0f32; len], vec![0.0f32; len]);
    let (mut output, mut mark) = (0.0f64, 0.0f64);
    while (output as usize) < len {
        // marca de entrada más cercana, avanzando de periodo en periodo
        while mark + at(mark).0 as f64 * 0.5 < output {
            mark += at(mark).0 as f64;
        }
        let (period, ratio) = at(mark);
        let half = period.ceil() as i64;
        let first = output.ceil() as i64 - half;
        for target in first.max(0)..(first + 2 * half + 1).min(len as i64) {
            let offset = target as f64 - output;
            if offset.abs() >= period as f64 {
                continue;
            }
            let from = mark + offset;
            if from < 0.0 || from as usize + 1 >= len {
                continue;
            }
            let (i, frac) = (from as usize, from.fract() as f32);
            let w = 0.5 + 0.5 * (std::f32::consts::PI * offset as f32 / period).cos();
            let t = target as usize;
            left[t] += (src.left[i] * (1.0 - frac) + src.left[i + 1] * frac) * w;
            right[t] += (src.right[i] * (1.0 - frac) + src.right[i + 1] * frac) * w;
            weight[t] += w;
        }
        output += (period / ratio) as f64;
    }
    for i in 0..len {
        if weight[i] > 1e-3 {
            left[i] /= weight[i];
            right[i] /= weight[i];
        }
    }
    SampleBuffer { name: src.name.clone(), sample_rate: src.sample_rate, left, right }
}

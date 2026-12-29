//! Medición de la latencia de ida y vuelta: suena un chasquido por la salida elegida, se recoge por la
//! entrada elegida (cable de salida a entrada, o altavoz y micrófono) y se mide cuánto tarda en volver.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::audio_settings::Settings;

const LISTEN_SECONDS: f32 = 1.4;
/// Segundo en que suena el chasquido, para dar tiempo a que las dos corrientes arranquen
const CLICK_AT_SECONDS: f32 = 0.35;

/// Chasquido corto (5 ms, 2 kHz con ventana suave): fácil de reconocer en la grabación
pub fn burst(rate: u32) -> Vec<f32> {
    let n = ((rate as f32 * 0.005) as usize).max(8);
    (0..n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let window = 0.5 - 0.5 * (std::f32::consts::TAU * t).cos();
            0.8 * window * (std::f32::consts::TAU * 2000.0 * i as f32 / rate as f32).sin()
        })
        .collect()
}

/// Posición (en muestras) donde `got` contiene `sent`, por correlación normalizada. None si no se reconoce.
pub fn find_delay(sent: &[f32], got: &[f32]) -> Option<usize> {
    if sent.is_empty() || got.len() < sent.len() {
        return None;
    }
    let sent_energy: f32 = sent.iter().map(|v| v * v).sum();
    let mut window_energy: f32 = got[..sent.len()].iter().map(|v| v * v).sum();
    let mut best = (0.0f32, 0usize);
    for lag in 0..=got.len() - sent.len() {
        if lag > 0 {
            let out = got[lag - 1];
            let inn = got[lag + sent.len() - 1];
            window_energy = (window_energy - out * out + inn * inn).max(0.0);
        }
        // un silencio casi total no cuenta (evita dividir ruido entre ruido)
        if window_energy < 1e-6 {
            continue;
        }
        let dot: f32 = sent.iter().zip(&got[lag..]).map(|(a, b)| a * b).sum();
        let score = dot / (sent_energy * window_energy).sqrt();
        if score > best.0 {
            best = (score, lag);
        }
    }
    (best.0 > 0.5).then_some(best.1)
}

struct Shared {
    /// Momento (estimado) en que el chasquido sale por la salida
    emitted: Mutex<Option<Instant>>,
    /// Momento en que se capturó la primera muestra de la entrada
    first_input: Mutex<Option<Instant>>,
    recorded: Mutex<Vec<f32>>,
}

fn output_stream<T>(device: &cpal::Device, cfg: cpal::StreamConfig, shared: Arc<Shared>) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = cfg.channels as usize;
    let click = burst(cfg.sample_rate);
    let rate = cfg.sample_rate as f64;
    let start = (CLICK_AT_SECONDS * cfg.sample_rate as f32) as usize;
    let mut frame = 0usize;
    device
        .build_output_stream(
            cfg,
            move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
                let frames = data.len() / channels;
                if frame <= start && start < frame + frames {
                    let ahead = info
                        .timestamp()
                        .playback
                        .checked_duration_since(info.timestamp().callback)
                        .unwrap_or_default();
                    let in_block = Duration::from_secs_f64((start - frame) as f64 / rate);
                    *shared.emitted.lock() = Some(Instant::now() + ahead + in_block);
                }
                for (i, out) in data.chunks_mut(channels).enumerate() {
                    let at = frame + i;
                    let v = if at >= start && at - start < click.len() { click[at - start] } else { 0.0 };
                    out.fill(T::from_sample(v));
                }
                frame += frames;
            },
            |e| eprintln!("Error en la salida de la medición: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

fn input_stream<T>(device: &cpal::Device, cfg: cpal::StreamConfig, shared: Arc<Shared>) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = cfg.channels as usize;
    device
        .build_input_stream(
            cfg,
            move |data: &[T], info: &cpal::InputCallbackInfo| {
                let mut first = shared.first_input.lock();
                if first.is_none() {
                    let stamp = info.timestamp();
                    let age = stamp.callback.checked_duration_since(stamp.capture).unwrap_or_default();
                    *first = Instant::now().checked_sub(age);
                }
                drop(first);
                let mut rec = shared.recorded.lock();
                for frame in data.chunks_exact(channels) {
                    rec.push(frame.iter().map(|v| f32::from_sample(*v)).sum::<f32>() / channels as f32);
                }
            },
            |e| eprintln!("Error en la entrada de la medición: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

/// Mide la latencia de ida y vuelta en milisegundos con los dispositivos de `settings`. Bloquea ~2 s.
/// Mide la latencia y, si el búfer de entrada pedido no lo admitió este dispositivo (se usó el
/// tamaño por defecto en su lugar), lo avisa junto al resultado en vez de callarlo.
pub fn measure(settings: &Settings) -> Result<(f32, Option<String>), String> {
    let host = crate::audio_settings::preferred_host(settings);
    let out_dev = settings
        .output_device
        .as_deref()
        .and_then(|l| crate::audio_settings::find_device(false, l, settings))
        .or_else(|| host.default_output_device())
        .ok_or("No hay dispositivo de salida")?;
    let in_dev = settings
        .input_device
        .as_deref()
        .and_then(|l| crate::audio_settings::find_device(true, l, settings))
        .or_else(|| host.default_input_device())
        .ok_or("No hay dispositivo de entrada (en Escritorio remoto Windows no los ofrece)")?;

    let out_cfg = crate::audio_settings::output_config(&out_dev, settings)?;
    // Misma función que usará la grabación real: si el búfer pedido no lo admite la entrada,
    // aquí también se cae al tamaño por defecto, así la medición no se desvía de lo real.
    let (in_cfg, mut in_buffer_warning) = crate::audio_settings::input_config(&in_dev, settings)?;
    let (out_format, in_format) = (out_cfg.sample_format(), in_cfg.sample_format());
    let mut out_stream_cfg: cpal::StreamConfig = out_cfg.into();
    let mut in_stream_cfg: cpal::StreamConfig = in_cfg.into();
    let fixed_requested = in_buffer_warning.is_none() && settings.buffer_frames.is_some();
    if let Some(frames) = settings.buffer_frames {
        out_stream_cfg.buffer_size = cpal::BufferSize::Fixed(frames);
        if fixed_requested {
            in_stream_cfg.buffer_size = cpal::BufferSize::Fixed(frames);
        }
    }
    let in_rate = in_stream_cfg.sample_rate;

    let shared = Arc::new(Shared { emitted: Mutex::new(None), first_input: Mutex::new(None), recorded: Mutex::new(Vec::new()) });
    // Misma lista de formatos que input.rs/audio.rs: un driver ASIO real suele entregar I32 o
    // I24, no solo F32/I16, y sin esto "Medir latencia" fallaba con casi cualquier interfaz ASIO.
    let build_input = |cfg: cpal::StreamConfig| -> Result<cpal::Stream, String> {
        match in_format {
            cpal::SampleFormat::F32 => input_stream::<f32>(&in_dev, cfg, shared.clone()),
            cpal::SampleFormat::F64 => input_stream::<f64>(&in_dev, cfg, shared.clone()),
            cpal::SampleFormat::I8 => input_stream::<i8>(&in_dev, cfg, shared.clone()),
            cpal::SampleFormat::I16 => input_stream::<i16>(&in_dev, cfg, shared.clone()),
            cpal::SampleFormat::I24 => input_stream::<cpal::I24>(&in_dev, cfg, shared.clone()),
            cpal::SampleFormat::I32 => input_stream::<i32>(&in_dev, cfg, shared.clone()),
            cpal::SampleFormat::I64 => input_stream::<i64>(&in_dev, cfg, shared.clone()),
            cpal::SampleFormat::U8 => input_stream::<u8>(&in_dev, cfg, shared.clone()),
            cpal::SampleFormat::U16 => input_stream::<u16>(&in_dev, cfg, shared.clone()),
            cpal::SampleFormat::U24 => input_stream::<cpal::U24>(&in_dev, cfg, shared.clone()),
            cpal::SampleFormat::U32 => input_stream::<u32>(&in_dev, cfg, shared.clone()),
            cpal::SampleFormat::U64 => input_stream::<u64>(&in_dev, cfg, shared.clone()),
            other => Err(format!("Formato de entrada no admitido: {other:?}")),
        }
    };
    // Igual que en la grabación real: si el búfer pedido no arranca de verdad, se cae al
    // tamaño por defecto en vez de hacer fallar la medición.
    let input = match build_input(in_stream_cfg) {
        Ok(stream) => stream,
        Err(err) if fixed_requested => {
            in_stream_cfg.buffer_size = cpal::BufferSize::Default;
            in_buffer_warning = Some(format!(
                "El búfer de entrada pedido no lo admite este dispositivo ({err}); se usa el tamaño por defecto."
            ));
            build_input(in_stream_cfg)?
        }
        Err(err) => return Err(err),
    };
    let output = match out_format {
        cpal::SampleFormat::F32 => output_stream::<f32>(&out_dev, out_stream_cfg, shared.clone()),
        cpal::SampleFormat::F64 => output_stream::<f64>(&out_dev, out_stream_cfg, shared.clone()),
        cpal::SampleFormat::I8 => output_stream::<i8>(&out_dev, out_stream_cfg, shared.clone()),
        cpal::SampleFormat::I16 => output_stream::<i16>(&out_dev, out_stream_cfg, shared.clone()),
        cpal::SampleFormat::I24 => output_stream::<cpal::I24>(&out_dev, out_stream_cfg, shared.clone()),
        cpal::SampleFormat::I32 => output_stream::<i32>(&out_dev, out_stream_cfg, shared.clone()),
        cpal::SampleFormat::I64 => output_stream::<i64>(&out_dev, out_stream_cfg, shared.clone()),
        cpal::SampleFormat::U8 => output_stream::<u8>(&out_dev, out_stream_cfg, shared.clone()),
        cpal::SampleFormat::U16 => output_stream::<u16>(&out_dev, out_stream_cfg, shared.clone()),
        cpal::SampleFormat::U24 => output_stream::<cpal::U24>(&out_dev, out_stream_cfg, shared.clone()),
        cpal::SampleFormat::U32 => output_stream::<u32>(&out_dev, out_stream_cfg, shared.clone()),
        cpal::SampleFormat::U64 => output_stream::<u64>(&out_dev, out_stream_cfg, shared.clone()),
        other => Err(format!("Formato de salida no admitido: {other:?}")),
    }?;
    input.play().map_err(|e| e.to_string())?;
    output.play().map_err(|e| e.to_string())?;
    std::thread::sleep(Duration::from_secs_f32(LISTEN_SECONDS));
    drop(output);
    drop(input);

    let emitted = (*shared.emitted.lock()).ok_or("La salida no llegó a sonar")?;
    let first = (*shared.first_input.lock()).ok_or("La entrada no entregó audio")?;
    let recorded = shared.recorded.lock();
    let lag = find_delay(&burst(in_rate), &recorded).ok_or(
        "No se oyó el chasquido en la entrada. Conecta la salida a la entrada con un cable, o acerca el micrófono al altavoz, y sube el volumen.",
    )?;
    let arrived = first + Duration::from_secs_f64(lag as f64 / in_rate as f64);
    let ms = arrived.checked_duration_since(emitted).map(|d| d.as_secs_f32() * 1000.0);
    ms.filter(|ms| *ms < 1000.0)
        .ok_or_else(|| "La medida salió incoherente; repítela".to_string())
        .map(|ms| (ms, in_buffer_warning))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_burst_where_it_was_placed_even_with_noise_and_gain() {
        let click = burst(48000);
        let mut rec = vec![0.0f32; 20000];
        for (i, v) in click.iter().enumerate() {
            rec[7321 + i] = v * 0.2 + ((i * 37 % 11) as f32 - 5.0) * 0.001;
        }
        assert_eq!(find_delay(&click, &rec), Some(7321));
    }

    #[test]
    fn silence_or_too_short_recordings_give_no_answer() {
        let click = burst(48000);
        assert_eq!(find_delay(&click, &vec![0.0; 5000]), None);
        assert_eq!(find_delay(&click, &[0.0; 3]), None);
    }
}

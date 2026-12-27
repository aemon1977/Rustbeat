use crate::model::SampleBuffer;
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::Path;

#[derive(Clone, Copy)]
pub enum Depth {
    Int16,
    Int24,
    Float32,
}

#[cfg(test)]
pub fn write_wav_stereo_i16(path: &Path, sample_rate: u32, left: &[f32], right: &[f32]) -> Result<(), String> {
    write_wav(path, sample_rate, left, right, Depth::Int16)
}

pub fn write_wav(path: &Path, sample_rate: u32, left: &[f32], right: &[f32], depth: Depth) -> Result<(), String> {
    write_wav_channels(path, sample_rate, &[left, right], depth)
}

/// WAV con tantos canales como listas se pasen (todos de la misma duración que el más corto)
pub fn write_wav_channels(path: &Path, sample_rate: u32, channels: &[&[f32]], depth: Depth) -> Result<(), String> {
    let count = channels.len();
    if count == 0 || count > 256 {
        return Err("Número de canales no válido para un WAV".into());
    }
    let frames = channels.iter().map(|c| c.len()).min().unwrap_or(0);
    let (format, bytes): (u16, u32) = match depth {
        Depth::Int16 => (1, 2),
        Depth::Int24 => (1, 3),
        Depth::Float32 => (3, 4),
    };
    let block = bytes as u64 * count as u64;
    let data_bytes = frames as u64 * block;
    if data_bytes + 36 > u32::MAX as u64 {
        return Err("El WAV superaría los 4 GB: exporta menos pistas, menos duración o menos bits".into());
    }
    let (block, data_bytes) = (block as u32, data_bytes as u32);
    let file = File::create(path).map_err(|e| format!("No se pudo crear el WAV: {e}"))?;
    let mut w = BufWriter::new(file);
    let mut put = |data: &[u8]| w.write_all(data).map_err(|e| e.to_string());

    put(b"RIFF")?;
    put(&(36 + data_bytes).to_le_bytes())?;
    put(b"WAVEfmt ")?;
    put(&16u32.to_le_bytes())?;
    put(&format.to_le_bytes())?;
    put(&(count as u16).to_le_bytes())?;
    put(&sample_rate.to_le_bytes())?;
    put(&(sample_rate as u64 * block as u64).min(u32::MAX as u64).to_le_bytes()[..4])?;
    put(&(block as u16).to_le_bytes())?;
    put(&((bytes * 8) as u16).to_le_bytes())?;
    put(b"data")?;
    put(&data_bytes.to_le_bytes())?;
    for i in 0..frames {
        for channel in channels {
            let value = channel[i];
            let value = if value.is_finite() { value } else { 0.0 };
            let v = value.clamp(-1.0, 1.0);
            match depth {
                Depth::Int16 => put(&((v * 32767.0) as i16).to_le_bytes())?,
                Depth::Int24 => put(&((v * 8_388_607.0) as i32).to_le_bytes()[..3])?,
                Depth::Float32 => put(&value.to_le_bytes())?,
            }
        }
    }
    w.flush().map_err(|e| e.to_string())
}

pub fn load_wav(path: &Path) -> Result<SampleBuffer, String> {
    let mut file = File::open(path).map_err(|e| format!("No se pudo abrir el WAV: {e}"))?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).map_err(|e| e.to_string())?;

    if buf.len() < 44 || &buf[0..4] != b"RIFF" || &buf[8..12] != b"WAVE" {
        return Err("Cabecera WAV no válida".into());
    }

    let mut pos = 12usize;
    let mut audio_format = 1u16;
    let mut channels = 1u16;
    let mut sample_rate = 44100u32;
    let mut bits_per_sample = 16u16;
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= buf.len() {
        let id = &buf[pos..pos + 4];
        let size = u32::from_le_bytes(buf[pos + 4..pos + 8].try_into().unwrap()) as usize;
        pos += 8;
        let end = (pos + size).min(buf.len());
        let chunk = &buf[pos..end];

        if id == b"fmt " && chunk.len() >= 16 {
            audio_format = u16::from_le_bytes(chunk[0..2].try_into().unwrap());
            channels = u16::from_le_bytes(chunk[2..4].try_into().unwrap());
            sample_rate = u32::from_le_bytes(chunk[4..8].try_into().unwrap());
            bits_per_sample = u16::from_le_bytes(chunk[14..16].try_into().unwrap());
        } else if id == b"data" {
            data_slice = Some(chunk);
        }

        pos = end + (size & 1);
    }

    let data = data_slice.ok_or_else(|| "El WAV no contiene datos de audio".to_string())?;
    if channels == 0 || channels > 2 {
        return Err(format!("Número de canales no compatible: {channels}"));
    }

    let bytes_per_sample = (bits_per_sample / 8) as usize;
    if bytes_per_sample == 0 {
        return Err("Bits por muestra no válidos".into());
    }
    let frame_size = bytes_per_sample * channels as usize;
    let frame_count = data.len() / frame_size;

    let mut left = Vec::with_capacity(frame_count);
    let mut right = Vec::with_capacity(frame_count);

    let decode_sample = |slice: &[u8]| -> f32 {
        match (audio_format, bits_per_sample) {
            (3, 32) => f32::from_le_bytes(slice[0..4].try_into().unwrap()),
            (1, 16) => i16::from_le_bytes(slice[0..2].try_into().unwrap()) as f32 / 32768.0,
            (1, 24) => {
                let b0 = slice[0] as i32;
                let b1 = (slice[1] as i32) << 8;
                let b2 = ((slice[2] as i8) as i32) << 16;
                (b0 | b1 | b2) as f32 / 8388608.0
            }
            (1, 8) => (slice[0] as f32 - 128.0) / 128.0,
            (1, 32) => i32::from_le_bytes(slice[0..4].try_into().unwrap()) as f32 / 2147483648.0,
            _ => 0.0,
        }
    };

    for i in 0..frame_count {
        let base = i * frame_size;
        let l = decode_sample(&data[base..base + bytes_per_sample]);
        let r = if channels == 2 {
            decode_sample(&data[base + bytes_per_sample..base + 2 * bytes_per_sample])
        } else {
            l
        };
        left.push(l);
        right.push(r);
    }

    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Muestra")
        .to_string();

    Ok(SampleBuffer {
        name,
        sample_rate,
        left,
        right,
    })
}

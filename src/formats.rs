//! Importar audio (WAV/MP3/FLAC/OGG), archivos MIDI, estirado de tempo y guardado compacto de muestras.
use crate::model::{NoteEvent, PatternChannelData, ProjectState, SampleBuffer};
use crate::wav::load_wav;
use midly::num::{u15, u24, u28, u4, u7};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
use std::collections::HashMap;
use std::path::Path;

pub const AUDIO_EXTENSIONS: [&str; 10] = ["wav", "mp3", "flac", "ogg", "wv", "WAV", "MP3", "FLAC", "OGG", "WV"];

type Import = (std::path::PathBuf, Result<SampleBuffer, String>);
static IMPORTS: std::sync::Mutex<Vec<(u64, Import)>> = std::sync::Mutex::new(Vec::new());
/// Cambia al abrir otro proyecto: las importaciones en curso del anterior se descartan
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn new_project_generation() {
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// Decodifica en un hilo para no congelar la interfaz con archivos largos; el resultado se recoge con `take_imports`.
pub fn load_audio_async(path: std::path::PathBuf, ctx: egui::Context) {
    let generation = GENERATION.load(std::sync::atomic::Ordering::Relaxed);
    std::thread::spawn(move || {
        let result = load_audio(&path);
        IMPORTS.lock().unwrap_or_else(|e| e.into_inner()).push((generation, (path, result)));
        ctx.request_repaint();
    });
}

pub fn take_imports() -> Vec<Import> {
    let now = GENERATION.load(std::sync::atomic::Ordering::Relaxed);
    let all = std::mem::take(&mut *IMPORTS.lock().unwrap_or_else(|e| e.into_inner()));
    all.into_iter().filter(|(g, _)| *g == now).map(|(_, i)| i).collect()
}

pub fn load_audio(path: &Path) -> Result<SampleBuffer, String> {
    let is_wav = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav"));
    if is_wav {
        if let Ok(buf) = load_wav(path) {
            return Ok(buf);
        }
    }
    decode_with_symphonia(path).or_else(|symphonia_error| {
        decode_with_ffmpeg(path).map_err(|ffmpeg_error| {
            format!("{symphonia_error}; decodificación FFmpeg: {ffmpeg_error}")
        })
    })
}

fn decode_with_ffmpeg(path: &Path) -> Result<SampleBuffer, String> {
    let output_path = std::env::temp_dir().join(format!(
        "rustbeat-decode-{}-{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
    ));
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-i"])
        .arg(path)
        .args(["-c:a", "pcm_f32le", "-f", "wav"])
        .arg(&output_path)
        .status()
        .map_err(|e| format!("No se pudo ejecutar ffmpeg: {e}"))?;
    if !status.success() {
        let _ = std::fs::remove_file(&output_path);
        return Err(format!("ffmpeg terminó con {status}"));
    }
    let decoded = load_wav(&output_path);
    let _ = std::fs::remove_file(output_path);
    decoded
}

fn decode_with_symphonia(path: &Path) -> Result<SampleBuffer, String> {
    use symphonia::core::audio::SampleBuffer as Interleaved;
    use symphonia::core::errors::Error;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::probe::Hint;

    let file = std::fs::File::open(path).map_err(|e| format!("No se pudo abrir el audio: {e}"))?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .format(&hint, stream, &Default::default(), &Default::default())
        .map_err(|e| format!("Formato de audio no reconocido: {e}"))?
        .format;
    let track = format.default_track().ok_or("El archivo no tiene pista de audio")?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &Default::default())
        .map_err(|e| format!("Códec no compatible: {e}"))?;

    let (mut left, mut right, mut rate) = (Vec::new(), Vec::new(), 0u32);
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(format!("Error al leer el audio: {e}")),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(format!("Error al decodificar: {e}")),
        };
        let spec = *decoded.spec();
        rate = spec.rate;
        let channels = spec.channels.count().max(1);
        let weights = (channels > 2).then(|| downmix_weights(spec.channels)).flatten();
        let mut buf = Interleaved::<f32>::new(decoded.capacity() as u64, spec);
        buf.copy_interleaved_ref(decoded);
        for frame in buf.samples().chunks_exact(channels) {
            match &weights {
                Some(weights) => {
                    let (l, r) = downmix_frame(frame, weights);
                    left.push(l);
                    right.push(r);
                }
                None => {
                    left.push(frame[0]);
                    right.push(frame[if channels > 1 { 1 } else { 0 }]);
                }
            }
        }
    }
    if left.is_empty() {
        return Err("El archivo no contiene audio".into());
    }
    let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Muestra").to_string();
    Ok(SampleBuffer { name, sample_rate: rate, left, right })
}

/// Peso de cada canal de un archivo multicanal en la mezcla estéreo (izquierda, derecha), en el
/// orden de intercalado. Sigue ITU-R BS.775: frontales 1, centro y envolventes 0,707, LFE fuera; se
/// normaliza por la suma para que una mezcla a todo volumen no sature (igual que ffmpeg).
/// `None` si el diseño de canales no se reconoce por completo.
fn downmix_weights(layout: symphonia::core::audio::Channels) -> Option<Vec<(f32, f32)>> {
    use symphonia::core::audio::Channels as C;
    const K: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let mut weights = Vec::new();
    for bit in 0..32 {
        let flag = C::from_bits_truncate(1 << bit);
        if flag.is_empty() || !layout.contains(flag) {
            continue;
        }
        weights.push(match flag {
            C::FRONT_LEFT | C::FRONT_LEFT_WIDE => (1.0, 0.0),
            C::FRONT_RIGHT | C::FRONT_RIGHT_WIDE => (0.0, 1.0),
            C::FRONT_LEFT_CENTRE => (1.0, 0.0),
            C::FRONT_RIGHT_CENTRE => (0.0, 1.0),
            C::FRONT_CENTRE | C::REAR_CENTRE | C::TOP_CENTRE | C::TOP_FRONT_CENTRE | C::TOP_REAR_CENTRE => (K, K),
            C::LFE1 | C::LFE2 => (0.0, 0.0),
            C::REAR_LEFT | C::SIDE_LEFT | C::TOP_FRONT_LEFT | C::TOP_REAR_LEFT => (K, 0.0),
            C::REAR_RIGHT | C::SIDE_RIGHT | C::TOP_FRONT_RIGHT | C::TOP_REAR_RIGHT => (0.0, K),
            _ => return None,
        });
    }
    (weights.len() == layout.count()).then(|| {
        let total = weights
            .iter()
            .map(|w| w.0)
            .sum::<f32>()
            .max(weights.iter().map(|w| w.1).sum::<f32>())
            .max(f32::EPSILON);
        weights.into_iter().map(|(l, r)| (l / total, r / total)).collect()
    })
}

fn downmix_frame(frame: &[f32], weights: &[(f32, f32)]) -> (f32, f32) {
    frame.iter().zip(weights).fold((0.0, 0.0), |(l, r), (s, w)| (l + s * w.0, r + s * w.1))
}

/// Audio flotante comprimido sin pérdida; admite los formatos antiguos.
pub mod pcm_base64 {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use flate2::{Compression, write::ZlibEncoder, read::ZlibDecoder};
    use serde::{Deserialize, Deserializer, Serializer};
    use std::io::{Read, Write};

    pub fn serialize<S: Serializer>(v: &[f32], s: S) -> Result<S::Ok, S::Error> {
        let mut bytes = vec![0; v.len() * 4];
        for (i, sample) in v.iter().enumerate() {
            for (plane, byte) in sample.to_le_bytes().iter().enumerate() {
                bytes[plane * v.len() + i] = *byte;
            }
        }
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&bytes).map_err(serde::ser::Error::custom)?;
        let packed = encoder.finish().map_err(serde::ser::Error::custom)?;
        s.serialize_str(&format!("f32z1:{}:{}", v.len(), STANDARD.encode(packed)))
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored { Packed(String), Plain(Vec<f32>) }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<f32>, D::Error> {
        let s = match Stored::deserialize(d)? {
            Stored::Plain(v) => return Ok(v),
            Stored::Packed(s) => s,
        };
        if let Some(payload) = s.strip_prefix("f32z1:") {
            let (count, encoded) = payload.split_once(':')
                .ok_or_else(|| serde::de::Error::custom("Audio comprimido sin longitud"))?;
            let count: usize = count.parse().map_err(serde::de::Error::custom)?;
            let expected = count.checked_mul(4).filter(|n| *n <= 1_073_741_824)
                .ok_or_else(|| serde::de::Error::custom("Audio comprimido demasiado grande"))?;
            let compressed = STANDARD.decode(encoded).map_err(serde::de::Error::custom)?;
            let mut decoder = ZlibDecoder::new(compressed.as_slice());
            let mut bytes = Vec::new();
            (&mut decoder).take(expected as u64 + 1).read_to_end(&mut bytes)
                .map_err(serde::de::Error::custom)?;
            if bytes.len() != expected || decoder.total_in() as usize != compressed.len() {
                return Err(serde::de::Error::custom("Longitud de audio comprimido no válida"));
            }
            return Ok((0..count).map(|i| f32::from_le_bytes([
                bytes[i], bytes[count+i], bytes[2*count+i], bytes[3*count+i]
            ])).collect());
        }
        let bytes = STANDARD.decode(s).map_err(serde::de::Error::custom)?;
        if bytes.len() % 2 != 0 {
            return Err(serde::de::Error::custom("Audio PCM16 truncado"));
        }
        Ok(bytes.chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0).collect())
    }
}

/// Cambia la duración sin cambiar el tono (solapa-y-suma buscando la mejor alineación, WSOLA).
// ponytail: calidad de loop sencillo, no la de FL con élastique; para estirados > ±30% habrá artefactos.
pub fn time_stretch(src: &SampleBuffer, new_len: usize) -> SampleBuffer {
    let win = ((src.sample_rate as usize / 20).max(64)) & !1; // ~50 ms
    let hop = win / 2;
    let seek = hop / 2;
    let len = src.left.len();
    let mut left = vec![0.0f32; new_len];
    let mut right = vec![0.0f32; new_len];
    if len > win + seek && new_len > win {
        let ratio = len as f64 / new_len as f64;
        let mono = |i: usize| src.left[i] + src.right[i];
        let mut prev: Option<usize> = None;
        let mut out = 0;
        while out < new_len {
            let ideal = ((out as f64 * ratio) as usize).min(len - win - 1);
            let pos = match prev {
                None => ideal,
                Some(p) => {
                    let want = (p + hop).min(len - hop - 1);
                    let lo = ideal.saturating_sub(seek);
                    let hi = (ideal + seek).min(len - win - 1);
                    (lo..=hi)
                        .step_by(4)
                        .map(|c| (c, (0..hop).step_by(8).map(|i| mono(c + i) * mono(want + i)).sum::<f32>()))
                        .fold((ideal, f32::MIN), |best, x| if x.1 > best.1 { x } else { best })
                        .0
                }
            };
            for i in 0..win.min(new_len - out) {
                // El primer bloque no tiene solape previo: su mitad inicial va a volumen completo.
                let w = if prev.is_none() && i < hop {
                    1.0
                } else {
                    0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / win as f32).cos()
                };
                left[out + i] += src.left[pos + i] * w;
                right[out + i] += src.right[pos + i] * w;
            }
            prev = Some(pos);
            out += hop;
        }
    }
    SampleBuffer { name: src.name.clone(), sample_rate: src.sample_rate, left, right }
}

const PPQ: u32 = 96;
const TICKS_PER_STEP: f32 = (PPQ / 4) as f32;

/// Exporta el patrón activo: una pista MIDI por canal con notas.
pub fn export_midi(project: &ProjectState, path: &Path) -> Result<(), String> {
    let pattern = project.active_pattern().ok_or("No hay patrón activo")?;
    let end = |kind| TrackEvent { delta: u28::new(0), kind };
    let mut tracks = vec![vec![
        end(TrackEventKind::Meta(MetaMessage::TimeSignature(project.beats_per_bar.clamp(1, 16) as u8, 2, 24, 8))),
        end(TrackEventKind::Meta(MetaMessage::Tempo(u24::new(
            (60_000_000.0 / project.bpm.max(30.0)) as u32,
        )))),
        end(TrackEventKind::Meta(MetaMessage::EndOfTrack)),
    ]];
    for ch in &project.channels {
        let Some(data) = pattern.channels.get(&ch.id) else { continue };
        let notes: Vec<(f32, f32, i32, f32)> = if data.notes.is_empty() {
            data.steps
                .iter()
                .take(pattern.length_steps)
                .enumerate()
                .filter(|(_, s)| s.active)
                .map(|(i, s)| (i as f32, 1.0, 60 + s.pitch_offset as i32, s.velocity))
                .collect()
        } else {
            data.notes.iter().filter(|n| !n.slide).map(|n| (n.start_step, n.duration_steps, n.pitch, n.velocity)).collect()
        };
        if notes.is_empty() {
            continue;
        }
        // (tick, es_note_on, tono, velocidad): las note-off van antes en el mismo tick
        let mut events = Vec::new();
        for (start, dur, pitch, vel) in notes {
            let key = pitch.clamp(0, 127) as u8;
            let on = (start * TICKS_PER_STEP).round() as u32;
            let off = ((start + dur) * TICKS_PER_STEP).round() as u32;
            events.push((on, true, key, (vel * 127.0).round().clamp(1.0, 127.0) as u8));
            events.push((off.max(on + 1), false, key, 0));
        }
        events.sort_by_key(|e| (e.0, e.1));
        let mut last = 0;
        let mut track = vec![end(TrackEventKind::Meta(MetaMessage::TrackName(ch.name.as_bytes())))];
        for (tick, on, key, vel) in events {
            let message = if on {
                MidiMessage::NoteOn { key: u7::new(key), vel: u7::new(vel) }
            } else {
                MidiMessage::NoteOff { key: u7::new(key), vel: u7::new(0) }
            };
            track.push(TrackEvent {
                delta: u28::new(tick - last),
                kind: TrackEventKind::Midi { channel: u4::new(0), message },
            });
            last = tick;
        }
        track.push(end(TrackEventKind::Meta(MetaMessage::EndOfTrack)));
        tracks.push(track);
    }
    let smf = Smf {
        header: Header::new(Format::Parallel, Timing::Metrical(u15::new(PPQ as u16))),
        tracks,
    };
    smf.save(path).map_err(|e| e.to_string())
}

/// Importa todas las notas del archivo en el canal seleccionado del patrón activo.
pub fn import_midi(project: &mut ProjectState, path: &Path) -> Result<usize, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let smf = Smf::parse(&bytes).map_err(|e| format!("MIDI no válido: {e}"))?;
    let Timing::Metrical(ppq) = smf.header.timing else {
        return Err("MIDI con tiempo SMPTE no compatible".into());
    };
    let ticks_per_step = ppq.as_int() as f32 / 4.0;
    let mut notes = Vec::new();
    for track in &smf.tracks {
        let mut tick = 0u32;
        let mut open: HashMap<(u8, u8), (u32, u8)> = HashMap::new();
        for ev in track {
            tick += ev.delta.as_int();
            let TrackEventKind::Midi { channel, message } = ev.kind else { continue };
            let (key, vel) = match message {
                MidiMessage::NoteOn { key, vel } => (key.as_int(), vel.as_int()),
                MidiMessage::NoteOff { key, .. } => (key.as_int(), 0),
                _ => continue,
            };
            if let Some((start, v)) = open.remove(&(channel.as_int(), key)) {
                notes.push(NoteEvent {
                    id: 0,
                    pitch: key as i32,
                    start_step: start as f32 / ticks_per_step,
                    duration_steps: ((tick - start) as f32 / ticks_per_step).max(0.25),
                    velocity: v as f32 / 127.0,
                    pan: 0.0,
                    slide: false,
                });
            }
            if vel > 0 {
                open.insert((channel.as_int(), key), (tick, vel));
            }
        }
    }
    if notes.is_empty() {
        return Err("El archivo MIDI no tiene notas".into());
    }
    for n in &mut notes {
        n.id = project.alloc_id();
    }
    let count = notes.len();
    let last = notes.iter().map(|n| n.start_step + n.duration_steps).fold(0.0f32, f32::max);
    // compás del archivo, si es en negras (x/4)
    let signature = smf.tracks.iter().flatten().find_map(|e| match e.kind {
        TrackEventKind::Meta(MetaMessage::TimeSignature(beats, 2, _, _)) => Some(beats as u32),
        _ => None,
    });
    if let Some(beats) = signature {
        project.beats_per_bar = beats.clamp(1, 16);
    }
    let bar = project.steps_per_bar();
    let length = ((last / bar).ceil() as usize).max(1) * bar as usize;
    let channel_id = project.selected_channel_id.clone();
    if !project.channels.iter().any(|c| c.id == channel_id) {
        return Err("Selecciona primero un canal".into());
    }
    let pattern = project.active_pattern_mut().ok_or("No hay patrón activo")?;
    pattern.length_steps = pattern.length_steps.max(length);
    let len = pattern.length_steps;
    for data in pattern.channels.values_mut() {
        data.ensure_len(len);
    }
    pattern.channels.entry(channel_id).or_insert_with(|| PatternChannelData::new(len)).notes = notes;
    Ok(count)
}

pub const MAX_SLICES: usize = 48;

/// Inicios de golpe (en muestras): saltos bruscos de energía respecto a lo anterior.
/// `sensitivity` 0..1: más alta detecta golpes más débiles.
pub fn detect_transients(buf: &SampleBuffer, sensitivity: f32) -> Vec<u32> {
    let window = (buf.sample_rate as usize / 100).max(1); // 10 ms
    let energy: Vec<f32> = buf
        .left
        .chunks(window)
        .zip(buf.right.chunks(window))
        .map(|(l, r)| (l.iter().chain(r).map(|s| s * s).sum::<f32>() / (2 * l.len()) as f32).sqrt())
        .collect();
    let loudest = energy.iter().copied().fold(0.0f32, f32::max);
    let ratio = 3.5 - sensitivity.clamp(0.0, 1.0) * 2.3;
    let floor = loudest * (0.2 - sensitivity.clamp(0.0, 1.0) * 0.17);
    let mut starts = vec![0u32];
    for i in 1..energy.len() {
        let before = &energy[i.saturating_sub(4)..i];
        let average = before.iter().sum::<f32>() / before.len() as f32;
        let position = (i * window) as u32;
        // separación mínima de 60 ms
        let apart = position.saturating_sub(*starts.last().unwrap_or(&0)) >= window as u32 * 6;
        if energy[i] > floor && energy[i] > average * ratio && apart && starts.len() < MAX_SLICES {
            starts.push(position);
        }
    }
    starts
}

#[derive(Clone, Copy)]
pub enum AudioEdit {
    Reverse,
    Normalize,
    TrimSilence,
    FadeIn,
    FadeOut,
    /// Afinar a la escala (con `ScaleType::None`, al semitono más cercano)
    Tune(crate::model::ScaleType, i32),
}

/// Devuelve una copia editada; el original no se toca (se puede deshacer)
pub fn edit_audio(src: &SampleBuffer, edit: AudioEdit) -> SampleBuffer {
    let mut out = src.clone();
    let len = out.left.len();
    match edit {
        AudioEdit::Tune(scale, root) => return crate::pitch::tune(src, scale, root),
        AudioEdit::Reverse => {
            out.left.reverse();
            out.right.reverse();
        }
        AudioEdit::Normalize => {
            let peak = out.left.iter().chain(&out.right).fold(0.0f32, |m, v| m.max(v.abs()));
            if peak > 1e-5 {
                out.left.iter_mut().chain(out.right.iter_mut()).for_each(|v| *v *= 0.98 / peak);
            }
        }
        AudioEdit::TrimSilence => {
            let loud = |i: usize| src.left[i].abs().max(src.right[i].abs()) > 0.004;
            if let (Some(a), Some(b)) = ((0..len).find(|&i| loud(i)), (0..len).rev().find(|&i| loud(i))) {
                out.left = src.left[a..=b].to_vec();
                out.right = src.right[a..=b].to_vec();
            }
        }
        AudioEdit::FadeIn | AudioEdit::FadeOut => {
            // un cuarto de la muestra
            let fade = (len / 4).max(1);
            for i in 0..fade.min(len) {
                let at = if matches!(edit, AudioEdit::FadeIn) { i } else { len - 1 - i };
                let gain = i as f32 / fade as f32;
                out.left[at] *= gain;
                out.right[at] *= gain;
            }
        }
    }
    out
}

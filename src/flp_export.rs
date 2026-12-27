//! Exporta un proyecto de Rustbeat como un `.flp` nuevo (los que vinieron de un .flp se guardan con
//! `flp::save`, que conserva sus bytes). Escribe lo mínimo que FL Studio necesita y deja el resto por defecto:
//! tempo, compás, patrones con notas y pasos, canales con su muestra (los audios se guardan como WAV en una
//! carpeta junto al archivo), arreglo de la Playlist (patrones y clips de audio) y el inserto de cada canal.
//! Formato según los demos de FL 25.2 y la documentación de PyFLP. No se ha abierto con FL Studio.
//! Se pierde: instrumentos internos (quedan canales sin sonido), efectos, envíos, automatización y plugins.
use crate::model::*;
use std::collections::HashMap;
use std::path::Path;

const PPQ: u16 = 96;
const TICKS_PER_STEP: f32 = PPQ as f32 / 4.0;
const PATTERN_BASE: u16 = 20480;
const LAST_TRACK: u16 = 499;
const VERSION: &str = "25.2.5.5319";

/// Eventos de un canal de muestras en FL 25.2 (valores por defecto de FL); `None` = lo rellena el exportador
const CHANNEL: &[(u8, Option<&str>)] = &[
    (21, None),
    (201, None),
    (212, Some("0000000000000000ffffffff000000005000000003000000000000000000000000000000bc000000e60000000000000000000000")),
    (203, None),
    (155, Some("00000000")),
    (128, Some("5c656a00")),
    (41, Some("00")),
    (0, Some("01")),
    (209, Some("0000000000190000000000000400000090000000")),
    (138, Some("80008000")),
    (139, Some("00000100")),
    (89, Some("0000")),
    (97, Some("8000")),
    (48, Some("00")),
    (69, Some("8000")),
    (86, Some("0001")),
    (71, Some("0004")),
    (83, Some("0000")),
    (74, Some("0000")),
    (75, Some("0000")),
    (76, Some("0000")),
    (85, Some("0008")),
    (131, Some("00008000")),
    (70, Some("0000")),
    (104, None),
    (50, Some("01")),
    (219, None),
    (229, Some("0000000000320000000000000000000000000000")),
    (221, Some("00000000f401000000")),
    (215, Some("ffffffff0000000001000001ffffffff3c0000000000803f0000803f0000803f0000803f0000803f0000000001000000ffffffff000400003000000000000100a7050000000000000001000000000000000000000000000000000000010000000000000000000000000000000000000002000000feffffffffffffff000000000000000000000000000000000000f03f0000000000000000ffffffff01010000000000000000e03f")),
    (132, Some("00000000")),
    (144, Some("00000000")),
    (145, Some("02000000")),
    (32, Some("00")),
    (228, Some("64000000000000000000000000000000")),
    (228, Some("3c000000000000000000000000000000")),
    (218, Some("000000000000000064000000204e0000204e00003075000032000000204e00000000000064000000204e000000000000b680000000000000000000000000000000000000")),
    (218, Some("040000000000000064000000204e0000204e00003075000032000000204e00000000000064000000204e000000000000b68000000000000000000000000000009bffffff")),
    (218, Some("000000000000000064000000204e0000204e00003075000032000000204e00000000000064000000204e000000000000b680000000000000000000000000000000000000")),
    (218, Some("000000000000000064000000204e0000204e00003075000032000000204e00000000000064000000204e000000000000b680000000000000000000000000000000000000")),
    (218, Some("000000000000000064000000204e0000204e00003075000032000000204e00000000000064000000204e000000000000b680000000000000000000000000000000000000")),
    (143, Some("02000000")),
    (20, Some("00")),
    (196, None),
    (170, Some("ffffffff")),
    (51, Some("00")),
];

fn hex_bytes(h: &str) -> Vec<u8> {
    (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0)).collect()
}

/// Un canal de muestras como los escribe FL, con sus valores por defecto salvo lo que se pasa aquí
fn channel(out: &mut Vec<u8>, number: u16, name: &str, sample: Option<&str>, insert: usize, pan: f32, volume: f32) {
    event(out, 64, &number.to_le_bytes());
    for (id, fixed) in CHANNEL {
        match (*id, fixed) {
            (21, _) => event(out, 21, &[0]),
            (201, _) => event(out, 201, &utf16("")),
            (203, _) => text_event(out, 203, name),
            (104, _) => event(out, 104, &(insert.min(125) as u16).to_le_bytes()),
            (219, _) => event(out, 219, &levels(pan, volume)),
            (196, _) => {
                if let Some(file) = sample {
                    text_event(out, 196, file);
                }
            }
            (id, Some(hex)) => event(out, id, &hex_bytes(hex)),
            _ => {}
        }
    }
}

/// Lo que no ha podido pasar al .flp, para avisar al usuario
#[derive(Default, Debug)]
pub struct Loss {
    pub silent_channels: Vec<String>,
    pub automation_clips: usize,
    pub effects: usize,
}

impl Loss {
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if !self.silent_channels.is_empty() {
            parts.push(format!(
                "{} canal(es) con instrumento interno quedan sin sonido ({})",
                self.silent_channels.len(),
                self.silent_channels.join(", ")
            ));
        }
        if self.effects > 0 {
            parts.push(format!("{} efecto(s) del Mezclador no se exportan", self.effects));
        }
        if self.automation_clips > 0 {
            parts.push(format!("{} clip(s) de automatización no se exportan", self.automation_clips));
        }
        parts.join("; ")
    }
}

pub(crate) fn utf16(value: &str) -> Vec<u8> {
    value.encode_utf16().chain([0]).flat_map(|c| c.to_le_bytes()).collect()
}

/// Un evento: el tamaño de los datos depende del número (0-63: 1 byte, 64-127: 2, 128-191: 4, el resto lleva longitud)
fn event(out: &mut Vec<u8>, id: u8, data: &[u8]) {
    out.push(id);
    match id {
        0..=63 => debug_assert_eq!(data.len(), 1),
        64..=127 => debug_assert_eq!(data.len(), 2),
        128..=191 => debug_assert_eq!(data.len(), 4),
        _ => {
            let mut size = data.len();
            loop {
                let byte = (size & 0x7f) as u8;
                size >>= 7;
                if size == 0 {
                    out.push(byte);
                    break;
                }
                out.push(byte | 0x80);
            }
        }
    }
    out.extend_from_slice(data);
}

fn text_event(out: &mut Vec<u8>, id: u8, value: &str) {
    event(out, id, &utf16(value));
}

pub(crate) fn note_record(rack: u16, position: u32, length: u32, key: u16, pan: f32, velocity: f32, slide: bool) -> [u8; 24] {
    let mut r = [0u8; 24];
    r[0..4].copy_from_slice(&position.to_le_bytes());
    r[4..6].copy_from_slice(&(0x4000u16 | if slide { 8 } else { 0 }).to_le_bytes());
    r[6..8].copy_from_slice(&rack.to_le_bytes());
    r[8..12].copy_from_slice(&length.to_le_bytes());
    r[12..14].copy_from_slice(&key.to_le_bytes());
    r[16] = 120; // afinación fina centrada
    r[18] = 64; // release
    r[20] = (pan.clamp(-1.0, 1.0) * 64.0 + 64.0).round().clamp(0.0, 127.0) as u8;
    r[21] = (velocity.clamp(0.0, 1.0) * 128.0).round().clamp(1.0, 127.0) as u8;
    r[22] = 128;
    r[23] = 128;
    r
}

/// Registro de la Playlist de FL 25.2: 80 bytes
fn playlist_record(position: u32, item: u16, length: u32, track: usize, start_offset: f32) -> [u8; 80] {
    let mut r = [0u8; 80];
    r[0..4].copy_from_slice(&position.to_le_bytes());
    r[4..6].copy_from_slice(&PATTERN_BASE.to_le_bytes());
    r[6..8].copy_from_slice(&item.to_le_bytes());
    r[8..12].copy_from_slice(&length.to_le_bytes());
    r[12..14].copy_from_slice(&LAST_TRACK.saturating_sub(track.min(LAST_TRACK as usize) as u16).to_le_bytes());
    r[16..24].copy_from_slice(&[0x78, 0, 0x40, 0, 0x40, 0x64, 0x80, 0x80]);
    r[24..28].copy_from_slice(&start_offset.to_le_bytes());
    r[28..32].copy_from_slice(&[0xff; 4]);
    r[72..80].copy_from_slice(&1.0f64.to_le_bytes());
    r
}

/// 24 bytes de niveles del canal: panorama 0..12800 (6400 centro), volumen 0..12800 (10000 por defecto)
pub(crate) fn levels(pan: f32, volume: f32) -> [u8; 24] {
    let mut d = [0u8; 24];
    d[0..4].copy_from_slice(&((pan.clamp(-1.0, 1.0) * 6400.0 + 6400.0).round() as u32).to_le_bytes());
    d[4..8].copy_from_slice(&((volume / 0.85 * 10000.0).round().clamp(0.0, 12800.0) as u32).to_le_bytes());
    d[12..16].copy_from_slice(&1u32.to_le_bytes());
    d
}

/// Ruta que tendrá el WAV de una muestra dentro de `folder` (sin repetir nombres)
pub(crate) fn sample_path(folder: &Path, used: &mut HashMap<String, usize>, sample: &SampleBuffer) -> std::path::PathBuf {
    let mut stem = crate::export::safe_name(&sample.name);
    if stem.is_empty() {
        stem = "muestra".into();
    }
    let n = used.entry(stem.clone()).or_insert(0);
    *n += 1;
    let name = if *n == 1 { format!("{stem}.wav") } else { format!("{stem} ({n}).wav") };
    folder.join(name)
}

pub(crate) fn write_sample_wav(path: &Path, sample: &SampleBuffer) -> Result<(), String> {
    crate::wav::write_wav(path, sample.sample_rate, &sample.left, &sample.right, crate::wav::Depth::Float32)
}

fn sample_file(folder: &Path, used: &mut HashMap<String, usize>, sample: &SampleBuffer) -> Result<std::path::PathBuf, String> {
    let path = sample_path(folder, used, sample);
    write_sample_wav(&path, sample)?;
    Ok(path)
}

/// Escribe el proyecto como `.flp`. Devuelve lo que se ha perdido por el camino.
pub fn export(project: &ProjectState, path: &Path) -> Result<Loss, String> {
    let (bytes, loss) = build(project, path)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    std::fs::write(&temp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, path).map_err(|e| e.to_string())?;
    Ok(loss)
}

fn build(project: &ProjectState, path: &Path) -> Result<(Vec<u8>, Loss), String> {
    let mut loss = Loss::default();
    let folder = {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let parent = std::fs::canonicalize(parent).map_err(|e| e.to_string())?;
        parent.join(format!("{stem}_muestras"))
    };
    let mut files_used = HashMap::new();
    let mut folder_made = false;
    let mut write_sample = |sample: &SampleBuffer| -> Result<String, String> {
        if !folder_made {
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            folder_made = true;
        }
        Ok(sample_file(&folder, &mut files_used, sample)?.to_string_lossy().into_owned())
    };

    let mut e = Vec::new();
    // la versión va en ASCII, no en UTF-16
    let mut version = VERSION.as_bytes().to_vec();
    version.push(0);
    event(&mut e, 199, &version);
    event(&mut e, 159, &5319u32.to_le_bytes());
    event(&mut e, 156, &((project.bpm * 1000.0).round() as u32).to_le_bytes());
    event(&mut e, 17, &[project.beats_per_bar.clamp(1, 16) as u8]);
    event(&mut e, 18, &[4]);
    text_event(&mut e, 194, &project.name);

    // canales: los del proyecto y uno por cada audio usado en la Playlist
    let channel_number: HashMap<&str, u16> = project.channels.iter().enumerate().map(|(i, c)| (c.id.as_str(), i as u16)).collect();

    for group in ["Audio", "Automation", "Unsorted"] {
        text_event(&mut e, 231, group);
    }

    // patrones (numerados desde 1) con sus notas y pasos
    let mut pattern_number: HashMap<&str, u16> = HashMap::new();
    for (index, pattern) in project.patterns.iter().enumerate() {
        let number = index as u16 + 1;
        pattern_number.insert(pattern.id.as_str(), number);
        event(&mut e, 65, &number.to_le_bytes());
        text_event(&mut e, 193, &pattern.name);
        let mut records: Vec<u8> = Vec::new();
        for channel in &project.channels {
            let (Some(data), Some(&rack)) = (pattern.channels.get(&channel.id), channel_number.get(channel.id.as_str())) else {
                continue;
            };
            for (step, s) in data.steps.iter().enumerate().take(pattern.length_steps) {
                if s.active {
                    let key = (60 + s.pitch_offset as i32).clamp(0, 131) as u16;
                    records.extend(note_record(rack, (step as f32 * TICKS_PER_STEP).round() as u32, 0, key, s.pan, s.velocity, false));
                }
            }
            for n in &data.notes {
                let length = (n.duration_steps * TICKS_PER_STEP).round().max(1.0) as u32;
                records.extend(note_record(
                    rack,
                    (n.start_step.max(0.0) * TICKS_PER_STEP).round() as u32,
                    length,
                    n.pitch.clamp(0, 131) as u16,
                    n.pan,
                    n.velocity,
                    n.slide,
                ));
            }
        }
        // FL espera las notas ordenadas por posición
        let mut sorted: Vec<[u8; 24]> = records.chunks_exact(24).map(|r| r.try_into().unwrap()).collect();
        sorted.sort_by_key(|r| u32::from_le_bytes(r[0..4].try_into().unwrap()));
        if !sorted.is_empty() {
            event(&mut e, 224, &sorted.concat());
        }
    }

    for (index, ch) in project.channels.iter().enumerate() {
        let file = match &ch.instrument {
            ChannelInstrument::Sampler(sampler) => match project.samples.get(&sampler.sample_id) {
                Some(sample) => Some(write_sample(sample)?),
                None => None,
            },
            _ => None,
        };
        if file.is_none() {
            loss.silent_channels.push(ch.name.clone());
        }
        channel(&mut e, index as u16, &ch.name, file.as_deref(), ch.mixer_track, ch.pan, ch.volume);
    }

    // un canal más por cada audio que usa la Playlist
    let mut audio_channel: HashMap<&str, u16> = HashMap::new();
    let mut next_channel = project.channels.len() as u16;
    for clip in &project.playlist_clips {
        let ClipKind::Audio { sample_id, mixer_track } = &clip.kind else { continue };
        if audio_channel.contains_key(sample_id.as_str()) {
            continue;
        }
        let Some(sample) = project.samples.get(sample_id) else { continue };
        let file = write_sample(sample)?;
        channel(&mut e, next_channel, &sample.name, Some(&file), *mixer_track, 0.0, 0.85);
        audio_channel.insert(sample_id.as_str(), next_channel);
        next_channel += 1;
    }

    // la Playlist
    let mut records = Vec::new();
    for clip in &project.playlist_clips {
        let position = (clip.start_step.max(0.0) * TICKS_PER_STEP).round() as u32;
        let length = (clip.length_steps.max(0.25) * TICKS_PER_STEP).round() as u32;
        match &clip.kind {
            ClipKind::Pattern => {
                let Some(number) = pattern_number.get(clip.pattern_id.as_str()) else { continue };
                // el contenido empieza en negras
                let offset = clip.offset_steps / 4.0;
                records.push((position, playlist_record(position, PATTERN_BASE + number, length, clip.track_index, offset)));
            }
            ClipKind::Audio { sample_id, .. } => {
                let Some(&channel) = audio_channel.get(sample_id.as_str()) else { continue };
                // el contenido empieza en milisegundos
                let offset = clip.offset_steps * 15.0 / project.bpm.max(1.0) * 1000.0;
                records.push((position, playlist_record(position, channel, length, clip.track_index, offset)));
            }
            ClipKind::Automation { .. } => loss.automation_clips += 1,
        }
    }
    records.sort_by_key(|(position, _)| *position);
    event(&mut e, 99, &0u16.to_le_bytes());
    text_event(&mut e, 241, "Arrangement");
    if !records.is_empty() {
        event(&mut e, 233, &records.iter().flat_map(|(_, r)| r.iter().copied()).collect::<Vec<u8>>());
    }

    loss.effects = project.mixer_tracks.iter().map(|t| t.effects.len()).sum();

    let mut file = b"FLhd".to_vec();
    file.extend(6u32.to_le_bytes());
    file.extend(0u16.to_le_bytes());
    file.extend((next_channel).to_le_bytes());
    file.extend(PPQ.to_le_bytes());
    file.extend(b"FLdt");
    file.extend((e.len() as u32).to_le_bytes());
    file.extend(e);
    Ok((file, loss))
}

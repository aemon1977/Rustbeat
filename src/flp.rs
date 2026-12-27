//! Importación parcial de proyectos de FL Studio (.flp): tempo, compás, canales, notas, arreglo,
//! nombres, volumen y panorama del Mixer y audios. Importa automatización de tempo, volumen/pan
//! de canales y pistas del Mixer cuando los destinos se pueden reconocer.
//! Formato según la documentación de PyFLP, ajustado con proyectos de demostración de FL 25.2.
use crate::model::*;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

const PATTERN_BASE: u16 = 20480;

pub struct Event<'a> {
    pub index: usize,
    pub id: u8,
    pub data: &'a [u8],
    raw_start: usize,
    raw_end: usize,
}

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

/// Devuelve (PPQ, versión mayor y menor, eventos)
pub fn parse(file: &[u8]) -> Result<(u16, (u32, u32), Vec<Event<'_>>), String> {
    let bad =
        || "El archivo no es un proyecto .flp válido o usa un formato no compatible".to_string();
    if file.get(0..4) != Some(b"FLhd") || file.get(14..18) != Some(b"FLdt") {
        return Err(bad());
    }
    let ppq = u16_at(file, 12).filter(|p| *p >= 4).ok_or_else(bad)?;
    let mut version = (0, 0);
    let mut events = Vec::new();
    let mut at = 22;
    while at < file.len() {
        let raw_start = at;
        let id = file[at];
        at += 1;
        let size = match id {
            // FL 25 guarda este evento con 3 bytes aunque su número indique 4
            172 if version.0 >= 25 => 3,
            0..=63 => 1,
            64..=127 => 2,
            128..=191 => 4,
            _ => {
                let (mut size, mut shift) = (0usize, 0);
                loop {
                    let byte = *file.get(at).ok_or_else(bad)?;
                    at += 1;
                    size |= ((byte & 0x7f) as usize) << shift;
                    shift += 7;
                    if byte < 0x80 {
                        break size;
                    }
                    if shift > 28 {
                        return Err(bad());
                    }
                }
            }
        };
        let data = file.get(at..at + size).ok_or_else(bad)?;
        at += size;
        if id == 199 {
            let text = String::from_utf8_lossy(data);
            let mut parts = text
                .trim_end_matches('\0')
                .split('.')
                .map(|p| p.parse().unwrap_or(0));
            version = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        }
        events.push(Event {
            index: events.len(),
            id,
            data,
            raw_start,
            raw_end: at,
        });
    }
    Ok((ppq, version, events))
}

fn text(data: &[u8], version: (u32, u32)) -> String {
    let decoded = if version >= (11, 5) {
        String::from_utf16_lossy(
            &data
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect::<Vec<_>>(),
        )
    } else {
        String::from_utf8_lossy(data).into_owned()
    };
    decoded.trim_end_matches('\0').trim().to_string()
}

#[derive(Default)]
struct FlChannel {
    kind: u8,
    name: String,
    plugin: String,
    sample: String,
    /// inserto de destino (evento 104, comprobado con los demos de FL 25.2)
    insert: usize,
    /// (panorama 0..12800, volumen 0..12800)
    levels: Option<(i32, u32)>,
    automation_points: Vec<(f32, f32)>,
    automation_event: Option<usize>,
}

#[derive(Default)]
struct FlPattern {
    name: String,
    /// evento, índice del registro y datos originales
    notes: Vec<(usize, usize, Vec<u8>)>,
}

pub struct Report {
    pub project: ProjectState,
    pub summary: String,
    pub missing_samples: usize,
}

/// El fader de FL no es lineal: 12800 = 0 dB y 16000 = +5,6 dB.
// ponytail: curva de potencia ajustada a esos dos puntos documentados; los niveles bajos son aproximados
pub fn mixer_gain(raw: i32) -> f32 {
    (raw.max(0) as f32 / 12800.0).powf(2.89).min(1.25)
}

/// Traduce los nombres de destinos de automatización que FL guarda en los canales.
/// Los nombres desconocidos permanecen visibles como destinos sin asignar.
fn fl_automation_target(
    label: &str,
    channels: &BTreeMap<u16, FlChannel>,
    channel_ids: &HashMap<u16, String>,
    project: &ProjectState,
) -> AutoTarget {
    let normalized = label.trim();
    if normalized.eq_ignore_ascii_case("Balance - Master - Volume")
        || normalized.eq_ignore_ascii_case("Master - Volume")
    {
        return AutoTarget::MasterVolume;
    }
    if normalized.eq_ignore_ascii_case("Tempo") {
        return AutoTarget::Tempo;
    }
    let lower = normalized.to_lowercase();
    for (prefix, volume) in [("volume - ", true), ("pan - ", false)] {
        if let Some(track_name) = lower.strip_prefix(prefix) {
            let track_name = track_name.trim();
            if track_name.eq_ignore_ascii_case("master") {
                return if volume {
                    AutoTarget::MasterVolume
                } else {
                    AutoTarget::Unmapped {
                        label: normalized.into(),
                    }
                };
            }
            if let Some((index, _)) = project
                .mixer_tracks
                .iter()
                .enumerate()
                .find(|(_, track)| track.name.eq_ignore_ascii_case(track_name))
            {
                return if volume {
                    AutoTarget::MixerVolume(index)
                } else {
                    AutoTarget::MixerPan(index)
                };
            }
        }
    }
    // FL nombra canales como "Kick - Volume" y "Kick - Pan".
    for (suffix, volume) in [(" - volume", true), (" - pan", false)] {
        if let Some(channel_name) = lower.strip_suffix(suffix) {
            if let Some((fl_id, _)) = channels
                .iter()
                .find(|(_, ch)| ch.kind != 5 && ch.name.eq_ignore_ascii_case(channel_name.trim()))
            {
                if let Some(id) = channel_ids.get(fl_id) {
                    return if volume {
                        AutoTarget::ChannelVolume(id.clone())
                    } else {
                        AutoTarget::ChannelPan(id.clone())
                    };
                }
            }
        }
    }
    AutoTarget::Unmapped {
        label: normalized.to_string(),
    }
}

/// El tamaño del registro de la Playlist cambia entre versiones: el primero que encaja en todos
fn playlist_record_size(data: &[u8]) -> Option<usize> {
    (32..=128).step_by(4).find(|&size| {
        data.len() % size == 0
            && data
                .chunks_exact(size)
                .all(|r| u16_at(r, 4) == Some(PATTERN_BASE))
    })
}

/// Tope de archivos y carpetas visitados: elegir la carpeta personal no congela la importación
const MAX_VISITED: usize = 100_000;

/// Audios por nombre en minúsculas. Se recorre el disco una sola vez; gana lo más cercano.
pub fn index_audio(roots: &[(&Path, u32)], limit: usize) -> HashMap<String, std::path::PathBuf> {
    let mut index = HashMap::new();
    let mut visited = 0;
    for &(root, depth) in roots {
        let mut queue = std::collections::VecDeque::from([(root.to_path_buf(), depth)]);
        while let Some((folder, depth)) = queue.pop_front() {
            for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                visited += 1;
                if visited > limit {
                    return index;
                }
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if name.starts_with('.') {
                    continue;
                }
                // sin seguir enlaces a carpetas: evita ciclos
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    if depth > 0 {
                        queue.push_back((entry.path(), depth - 1));
                    }
                } else if crate::formats::AUDIO_EXTENSIONS
                    .iter()
                    .any(|e| name.ends_with(&format!(".{}", e.to_lowercase())))
                {
                    index.entry(name).or_insert_with(|| entry.path());
                }
            }
        }
    }
    index
}

fn find_sample(
    index: &HashMap<String, std::path::PathBuf>,
    windows_path: &str,
) -> Option<std::path::PathBuf> {
    let wanted = windows_path
        .rsplit(['\\', '/'])
        .next()
        .filter(|n| !n.is_empty())?;
    index.get(&wanted.to_lowercase()).cloned()
}

/// Instrumento de sustitución según el nombre: batería si suena a percusión, si no un 3xOsc
fn placeholder(project: &mut ProjectState, name: &str) -> String {
    let lower = name.to_lowercase();
    let drum = [
        ("kick", DrumType::KickPunch),
        ("snare", DrumType::SnareTrap),
        ("clap", DrumType::Clap),
        ("hat", DrumType::HatClosed),
        ("crash", DrumType::Crash),
        ("cymbal", DrumType::Crash),
        ("tom", DrumType::Tom),
        ("rim", DrumType::Rim),
    ]
    .iter()
    .find(|(word, _)| {
        lower
            .split(|c: char| !c.is_alphabetic())
            .any(|w| w.starts_with(word))
    })
    .map(|(_, d)| *d);
    match drum {
        Some(d) => project.add_channel_drum(d),
        None if lower.contains("bass") || lower.contains("sub") => {
            project.add_channel_synth("3xOsc Sub")
        }
        None => project.add_channel_synth("Pluck Bell"),
    }
}

pub fn import(
    file: &[u8],
    folder: &Path,
    samples: Option<&Path>,
    name: &str,
) -> Result<Report, String> {
    let (ppq, version, events) = parse(file)?;
    let ticks_per_step = ppq as f32 / 4.0;

    let mut channels: BTreeMap<u16, FlChannel> = BTreeMap::new();
    let mut patterns: BTreeMap<u16, FlPattern> = BTreeMap::new();
    let (mut channel, mut pattern) = (None::<u16>, None::<u16>);
    let (mut tempo, mut beats, mut denominator) = (None, 4u32, 4u32);
    let (mut playlist, mut playlist_parts, mut track_names) = (Vec::new(), Vec::new(), Vec::new());
    let (mut tracks_seen, mut arrangements, mut playlist_started) = (0usize, 0usize, false);
    // el evento 147 separa los insertos: el primer grupo es el Maestro
    let mut insert_group = 0usize;
    let mut insert_names: Vec<(usize, String)> = Vec::new();
    // (inserto, parámetro, valor) con parámetro 192 = volumen y 193 = panorama
    let mut insert_params: Vec<(usize, u8, i32)> = Vec::new();
    // enrutado de cada inserto (evento 235: un byte por destino, 0 = Master) y niveles de envío
    // (parámetros 64..191 = 64 + destino)
    let mut insert_routes: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut send_levels: HashMap<(usize, usize), i32> = HashMap::new();

    for event in &events {
        let d = event.data;
        match event.id {
            156 => tempo = u32_at(d, 0).map(|v| v as f32 / 1000.0),
            17 => beats = d[0] as u32,
            18 => denominator = d[0] as u32,
            64 => {
                channel = u16_at(d, 0);
                if let Some(id) = channel {
                    channels.entry(id).or_default();
                }
            }
            // a partir de aquí los mismos números describen el Mixer
            236 => channel = None,
            147 => insert_group += 1,
            204 => insert_names.push((insert_group, text(d, version))),
            235 => insert_routes.push((
                insert_group,
                d.iter().enumerate().filter(|(_, b)| **b != 0).map(|(i, _)| i).collect(),
            )),
            225 => {
                for record in d.chunks_exact(12) {
                    let (Some(place), Some(value)) = (u16_at(record, 6), u32_at(record, 8)) else {
                        continue;
                    };
                    // el inserto va en los bits altos y empieza en 64
                    if let Some(insert) = (((place >> 6) & 0x7f) as usize).checked_sub(64) {
                        if matches!(record[4], 192 | 193) {
                            insert_params.push((insert, record[4], value as i32));
                        } else if (64..192).contains(&record[4]) {
                            send_levels.insert((insert, record[4] as usize - 64), value as i32);
                        }
                    }
                }
            }
            234 => {
                if let Some(c) = channel.and_then(|id| channels.get_mut(&id)) {
                    if c.kind == 5 && d.len() >= 21 {
                        let count = u32_at(d, 17).unwrap_or(0) as usize;
                        let count = count.min(d.len().saturating_sub(21) / 24);
                        let mut position = 0.0f64;
                        for point in d[21..21 + count * 24].chunks_exact(24) {
                            let delta = f64::from_le_bytes(point[0..8].try_into().unwrap());
                            let value = f64::from_le_bytes(point[8..16].try_into().unwrap());
                            position += delta;
                            if position.is_finite() && value.is_finite() {
                                c.automation_points
                                    .push((position as f32, value.clamp(0.0, 1.0) as f32));
                            }
                        }
                        c.automation_event = Some(event.index);
                    }
                }
            }
            21 | 104 | 192 | 196 | 201 | 203 | 219 => {
                if let Some(c) = channel.and_then(|id| channels.get_mut(&id)) {
                    match event.id {
                        21 => c.kind = d[0],
                        203 => c.name = text(d, version),
                        192 if c.name.is_empty() => c.name = text(d, version),
                        201 => c.plugin = text(d, version),
                        196 => c.sample = text(d, version),
                        104 => c.insert = u16_at(d, 0).unwrap_or(0) as usize,
                        219 => {
                            c.levels = u32_at(d, 0)
                                .zip(u32_at(d, 4))
                                .map(|(pan, vol)| (pan as i32, vol))
                        }
                        _ => {}
                    }
                }
            }
            65 => {
                pattern = u16_at(d, 0);
                if let Some(id) = pattern {
                    patterns.entry(id).or_default();
                }
            }
            193 | 224 => {
                if let Some(p) = pattern.and_then(|id| patterns.get_mut(&id)) {
                    if event.id == 193 {
                        p.name = text(d, version);
                    } else {
                        p.notes.extend(
                            d.chunks_exact(24)
                                .enumerate()
                                .map(|(index, record)| (event.index, index, record.to_vec())),
                        );
                    }
                }
            }
            // Conserva el primer arreglo y evita concatenar los arreglos alternativos.
            99 => arrangements += 1,
            233 if arrangements <= 1 => {
                playlist_started = true;
                playlist_parts.push((event.index, d));
                playlist.extend_from_slice(d);
            }
            238 if arrangements <= 1 => tracks_seen += 1,
            239 if arrangements <= 1 && playlist_started && tracks_seen > 0 => {
                track_names.push((tracks_seen - 1, text(d, version)))
            }
            _ => {}
        }
    }

    let mut project = ProjectState::new_empty();
    project.name = name.to_string();
    project.channels.clear();
    project.patterns.clear();
    project.playlist_clips.clear();
    project.samples.clear();
    project.mixer_tracks = ProjectState::default_mixer_tracks();
    project.bpm = tempo.unwrap_or(130.0).clamp(30.0, 400.0);
    if denominator == 4 {
        project.beats_per_bar = beats.clamp(1, 16);
    }
    for (index, track_name) in track_names {
        if let Some(track) = project
            .playlist_tracks
            .get_mut(index)
            .filter(|_| !track_name.is_empty())
        {
            track.name = track_name;
        }
    }

    let mut roots = vec![(folder, 3)];
    roots.extend(samples.map(|dir| (dir, 8)));
    let sounds = if channels.values().any(|c| !c.sample.is_empty()) {
        index_audio(&roots, MAX_VISITED)
    } else {
        HashMap::new()
    };

    // canales de sonido; los canales de automatización se convierten en clips después
    let mut channel_ids: HashMap<u16, String> = HashMap::new();
    let mut audio: HashMap<u16, String> = HashMap::new();
    let mut flp_channels = HashMap::new();
    let mut missing_samples = 0;
    for (id, source) in channels.iter().filter(|(_, c)| c.kind != 5) {
        let label = [&source.name, &source.plugin]
            .into_iter()
            .find(|n| !n.is_empty())
            .cloned()
            .unwrap_or_else(|| format!("Canal {}", id + 1));
        let loaded = (!source.sample.is_empty())
            .then(|| find_sample(&sounds, &source.sample))
            .flatten()
            .and_then(|path| crate::formats::load_audio(&path).ok());
        let new_id = match loaded {
            Some(buffer) => {
                let sample_id = format!("flp_{id}");
                audio.insert(*id, sample_id.clone());
                project.add_channel_sampler(sample_id, std::sync::Arc::new(buffer))
            }
            None => {
                missing_samples += usize::from(!source.sample.is_empty());
                if source.sample.is_empty() {
                    placeholder(&mut project, &label)
                } else {
                    let sample_id = format!("flp_{id}");
                    audio.insert(*id, sample_id.clone());
                    project.add_channel_sampler(
                        sample_id,
                        std::sync::Arc::new(SampleBuffer {
                            name: format!("{} (audio pendiente)", label),
                            sample_rate: 44100,
                            left: vec![0.0],
                            right: vec![0.0],
                        }),
                    )
                }
            }
        };
        if let Some(c) = project.channels.iter_mut().find(|c| c.id == new_id) {
            c.name = label;
            c.mixer_track = source.insert.min(MAX_INSERT);
            if let Some((pan, volume)) = source.levels {
                // 6400 = centro; 10000 = volumen por defecto
                c.pan = ((pan as f32 - 6400.0) / 6400.0).clamp(-1.0, 1.0);
                c.volume = (volume as f32 / 10000.0 * 0.85).clamp(0.0, 1.2);
            }
        }
        flp_channels.insert(new_id.clone(), *id);
        channel_ids.insert(*id, new_id);
    }

    // el alta de canales renombra insertos: se parte de cero y se aplican los del .flp
    project.mixer_tracks = ProjectState::default_mixer_tracks();
    let mut mixer_named = 0;
    for (index, label) in insert_names {
        if let Some(track) = project
            .mixer_tracks
            .get_mut(index)
            .filter(|_| !label.is_empty())
        {
            track.name = label;
            mixer_named += 1;
        }
    }
    for (index, parameter, value) in insert_params {
        if let Some(track) = project.mixer_tracks.get_mut(index) {
            if parameter == 192 {
                track.volume = mixer_gain(value);
            } else {
                track.pan = (value as f32 / 6400.0).clamp(-1.0, 1.0);
            }
        }
    }

    // envíos entre insertos: solo si el inserto marca algún destino se toca su salida al Master
    let mut sends = 0;
    for (source, targets) in &insert_routes {
        if *source == 0 || targets.is_empty() || *source >= project.mixer_tracks.len() {
            continue;
        }
        project.mixer_tracks[*source].route_to_master = targets.contains(&0);
        let count = project.mixer_tracks.len();
        for &target in targets.iter().filter(|&&t| t > 0 && t < count) {
            let level = send_levels.get(&(*source, target)).map_or(1.0, |&raw| mixer_gain(raw));
            project.mixer_tracks[*source].sends.push((target, level));
            sends += 1;
        }
    }

    let automation: HashMap<u16, (AutoTarget, Vec<(f32, f32)>)> = channels
        .iter()
        .filter(|(_, c)| c.kind == 5)
        .map(|(id, c)| {
            let target = fl_automation_target(&c.name, &channels, &channel_ids, &project);
            (
                *id,
                (
                    target,
                    c.automation_points
                        .iter()
                        .map(|(step, value)| (*step / ticks_per_step, *value))
                        .collect(),
                ),
            )
        })
        .collect();

    // un fader a cero que FL mueve con una automatización no reconocida quedaría mudo
    let mut unmuted = 0;
    for track in project.mixer_tracks.iter_mut().filter(|t| t.volume == 0.0) {
        let automation = format!("{} - Volume", track.name);
        if channels
            .values()
            .any(|c| c.kind == 5 && c.name.eq_ignore_ascii_case(&automation))
        {
            track.volume = 1.0;
            unmuted += 1;
        }
    }

    // patrones y notas
    let bar = project.steps_per_bar();
    let mut pattern_ids: HashMap<u16, (String, f32)> = HashMap::new();
    let mut flp_patterns = HashMap::new();
    let mut flp_notes = HashMap::new();
    let mut note_count = 0;
    for (number, source) in &patterns {
        let mut per_channel: HashMap<String, Vec<NoteEvent>> = HashMap::new();
        let mut end = 0.0f32;
        for (event_index, record_index, record) in &source.notes {
            let (Some(position), Some(flags), Some(rack), Some(length), Some(key)) = (
                u32_at(record, 0),
                u16_at(record, 4),
                u16_at(record, 6),
                u32_at(record, 8),
                u16_at(record, 12),
            ) else {
                continue;
            };
            let Some(target) = channel_ids.get(&rack) else {
                continue;
            };
            let start = position as f32 / ticks_per_step;
            // longitud 0 = golpe de la rejilla de pasos
            let duration = if length == 0 {
                1.0
            } else {
                (length as f32 / ticks_per_step).max(0.25)
            };
            if start > 4096.0 {
                continue;
            }
            project.next_id += 1;
            note_count += 1;
            end = end.max(start + duration);
            let note_id = project.next_id;
            per_channel
                .entry(target.clone())
                .or_default()
                .push(NoteEvent {
                    id: note_id,
                    pitch: (key as i32).min(127),
                    start_step: start,
                    duration_steps: duration,
                    velocity: (record[21] as f32 / 128.0).clamp(0.05, 1.0),
                    pan: ((record[20] as f32 - 64.0) / 64.0).clamp(-1.0, 1.0),
                    slide: flags & 8 != 0,
                });
            flp_notes.insert(
                note_id,
                FlpNoteRef {
                    event_index: *event_index,
                    record_index: *record_index,
                    channel: rack,
                },
            );
        }
        let length = (((end / bar).ceil().max(1.0)) * bar) as usize;
        let id = format!("pat_flp_{number}");
        let data = project
            .channels
            .iter()
            .map(|c| {
                let mut data = PatternChannelData::new(length);
                data.notes = per_channel.remove(&c.id).unwrap_or_default();
                (c.id.clone(), data)
            })
            .collect();
        let label = if source.name.is_empty() {
            format!("Patrón {number}")
        } else {
            source.name.clone()
        };
        let colors = [
            [255, 140, 40],
            [78, 168, 222],
            [110, 210, 140],
            [185, 125, 230],
            [235, 165, 65],
        ];
        project.patterns.push(Pattern {
            id: id.clone(),
            name: label,
            color: colors[*number as usize % colors.len()],
            length_steps: length,
            channels: data,
        });
        pattern_ids.insert(*number, (id, length as f32));
        flp_patterns.insert(project.patterns.last().unwrap().id.clone(), *number);
    }
    if project.patterns.is_empty() {
        project.active_pattern_id.clear();
        project.add_pattern();
    }
    project.active_pattern_id = project.patterns[0].id.clone();
    if let Some(first) = project.channels.first() {
        project.selected_channel_id = first.id.clone();
    }

    // arreglo
    let (mut clips, skipped) = (0, 0);
    let mut flp_clips = HashMap::new();
    if !playlist.is_empty() {
        let size = playlist_record_size(&playlist)
            .ok_or("La Playlist de este .flp usa un formato desconocido")?;
        let mut record_refs = Vec::new();
        for (event_index, data) in &playlist_parts {
            for (record_index, _) in data.chunks_exact(size).enumerate() {
                record_refs.push((*event_index, record_index));
            }
        }
        let last_track: u32 = if version >= (12, 9) { 499 } else { 198 };
        for (flat_index, record) in playlist.chunks_exact(size).enumerate() {
            let Some(&(event_index, record_index)) = record_refs.get(flat_index) else {
                continue;
            };
            let (Some(position), Some(item), Some(length), Some(reversed)) = (
                u32_at(record, 0),
                u16_at(record, 6),
                u32_at(record, 8),
                u16_at(record, 12),
            ) else {
                continue;
            };
            let track =
                (last_track.saturating_sub(reversed as u32) as usize).min(PLAYLIST_TRACKS - 1);
            let start = position as f32 / ticks_per_step;
            let steps = (length as f32 / ticks_per_step).max(1.0);
            let is_pattern = item > PATTERN_BASE;
            // inicio del contenido: en milisegundos para audio, en negras para patrones
            let raw_offset = u32_at(record, 24).map_or(0.0, f32::from_bits);
            let offset_steps = if raw_offset.is_finite() && raw_offset > 0.0 {
                if is_pattern {
                    raw_offset * 4.0
                } else {
                    raw_offset / 1000.0 * project.bpm / 15.0
                }
            } else {
                0.0
            };
            let (pattern_id, kind, automation_channel) = if is_pattern {
                match pattern_ids.get(&(item - PATTERN_BASE)) {
                    Some((id, _)) => (id.clone(), ClipKind::Pattern, None),
                    None => {
                        let missing_number = item - PATTERN_BASE;
                        let fallback_id = format!("pat_flp_missing_{missing_number}");
                        let fallback_length = steps.max(1.0).ceil() as usize;
                        let channels = project
                            .channels
                            .iter()
                            .map(|channel| {
                                (channel.id.clone(), PatternChannelData::new(fallback_length))
                            })
                            .collect();
                        project.patterns.push(Pattern {
                            id: fallback_id.clone(),
                            name: format!("Patrón FLP {missing_number} (vacío)"),
                            color: [130, 130, 145],
                            length_steps: fallback_length,
                            channels,
                        });
                        pattern_ids.insert(
                            missing_number,
                            (fallback_id.clone(), fallback_length as f32),
                        );
                        (fallback_id, ClipKind::Pattern, None)
                    }
                }
            } else {
                match audio.get(&item) {
                    Some(sample_id) => {
                        let mixer_track =
                            channels.get(&item).map_or(0, |c| c.insert.min(MAX_INSERT));
                        (
                            String::new(),
                            ClipKind::Audio {
                                sample_id: sample_id.clone(),
                                mixer_track,
                            },
                            None,
                        )
                    }
                    None if automation.contains_key(&item) => {
                        let (target, points) = &automation[&item];
                        (
                            String::new(),
                            ClipKind::Automation {
                                target: target.clone(),
                                points: points.clone(),
                            },
                            Some(item),
                        )
                    }
                    None => {
                        let sample_id = format!("flp_clip_{item}");
                        let channel_id = project.add_channel_sampler(
                            sample_id.clone(),
                            std::sync::Arc::new(SampleBuffer {
                                name: format!("Audio FLP {item} (pendiente)"),
                                sample_rate: 44100,
                                left: vec![0.0],
                                right: vec![0.0],
                            }),
                        );
                        if let Some(channel) =
                            project.channels.iter_mut().find(|c| c.id == channel_id)
                        {
                            channel.mixer_track = 0;
                        }
                        audio.insert(item, sample_id.clone());
                        missing_samples += 1;
                        (
                            String::new(),
                            ClipKind::Audio {
                                sample_id,
                                mixer_track: 0,
                            },
                            None,
                        )
                    }
                }
            };
            let id = project.alloc_id();
            clips += 1;
            project.playlist_clips.push(PlaylistClip {
                id,
                pattern_id,
                track_index: track,
                start_step: start,
                length_steps: steps,
                kind,
                offset_steps,
                muted: false,
                fade_in: 0.0,
                fade_out: 0.0,
                gain_db: 0.0,
                take_group: 0,
                automation_curve: crate::model::AutomationCurve::Linear,
            });
            flp_clips.insert(
                id,
                FlpClipRef {
                    event_index,
                    record_index,
                    record_size: size,
                    item,
                    automation_channel,
                },
            );
        }
    }
    project.loop_mode = if clips > 0 {
        LoopMode::Song
    } else {
        LoopMode::Pattern
    };

    let automation_clips = project
        .playlist_clips
        .iter()
        .filter(|clip| matches!(clip.kind, ClipKind::Automation { .. }))
        .count();
    let summary = format!(
        "FL {}.{}: {} canales, {} patrones, {note_count} notas, {clips} clips ({automation_clips} de automatización) y {mixer_named} pistas de Mixer con nombre. Clips omitidos: {skipped}; audios pendientes: {missing_samples}. {sends} envíos entre inserciones importados (el nivel de un envío sin valor guardado se toma como 100 %). Instrumentos y efectos no se importan. Los volúmenes son aproximados; {unmuted} pistas que FL abría con automatización se dejan a volumen normal.",
        version.0,
        version.1,
        channel_ids.len(),
        pattern_ids.len()
    );
    let baseline = serde_json::to_string(&project).map_err(|e| e.to_string())?;
    let automation_events = channels
        .iter()
        .filter_map(|(id, channel)| channel.automation_event.map(|event| (*id, event)))
        .collect();
    project.flp_source = Some(FlpSource {
        original: file.to_vec(),
        baseline,
        ppq,
        version,
        channels: flp_channels,
        patterns: flp_patterns,
        notes: flp_notes,
        clips: flp_clips,
        automation_events,
    });
    Ok(Report {
        project,
        summary,
        missing_samples,
    })
}

fn encode_text(value: &str, version: (u32, u32)) -> Vec<u8> {
    if version >= (11, 5) {
        value
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    } else {
        let mut data = value.as_bytes().to_vec();
        data.push(0);
        data
    }
}

fn encode_event(id: u8, data: &[u8]) -> Vec<u8> {
    let mut encoded = Vec::with_capacity(data.len() + 6);
    encoded.push(id);
    if id >= 192 {
        let mut length = data.len();
        while length >= 0x80 {
            encoded.push((length as u8 & 0x7f) | 0x80);
            length >>= 7;
        }
        encoded.push(length as u8);
    }
    encoded.extend_from_slice(data);
    encoded
}

fn replace_data(events: &[Event<'_>], frames: &mut [Vec<u8>], index: usize, data: Vec<u8>) -> Result<(), String> {
    let event = events
        .get(index)
        .ok_or_else(|| format!("Falta el evento FLP {index}"))?;
    frames[index] = encode_event(event.id, &data);
    Ok(())
}

fn baseline_project(source: &FlpSource) -> Result<ProjectState, String> {
    serde_json::from_str(&source.baseline).map_err(|e| format!("Metadatos FLP no válidos: {e}"))
}

fn project_note_map(project: &ProjectState) -> HashMap<u64, (&str, &str, &NoteEvent)> {
    let mut notes = HashMap::new();
    for pattern in &project.patterns {
        for (channel, data) in &pattern.channels {
            for note in &data.notes {
                notes.insert(note.id, (pattern.id.as_str(), channel.as_str(), note));
            }
        }
    }
    notes
}

/// Patrones del proyecto que no vienen del .flp, con el número que tendrán en el archivo
fn new_pattern_numbers<'a>(source: &FlpSource, project: &'a ProjectState) -> Vec<(&'a Pattern, u16)> {
    const MISSING: &str = "pat_flp_missing_";
    let mut next = source.patterns.values().copied().max().unwrap_or(0);
    for pattern in &project.patterns {
        if let Some(n) = pattern.id.strip_prefix(MISSING).and_then(|n| n.parse::<u16>().ok()) {
            next = next.max(n);
        }
    }
    project
        .patterns
        .iter()
        .filter(|p| !source.patterns.contains_key(&p.id) && !p.id.starts_with(MISSING))
        .map(|p| {
            next += 1;
            (p, next)
        })
        .collect()
}

fn validate_changes(source: &FlpSource, project: &ProjectState) -> Result<ProjectState, String> {
    let baseline = baseline_project(source)?;
    let mut allowed = baseline.clone();
    allowed.bpm = project.bpm;
    allowed.beats_per_bar = project.beats_per_bar;

    for (id, source_id) in &source.channels {
        let Some(current) = project.channels.iter().find(|channel| &channel.id == id) else {
            return Err("No se pueden eliminar canales importados de un .flp".into());
        };
        let Some(permitted) = allowed.channels.iter_mut().find(|channel| &channel.id == id) else {
            return Err(format!("Falta el canal FLP {source_id} en los metadatos de edición"));
        };
        permitted.name = current.name.clone();
        permitted.volume = current.volume;
        permitted.pan = current.pan;
        permitted.mixer_track = current.mixer_track;
    }

    for (id, source_id) in &source.patterns {
        let Some(current) = project.patterns.iter().find(|pattern| &pattern.id == id) else {
            return Err(format!("No se puede eliminar el patrón FLP {source_id}"));
        };
        let Some(permitted) = allowed.patterns.iter_mut().find(|pattern| &pattern.id == id) else {
            return Err(format!("Falta el patrón FLP {source_id} en los metadatos de edición"));
        };
        permitted.name = current.name.clone();
        for (channel_id, source_channel) in &current.channels {
            if let Some(permitted_channel) = permitted.channels.get_mut(channel_id) {
                permitted_channel.notes = source_channel.notes.clone();
            }
        }
    }

    // Canales nuevos: solo de muestras (los instrumentos internos no existen en un .flp)
    let new_channels: Vec<&Channel> =
        project.channels.iter().filter(|c| !source.channels.contains_key(&c.id)).collect();
    for channel in &new_channels {
        match &channel.instrument {
            ChannelInstrument::Sampler(sampler) if project.samples.contains_key(&sampler.sample_id) => {
                allowed.samples.insert(sampler.sample_id.clone(), project.samples[&sampler.sample_id].clone());
            }
            _ => {
                return Err(format!(
                    "El canal «{}» usa un instrumento que un .flp no puede guardar: solo se añaden canales de muestras. Guarda como .flrs.",
                    channel.name
                ));
            }
        }
    }
    // Al crear un canal de muestras la aplicación nombra y colorea un inserto con su nombre: el nombre
    // se guarda con el inserto; el color no (el .flp lo guarda en un evento que no sé escribir).
    for index in 0..project.mixer_tracks.len().min(allowed.mixer_tracks.len()) {
        if new_channels.iter().any(|c| c.name == project.mixer_tracks[index].name) {
            allowed.mixer_tracks[index].color = project.mixer_tracks[index].color;
        }
    }
    allowed.channels = project
        .channels
        .iter()
        .map(|channel| {
            allowed
                .channels
                .iter()
                .find(|c| c.id == channel.id)
                .cloned()
                .unwrap_or_else(|| channel.clone())
        })
        .collect();
    for pattern in allowed.patterns.iter_mut() {
        // el canal nuevo aparece también en los patrones ya existentes, con sus notas y sin pasos
        if let Some(current) = project.patterns.iter().find(|p| p.id == pattern.id) {
            for channel in &new_channels {
                if let Some(data) = current.channels.get(&channel.id) {
                    let mut data = data.clone();
                    data.steps = PatternChannelData::new(data.steps.len()).steps;
                    pattern.channels.insert(channel.id.clone(), data);
                }
            }
        }
    }

    // Patrones nuevos: se admiten con notas (los pasos de la rejilla no) en canales que ya existían.
    let new_patterns = new_pattern_numbers(source, project);
    allowed.patterns = project
        .patterns
        .iter()
        .map(|pattern| {
            if let Some(existing) = allowed.patterns.iter().find(|p| p.id == pattern.id) {
                return existing.clone();
            }
            let mut permitted = pattern.clone();
            for data in permitted.channels.values_mut() {
                data.steps = PatternChannelData::new(data.steps.len()).steps;
            }
            permitted
        })
        .collect();

    // Quitar clips de patrón/audio y añadir clips de patrón sí se puede representar;
    // los de automatización dejan su canal en el archivo, así que se conservan.
    let mut clips = Vec::new();
    for current in &project.playlist_clips {
        if source.clips.contains_key(&current.id) {
            let Some(mut permitted) =
                baseline.playlist_clips.iter().find(|clip| clip.id == current.id).cloned()
            else {
                return Err("Falta un clip original en los metadatos de edición".into());
            };
            permitted.start_step = current.start_step;
            permitted.length_steps = current.length_steps;
            permitted.track_index = current.track_index;
            permitted.offset_steps = current.offset_steps;
            permitted.kind = current.kind.clone();
            clips.push(permitted);
        } else {
            if current.kind != ClipKind::Pattern
                || !(source.patterns.contains_key(&current.pattern_id)
                    || new_patterns.iter().any(|(p, _)| p.id == current.pattern_id))
            {
                return Err("Solo se pueden añadir clips de patrón del propio .flp".into());
            }
            let mut permitted = current.clone();
            permitted.muted = false;
            permitted.fade_in = 0.0;
            permitted.fade_out = 0.0;
            permitted.gain_db = 0.0;
            permitted.take_group = 0;
            permitted.automation_curve = Default::default();
            clips.push(permitted);
        }
    }
    for (clip_id, source_ref) in &source.clips {
        if source_ref.automation_channel.is_some()
            && !project.playlist_clips.iter().any(|clip| clip.id == *clip_id)
        {
            return Err("No se puede eliminar un clip de automatización de un .flp importado".into());
        }
    }
    allowed.playlist_clips = clips;

    for index in 0..project.mixer_tracks.len().min(allowed.mixer_tracks.len()) {
        allowed.mixer_tracks[index].name = project.mixer_tracks[index].name.clone();
        allowed.mixer_tracks[index].volume = project.mixer_tracks[index].volume;
        allowed.mixer_tracks[index].pan = project.mixer_tracks[index].pan;
    }

    if !allowed.same_content(project) {
        return Err(
            "El proyecto contiene cambios que todavía no se pueden representar sin perder datos de FL Studio. Guarda como .flrs o revierte plugins, efectos, mute/solo, ruteo, fundidos, estructura nueva o metadatos.".into(),
        );
    }
    Ok(baseline)
}

/// Resultado de preparar el guardado: datos nuevos de cada evento, eventos nuevos que insertar tras
/// un evento, muestras (WAV) que escribir junto al archivo y número de canales nuevos
struct Patched {
    payloads: Vec<Vec<u8>>,
    insertions: Vec<(usize, Vec<u8>)>,
    samples: Vec<(std::path::PathBuf, std::sync::Arc<SampleBuffer>)>,
    new_channels: u16,
}

fn patch_payloads(
    source: &FlpSource,
    baseline: &ProjectState,
    project: &ProjectState,
    events: &[Event<'_>],
    path: &Path,
) -> Result<Patched, String> {
    let mut payloads: Vec<Vec<u8>> = events.iter().map(|event| event.data.to_vec()).collect();
    let new_patterns = new_pattern_numbers(source, project);

    // Canales nuevos: se clona el primer canal de muestras del propio archivo (así lleva los eventos
    // de su versión de FL) y se le cambian número, nombre, muestra, inserto y niveles.
    let mut insertions: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut samples = Vec::new();
    let mut all_channels: HashMap<String, u16> = source.channels.clone();
    let new_channels: Vec<&Channel> =
        project.channels.iter().filter(|c| !source.channels.contains_key(&c.id)).collect();
    if !new_channels.is_empty() {
        let mut starts: Vec<usize> = Vec::new();
        let mut section_end = None;
        let mut max_channel = 0u16;
        for event in events {
            match event.id {
                64 => {
                    max_channel = max_channel.max(u16_at(event.data, 0).unwrap_or(0));
                    if section_end.is_none() {
                        starts.push(event.index);
                    }
                }
                65 if !starts.is_empty() && section_end.is_none() => section_end = Some(event.index),
                _ => {}
            }
        }
        let section_end = section_end.ok_or("No se encuentra dónde terminan los canales de este .flp")?;
        let template = starts
            .iter()
            .enumerate()
            .map(|(i, &start)| (start, starts.get(i + 1).copied().unwrap_or(section_end)))
            .find(|&(start, end)| {
                events[start..end].iter().any(|e| e.id == 21 && e.data.first() == Some(&0))
            })
            .ok_or("Este .flp no tiene ningún canal de muestras que sirva de plantilla para añadir otro")?;
        let folder = {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
            parent.join(format!("{stem}_muestras"))
        };
        let mut used = HashMap::new();
        let mut number = max_channel + 1;
        let mut frames = Vec::new();
        for channel in &new_channels {
            let ChannelInstrument::Sampler(sampler) = &channel.instrument else {
                return Err("Solo se pueden añadir canales de muestras".into());
            };
            let sample = project.samples.get(&sampler.sample_id).ok_or("Falta la muestra del canal nuevo")?;
            let file = crate::flp_export::sample_path(&folder, &mut used, sample);
            let file_text = file.to_string_lossy().into_owned();
            samples.push((file, sample.clone()));
            let mut wrote_sample = false;
            for event in &events[template.0..template.1] {
                let frame = match event.id {
                    64 => encode_event(64, &number.to_le_bytes()),
                    203 => {
                        let mut frame = encode_event(203, &encode_text(&channel.name, source.version));
                        let has = |id: u8| events[template.0..template.1].iter().any(|e| e.id == id);
                        if !has(196) {
                            frame.extend(encode_event(196, &encode_text(&file_text, source.version)));
                            wrote_sample = true;
                        }
                        if !has(104) {
                            frame.extend(encode_event(104, &(channel.mixer_track.min(MAX_INSERT) as u16).to_le_bytes()));
                        }
                        frame
                    }
                    196 => {
                        wrote_sample = true;
                        encode_event(196, &encode_text(&file_text, source.version))
                    }
                    104 => encode_event(104, &(channel.mixer_track.min(MAX_INSERT) as u16).to_le_bytes()),
                    219 => {
                        let mut data = event.data.to_vec();
                        let levels = crate::flp_export::levels(channel.pan, channel.volume);
                        let n = data.len().min(8);
                        data[..n].copy_from_slice(&levels[..n]);
                        encode_event(219, &data)
                    }
                    _ => source.original[event.raw_start..event.raw_end].to_vec(),
                };
                frames.extend(frame);
            }
            debug_assert!(wrote_sample);
            all_channels.insert(channel.id.clone(), number);
            number += 1;
        }
        insertions.push((section_end - 1, frames));
    }

    let baseline_notes = project_note_map(baseline);
    let current_notes = project_note_map(project);
    let baseline_channels: HashMap<&str, &Channel> =
        baseline.channels.iter().map(|channel| (channel.id.as_str(), channel)).collect();
    let current_channels: HashMap<&str, &Channel> =
        project.channels.iter().map(|channel| (channel.id.as_str(), channel)).collect();
    let baseline_patterns: HashMap<&str, &Pattern> =
        baseline.patterns.iter().map(|pattern| (pattern.id.as_str(), pattern)).collect();
    let current_patterns: HashMap<&str, &Pattern> =
        project.patterns.iter().map(|pattern| (pattern.id.as_str(), pattern)).collect();

    let mut channel_state = None;
    let mut pattern_state = None;
    let mut pattern_events: HashMap<u16, usize> = HashMap::new();
    let mut last_notes_event: Option<usize> = None;
    let mut last_name_event: Option<usize> = None;
    let mut insert_group = 0usize;
    for event in events {
        let data = payloads[event.index].clone();
        match event.id {
            64 => channel_state = u16_at(&data, 0),
            65 => pattern_state = u16_at(&data, 0),
            224 => {
                last_notes_event = Some(event.index);
                if let Some(number) = pattern_state {
                    pattern_events.entry(number).or_insert(event.index);
                }
            }
            236 => channel_state = None,
            147 => insert_group += 1,
            156 => {
                if (baseline.bpm - project.bpm).abs() > f32::EPSILON {
                    let value = (project.bpm.clamp(1.0, 1000.0) * 1000.0).round() as u32;
                    let mut changed = data;
                    changed.get_mut(0..4)
                        .ok_or("Evento FLP de tempo demasiado corto")?
                        .copy_from_slice(&value.to_le_bytes());
                    payloads[event.index] = changed;
                }
            }
            17 => {
                if baseline.beats_per_bar != project.beats_per_bar {
                    let mut changed = data;
                    *changed.get_mut(0).ok_or("Evento FLP de compás vacío")? =
                        project.beats_per_bar.clamp(1, 255) as u8;
                    payloads[event.index] = changed;
                }
            }
            203 => {
                let Some(fl_id) = channel_state else { continue };
                if let Some((id, _)) = source.channels.iter().find(|(_, id)| **id == fl_id) {
                    let (Some(old), Some(current)) =
                        (baseline_channels.get(id.as_str()), current_channels.get(id.as_str()))
                    else {
                        continue;
                    };
                    if old.name != current.name {
                        payloads[event.index] = encode_text(&current.name, source.version);
                    }
                }
            }
            193 => {
                last_name_event = Some(event.index);
                let Some(fl_id) = pattern_state else { continue };
                if let Some((id, _)) = source.patterns.iter().find(|(_, id)| **id == fl_id) {
                    let (Some(old), Some(current)) =
                        (baseline_patterns.get(id.as_str()), current_patterns.get(id.as_str()))
                    else {
                        continue;
                    };
                    if old.name != current.name {
                        payloads[event.index] = encode_text(&current.name, source.version);
                    }
                }
            }
            204 => {
                let old = baseline.mixer_tracks.get(insert_group);
                let current = project.mixer_tracks.get(insert_group);
                if old.is_some_and(|old| {
                    current.is_some_and(|current| old.name != current.name)
                }) {
                    payloads[event.index] =
                        encode_text(&project.mixer_tracks[insert_group].name, source.version);
                }
            }
            219 => {
                let Some(fl_id) = channel_state else { continue };
                let Some((id, _)) = source.channels.iter().find(|(_, id)| **id == fl_id) else {
                    continue;
                };
                let (Some(old), Some(current)) =
                    (baseline_channels.get(id.as_str()), current_channels.get(id.as_str()))
                else {
                    continue;
                };
                if old.pan != current.pan || old.volume != current.volume {
                    let mut changed = data;
                    let pan = ((current.pan.clamp(-1.0, 1.0) * 6400.0 + 6400.0).round() as u32)
                        .min(12800);
                    let volume = ((current.volume.clamp(0.0, 1.2) / 0.85 * 10000.0).round() as u32)
                        .min(u32::MAX);
                    changed.get_mut(0..4)
                        .ok_or("Evento FLP de panorama demasiado corto")?
                        .copy_from_slice(&pan.to_le_bytes());
                    changed.get_mut(4..8)
                        .ok_or("Evento FLP de volumen demasiado corto")?
                        .copy_from_slice(&volume.to_le_bytes());
                    payloads[event.index] = changed;
                }
            }
            104 => {
                let Some(fl_id) = channel_state else { continue };
                if let Some((id, _)) = source.channels.iter().find(|(_, id)| **id == fl_id) {
                    let (Some(old), Some(current)) =
                        (baseline_channels.get(id.as_str()), current_channels.get(id.as_str()))
                    else {
                        continue;
                    };
                    if old.mixer_track != current.mixer_track {
                        let mut changed = data;
                        let target = u16::try_from(current.mixer_track.min(MAX_INSERT))
                            .map_err(|_| "Inserción FLP fuera de rango")?;
                        changed.get_mut(0..2)
                            .ok_or("Evento FLP de ruteo demasiado corto")?
                            .copy_from_slice(&target.to_le_bytes());
                        payloads[event.index] = changed;
                    }
                }
            }
            225 => {
                if data.len() % 12 != 0 {
                    continue;
                }
                let mut changed = data;
                for record in changed.chunks_exact_mut(12) {
                    let (Some(place), Some(value)) = (u16_at(record, 6), u32_at(record, 8)) else {
                        continue;
                    };
                    let Some(insert) = (((place >> 6) & 0x7f) as usize).checked_sub(64) else {
                        continue;
                    };
                    let (Some(old), Some(current)) = (
                        baseline.mixer_tracks.get(insert),
                        project.mixer_tracks.get(insert),
                    ) else {
                        continue;
                    };
                    match record[4] {
                        192 if (old.volume - current.volume).abs() > f32::EPSILON => {
                            let raw = (12800.0
                                * current.volume.max(0.0).powf(1.0 / 2.89))
                                .round()
                                .clamp(0.0, i32::MAX as f32) as i32;
                            record[8..12].copy_from_slice(&raw.to_le_bytes());
                        }
                        193 if (old.pan - current.pan).abs() > f32::EPSILON => {
                            let raw = (current.pan.clamp(-1.0, 1.0) * 6400.0).round() as i32;
                            record[8..12].copy_from_slice(&raw.to_le_bytes());
                        }
                        _ => {
                            let _ = value;
                        }
                    }
                }
                payloads[event.index] = changed;
            }
            _ => {}
        }
    }

    for (note_id, note_ref) in &source.notes {
        let Some((_, channel_id, current)) = current_notes.get(note_id) else {
            continue; // nota quitada: se borra su registro más abajo
        };
        let Some((_, _, old)) = baseline_notes.get(note_id) else {
            return Err("Faltan metadatos de una nota original de FL Studio".into());
        };
        if *old == *current {
            continue;
        }
        let data = payloads
            .get_mut(note_ref.event_index)
            .ok_or("Falta el evento de notas FLP")?;
        let record = data
            .get_mut(note_ref.record_index * 24..(note_ref.record_index + 1) * 24)
            .ok_or("Falta un registro de nota FLP")?;
        let Some(&fl_channel) = all_channels.get(*channel_id) else {
            return Err("La nota se movió a un canal que no existía en el .flp".into());
        };
        record[0..4].copy_from_slice(
            &((current.start_step * source.ppq as f32 / 4.0).round().max(0.0) as u32)
                .to_le_bytes(),
        );
        let flags = u16::from_le_bytes([record[4], record[5]]);
        record[4..6]
            .copy_from_slice(&((flags & !8) | if current.slide { 8 } else { 0 }).to_le_bytes());
        record[6..8].copy_from_slice(&fl_channel.to_le_bytes());
        record[8..12].copy_from_slice(
            &((current.duration_steps * source.ppq as f32 / 4.0)
                .round()
                .max(0.0) as u32)
                .to_le_bytes(),
        );
        record[12..14].copy_from_slice(&(current.pitch.clamp(0, 127) as u16).to_le_bytes());
        record[20] = ((current.pan.clamp(-1.0, 1.0) * 64.0 + 64.0).round() as u8).min(128);
        record[21] = (current.velocity.clamp(0.0, 1.0) * 128.0).round() as u8;
    }

    // Notas quitadas y añadidas: se reescribe el evento de notas del patrón, ordenado por posición.
    let mut note_drops: HashMap<usize, Vec<usize>> = HashMap::new();
    for (note_id, note_ref) in &source.notes {
        if !current_notes.contains_key(note_id) {
            note_drops.entry(note_ref.event_index).or_default().push(note_ref.record_index);
        }
    }
    let mut note_adds: HashMap<usize, Vec<(u64, [u8; 24])>> = HashMap::new();
    // patrones existentes que no tenían ninguna nota: su primer evento de notas se inserta más abajo
    let mut first_notes: std::collections::BTreeMap<u16, Vec<(u64, [u8; 24])>> = Default::default();
    for (note_id, (pattern_id, channel_id, note)) in &current_notes {
        if source.notes.contains_key(note_id) {
            continue;
        }
        if new_patterns.iter().any(|(p, _)| p.id == *pattern_id) {
            continue; // las notas de un patrón nuevo van en su propio evento, más abajo
        }
        let number = source.patterns.get(*pattern_id).ok_or("Patrón sin equivalente en el .flp")?;
        let fl_channel = all_channels
            .get(*channel_id)
            .ok_or("La nota nueva está en un canal que no existía en el .flp")?;
        let ticks = source.ppq as f32 / 4.0;
        let list = match pattern_events.get(number) {
            Some(event_index) => note_adds.entry(*event_index).or_default(),
            None => first_notes.entry(*number).or_default(),
        };
        list.push((
            *note_id,
            crate::flp_export::note_record(
                *fl_channel,
                (note.start_step * ticks).round().max(0.0) as u32,
                (note.duration_steps * ticks).round().max(0.0) as u32,
                note.pitch.clamp(0, 127) as u16,
                note.pan,
                note.velocity,
                note.slide,
            ),
        ));
    }
    let touched: std::collections::BTreeSet<usize> =
        note_drops.keys().chain(note_adds.keys()).copied().collect();
    for event_index in touched {
        let drops = note_drops.remove(&event_index).unwrap_or_default();
        let mut adds = note_adds.remove(&event_index).unwrap_or_default();
        adds.sort_by_key(|(id, _)| *id);
        let data = payloads.get_mut(event_index).ok_or("Falta el evento de notas FLP")?;
        let mut records: Vec<[u8; 24]> = data
            .chunks_exact(24)
            .enumerate()
            .filter(|(index, _)| !drops.contains(index))
            .map(|(_, record)| record.try_into().unwrap())
            .collect();
        records.extend(adds.into_iter().map(|(_, record)| record));
        records.sort_by_key(|record| u32::from_le_bytes(record[0..4].try_into().unwrap()));
        *data = records.concat();
    }

    let baseline_clips: HashMap<u64, &PlaylistClip> =
        baseline.playlist_clips.iter().map(|clip| (clip.id, clip)).collect();
    let current_clips: HashMap<u64, &PlaylistClip> =
        project.playlist_clips.iter().map(|clip| (clip.id, clip)).collect();
    for (clip_id, reference) in &source.clips {
        let Some(current) = current_clips.get(clip_id) else {
            continue; // clip quitado: se borra su registro más abajo
        };
        let Some(old) = baseline_clips.get(clip_id) else {
            return Err("Falta un clip original en los metadatos FLP".into());
        };
        let same_automation_target = matches!(
            (&old.kind, &current.kind),
            (
                ClipKind::Automation { target: old, .. },
                ClipKind::Automation { target: current, .. }
            ) if old == current
        );
        if current.pattern_id != old.pattern_id
            || (current.kind != old.kind && !same_automation_target)
        {
            return Err("Cambiar el contenido o tipo de un clip FLP todavía no está soportado".into());
        }
        if current.start_step == old.start_step
            && current.length_steps == old.length_steps
            && current.track_index == old.track_index
            && current.offset_steps == old.offset_steps
        {
            continue;
        }
        let data = payloads
            .get_mut(reference.event_index)
            .ok_or("Falta un evento de Playlist FLP")?;
        let record = data
            .get_mut(
                reference.record_index * reference.record_size
                    ..(reference.record_index + 1) * reference.record_size,
            )
            .ok_or("Falta un registro de Playlist FLP")?;
        record[0..4].copy_from_slice(
            &((current.start_step * source.ppq as f32 / 4.0).round().max(0.0) as u32)
                .to_le_bytes(),
        );
        record[8..12].copy_from_slice(
            &((current.length_steps * source.ppq as f32 / 4.0).round().max(0.0) as u32)
                .to_le_bytes(),
        );
        let last_track: u32 = if source.version >= (12, 9) { 499 } else { 198 };
        let reversed =
            last_track.saturating_sub(current.track_index.min(last_track as usize) as u32);
        record[12..14].copy_from_slice(&(reversed as u16).to_le_bytes());
        let raw_offset = if matches!(current.kind, ClipKind::Pattern) {
            current.offset_steps / 4.0
        } else {
            current.offset_steps * 15000.0 / project.bpm.max(1.0)
        };
        if record.len() >= 28 {
            record[24..28].copy_from_slice(&raw_offset.to_bits().to_le_bytes());
        }
    }

    for (clip_id, reference) in &source.clips {
        let Some(auto_id) = reference.automation_channel else { continue };
        let Some(event_index) = source.automation_events.get(&auto_id) else {
            continue;
        };
        let (Some(old), Some(current)) = (baseline_clips.get(clip_id), current_clips.get(clip_id))
        else {
            continue;
        };
        let (ClipKind::Automation { points: old_points, .. }, ClipKind::Automation { points, .. }) =
            (&old.kind, &current.kind)
        else {
            continue;
        };
        if old_points == points {
            continue;
        }
        if old_points.len() != points.len() {
            return Err(
                "Añadir o eliminar puntos de automatización FLP todavía no está soportado".into(),
            );
        }
        let data = payloads
            .get_mut(*event_index)
            .ok_or("Falta un evento de automatización FLP")?;
        if data.len() < 21 + points.len() * 24 {
            return Err("El evento de automatización FLP está incompleto".into());
        }
        let ticks_per_step = source.ppq as f32 / 4.0;
        let mut previous = 0.0;
        for (index, (step, value)) in points.iter().enumerate() {
            let absolute = (*step * ticks_per_step).max(previous) as f64;
            let delta = absolute - previous as f64;
            let start = 21 + index * 24;
            data[start..start + 8].copy_from_slice(&delta.to_le_bytes());
            data[start + 8..start + 16].copy_from_slice(&value.clamp(0.0, 1.0).to_le_bytes());
            previous = absolute as f32;
        }
    }

    // Clips quitados y clips de patrón añadidos: se copia un registro de patrón existente y se
    // cambian sus campos, para conservar los bytes que esta versión de FL espera.
    let mut clip_drops: HashMap<usize, Vec<usize>> = HashMap::new();
    for (clip_id, reference) in &source.clips {
        if !current_clips.contains_key(clip_id) {
            clip_drops.entry(reference.event_index).or_default().push(reference.record_index);
        }
    }
    let mut clip_adds: HashMap<usize, Vec<(u64, Vec<u8>)>> = HashMap::new();
    for clip in project.playlist_clips.iter().filter(|c| !source.clips.contains_key(&c.id)) {
        let number = source
            .patterns
            .get(&clip.pattern_id)
            .copied()
            .or_else(|| new_patterns.iter().find(|(p, _)| p.id == clip.pattern_id).map(|(_, n)| *n))
            .ok_or("Patrón sin equivalente en el .flp")?;
        let number = &number;
        let template = source
            .clips
            .values()
            .find(|r| r.automation_channel.is_none() && r.item > PATTERN_BASE)
            .ok_or("Este .flp no tiene ningún clip de patrón que sirva de plantilla para añadir otro")?;
        let start = template.record_index * template.record_size;
        let mut record = payloads
            .get(template.event_index)
            .and_then(|data| data.get(start..start + template.record_size))
            .ok_or("Falta el registro de plantilla de Playlist")?
            .to_vec();
        let ticks = source.ppq as f32 / 4.0;
        let last_track: u32 = if source.version >= (12, 9) { 499 } else { 198 };
        record[0..4].copy_from_slice(&((clip.start_step * ticks).round().max(0.0) as u32).to_le_bytes());
        record[6..8].copy_from_slice(&(PATTERN_BASE + number).to_le_bytes());
        record[8..12].copy_from_slice(&((clip.length_steps * ticks).round().max(0.0) as u32).to_le_bytes());
        let reversed = last_track.saturating_sub(clip.track_index.min(last_track as usize) as u32);
        record[12..14].copy_from_slice(&(reversed as u16).to_le_bytes());
        if record.len() >= 28 {
            record[24..28].copy_from_slice(&(clip.offset_steps / 4.0).to_bits().to_le_bytes());
        }
        clip_adds.entry(template.event_index).or_default().push((clip.id, record));
    }
    let touched: std::collections::BTreeSet<usize> =
        clip_drops.keys().chain(clip_adds.keys()).copied().collect();
    for event_index in touched {
        let drops = clip_drops.remove(&event_index).unwrap_or_default();
        let adds = clip_adds.remove(&event_index).unwrap_or_default();
        let size = source
            .clips
            .values()
            .find(|r| r.event_index == event_index)
            .map(|r| r.record_size)
            .ok_or("Evento de Playlist desconocido")?;
        let data = payloads.get_mut(event_index).ok_or("Falta un evento de Playlist FLP")?;
        let mut records: Vec<Vec<u8>> = data
            .chunks_exact(size)
            .enumerate()
            .filter(|(index, _)| !drops.contains(index))
            .map(|(_, record)| record.to_vec())
            .collect();
        records.extend(adds.into_iter().map(|(_, record)| record));
        records.sort_by_key(|record| u32::from_le_bytes(record[0..4].try_into().unwrap()));
        *data = records.concat();
    }

    // Patrones nuevos: FL guarda las notas de cada patrón antes de los canales y su nombre después,
    // cada uno tras un evento con el número de patrón.
    if !new_patterns.is_empty() || !first_notes.is_empty() {
        let after_notes = last_notes_event
            .ok_or("Este .flp no tiene ningún patrón con notas donde situar el nuevo")?;
        let after_names = last_name_event.unwrap_or(after_notes);
        let (mut notes_frames, mut name_frames) = (Vec::new(), Vec::new());
        let ticks = source.ppq as f32 / 4.0;
        for (pattern, number) in &new_patterns {
            let mut records: Vec<[u8; 24]> = Vec::new();
            for (channel_id, data) in &pattern.channels {
                if data.notes.is_empty() {
                    continue;
                }
                let fl_channel = all_channels
                    .get(channel_id)
                    .ok_or("El patrón nuevo usa un canal que no existía en el .flp")?;
                records.extend(data.notes.iter().map(|note| {
                    crate::flp_export::note_record(
                        *fl_channel,
                        (note.start_step * ticks).round().max(0.0) as u32,
                        (note.duration_steps * ticks).round().max(0.0) as u32,
                        note.pitch.clamp(0, 127) as u16,
                        note.pan,
                        note.velocity,
                        note.slide,
                    )
                }));
            }
            records.sort_by_key(|record| u32::from_le_bytes(record[0..4].try_into().unwrap()));
            notes_frames.extend(encode_event(65, &number.to_le_bytes()));
            if !records.is_empty() {
                notes_frames.extend(encode_event(224, &records.concat()));
            }
            name_frames.extend(encode_event(65, &number.to_le_bytes()));
            name_frames.extend(encode_event(193, &encode_text(&pattern.name, source.version)));
        }
        for (number, mut adds) in std::mem::take(&mut first_notes) {
            adds.sort_by_key(|(id, _)| *id);
            let mut records: Vec<[u8; 24]> = adds.into_iter().map(|(_, record)| record).collect();
            records.sort_by_key(|record| u32::from_le_bytes(record[0..4].try_into().unwrap()));
            notes_frames.extend(encode_event(65, &number.to_le_bytes()));
            notes_frames.extend(encode_event(224, &records.concat()));
        }
        // Los eventos que siguen al punto de inserción dependen del patrón activo (el último evento
        // 65 que los precede): si lo siguiente es de ese tipo, se vuelve a declarar el patrón anterior.
        let mut state_after = Vec::with_capacity(events.len());
        let mut state = None;
        for event in events {
            if event.id == 65 {
                state = u16_at(event.data, 0);
            }
            state_after.push(state);
        }
        let restore = |anchor: usize, frames: &mut Vec<u8>| {
            let depends = events.get(anchor + 1).is_some_and(|next| matches!(next.id, 224 | 193 | 150));
            if let (true, Some(previous)) = (depends, state_after[anchor]) {
                frames.extend(encode_event(65, &previous.to_le_bytes()));
            }
        };
        if after_names == after_notes {
            notes_frames.extend(name_frames);
            restore(after_notes, &mut notes_frames);
            insertions.push((after_notes, notes_frames));
        } else {
            restore(after_notes, &mut notes_frames);
            restore(after_names, &mut name_frames);
            insertions.push((after_notes, notes_frames));
            insertions.push((after_names, name_frames));
        }
    }
    Ok(Patched { payloads, insertions, samples, new_channels: new_channels.len() as u16 })
}

pub fn save(project: &ProjectState, path: &Path) -> Result<(), String> {
    let source = project
        .flp_source
        .as_ref()
        .ok_or("Este proyecto no proviene de un .flp; no se puede fabricar un FLP compatible desde cero")?;
    let baseline = validate_changes(source, project)?;
    if baseline.same_content(project) {
        return write_atomic(path, &source.original);
    }

    let (ppq, version, events) = parse(&source.original)?;
    if ppq != source.ppq || version != source.version {
        return Err("Cambió la identidad interna del proyecto FLP".into());
    }
    let Patched { payloads, insertions, samples, new_channels } =
        patch_payloads(source, &baseline, project, &events, path)?;
    let mut frames: Vec<Vec<u8>> = events
        .iter()
        .map(|event| source.original[event.raw_start..event.raw_end].to_vec())
        .collect();
    for (index, payload) in payloads.into_iter().enumerate() {
        if payload != events[index].data {
            replace_data(&events, &mut frames, index, payload)?;
        }
    }
    let mut body: Vec<u8> = Vec::new();
    for (index, frame) in frames.into_iter().enumerate() {
        body.extend(frame);
        for (_, inserted) in insertions.iter().filter(|(after, _)| *after == index) {
            body.extend_from_slice(inserted);
        }
    }
    let mut output = source.original[..22].to_vec();
    if new_channels > 0 {
        let count = u16::from_le_bytes([output[10], output[11]]).saturating_add(new_channels);
        output[10..12].copy_from_slice(&count.to_le_bytes());
    }
    output[18..22].copy_from_slice(&(body.len() as u32).to_le_bytes());
    output.append(&mut body);
    for (file, sample) in &samples {
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        crate::flp_export::write_sample_wav(file, sample)?;
    }
    write_atomic(path, &output)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    std::fs::write(&temp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, path).map_err(|e| e.to_string())
}

//! Exportar a WAV (16/24/32 bits), MP3, FLAC u OGG, con pistas del Mixer por separado.
use crate::audio::AudioCore;
use crate::model::{LoopMode, MIXER_TRACKS, ProjectState};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Wav16,
    Wav24,
    Wav32,
    Mp3,
    Flac,
    Ogg,
    M4a,
}

impl Format {
    pub const ALL: [Format; 7] = [
        Format::Wav16,
        Format::Wav24,
        Format::Wav32,
        Format::Mp3,
        Format::Flac,
        Format::Ogg,
        Format::M4a,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Format::Wav16 => "WAV 16 bits",
            Format::Wav24 => "WAV 24 bits",
            Format::Wav32 => "WAV 32 bits (coma flotante)",
            Format::Mp3 => "MP3",
            Format::Flac => "FLAC (sin pérdida)",
            Format::Ogg => "OGG Vorbis",
            Format::M4a => "M4A (AAC) 256 kbps",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Wav16 | Format::Wav24 | Format::Wav32 => "wav",
            Format::Mp3 => "mp3",
            Format::Flac => "flac",
            Format::Ogg => "ogg",
            Format::M4a => "m4a",
        }
    }

    /// Clave estable para persistir en disco (ver `recent_formats`): a diferencia de `label`,
    /// no cambia si se retoca el texto que ve el usuario.
    pub fn key(self) -> &'static str {
        match self {
            Format::Wav16 => "wav16",
            Format::Wav24 => "wav24",
            Format::Wav32 => "wav32",
            Format::Mp3 => "mp3",
            Format::Flac => "flac",
            Format::Ogg => "ogg",
            Format::M4a => "m4a",
        }
    }

    pub fn from_key(key: &str) -> Option<Format> {
        Self::ALL.into_iter().find(|f| f.key() == key)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub mode: LoopMode,
    pub format: Format,
    pub sample_rate: u32,
    pub stems: bool,
    /// Con `stems` y un formato WAV: un solo archivo con un par de canales por inserto, en vez de uno por inserto
    pub multichannel: bool,
    /// Inserciones a exportar: el bit n es la inserción n (0 = todas). Suenan como con «solo» en el mezclador.
    pub only: u128,
    /// Calidad de interpolación al transponer una muestra (ver `AudioSettings::resampling_quality`):
    /// el ajuste del usuario es un ajuste del motor en vivo, no del proyecto, así que hay que
    /// pasárselo a mano o la exportación siempre usaría la calidad por defecto (Lineal).
    pub resampling_quality: crate::audio_settings::ResamplingQuality,
    /// Masterizar antes de escribir (ver `master_buffer`): limitador de techo + ajuste de volumen.
    pub master: bool,
    /// `None`: una sola mezcla. `Some(false)`: un archivo por pista de la Playlist. `Some(true)`:
    /// un archivo por grupo de pistas (pistas consecutivas con `grouped`, ver `track_groups`).
    pub playlist_split: Option<bool>,
    /// Bitrate objetivo del códec libmp3lame, en kbps (como el slider «bits del MP3» de FL Studio).
    pub mp3_bitrate_kbps: u32,
    /// Bitrate objetivo del códec libvorbis, en kbps (como el slider «bits del OGG» de FL Studio).
    pub ogg_bitrate_kbps: u32,
    /// Nivel de compresión de FLAC, 0 (rápido) a 8 (más compacto); siempre sin pérdida.
    pub flac_compression: u8,
    /// «Canales: Estéreo/Mono» de FL Studio: si está activo, promedia L+R antes de escribir.
    pub mono: bool,
}

pub type Stereo = (Vec<f32>, Vec<f32>);

pub struct Rendered {
    pub plugin_errors: Vec<String>,
    pub master: Stereo,
    /// (número de inserto, salida tras su fader); solo los que han sonado
    pub stems: Vec<(usize, Stereo)>,
}

const TAIL_SECONDS: f32 = 1.25;
const CHUNK: usize = 64;
/// Tope de seguridad: una hora
const MAX_SECONDS: usize = 3600;

/// Reproduce sin bucle hasta que el cabezal llega al final y deja sonar las colas.
pub fn render(
    project: &ProjectState,
    mode: LoopMode,
    sample_rate: u32,
    stems: bool,
    resampling_quality: crate::audio_settings::ResamplingQuality,
) -> Rendered {
    let mut offline = project.clone();
    offline.loop_mode = mode;
    offline.metronome_enabled = false;
    let end_step = match mode {
        LoopMode::Pattern => offline
            .active_pattern()
            .map(|p| p.length_steps as f32)
            .unwrap_or(16.0),
        LoopMode::Song => offline.song_length_steps(),
    } as f64;

    let sr = sample_rate as f32;
    let mut core = AudioCore::new(sr, offline);
    core.resampling_quality = resampling_quality;
    core.playing = true;
    core.just_started = true;
    core.no_loop = true;
    // la exportación crea sus propias instancias de los plugins en este hilo
    let mut rack = crate::clap_host::Rack::default();
    rack.offline = true;
    let (processors, errors) = rack.missing(&core.project.mixer_tracks, sr);
    for (fx_id, processor) in processors {
        core.handle_command(crate::audio::AudioCommand::AddPlugin(
            fx_id,
            Box::new(processor),
        ));
    }
    let (instruments, instrument_errors) = rack.missing_instruments(&core.project.channels, sr);
    for (channel, instrument) in instruments {
        core.handle_command(crate::audio::AudioCommand::AddInstrument(
            channel,
            Box::new(instrument),
        ));
    }
    let plugin_errors: Vec<String> = errors.into_iter().chain(instrument_errors).collect();
    for error in &plugin_errors {
        eprintln!("Plugin no disponible al exportar: {error}");
    }
    if stems {
        core.stems = Some((0..MIXER_TRACKS).map(|_| None).collect());
    }

    core.configure_compensation();
    let master_latency = core.latency_samples();
    let stem_latency = core.stem_latency_samples();
    let mut master: Stereo = (Vec::new(), Vec::new());
    let (mut left, mut right) = ([0.0f32; CHUNK], [0.0f32; CHUNK]);
    let mut tail = (TAIL_SECONDS * sr) as usize + master_latency;
    while tail > 0 && master.0.len() < MAX_SECONDS * sample_rate as usize {
        if core.playing && core.playhead_step >= end_step - 1e-6 {
            core.playing = false;
            core.release_all();
        }
        let mut frames = CHUNK;
        if core.playing {
            // el último trozo acaba justo en el final
            let steps_per_frame = core.steps_per_sample();
            frames = (((end_step - core.playhead_step) / steps_per_frame).ceil() as usize)
                .clamp(1, CHUNK);
        } else {
            frames = frames.min(tail);
            tail -= frames;
        }
        core.stem_offset = master.0.len();
        core.render_block(&mut left[..frames], &mut right[..frames]);
        master.0.extend_from_slice(&left[..frames]);
        master.1.extend_from_slice(&right[..frames]);
    }

    let rendered_length = master.0.len();
    let trim = master_latency.min(rendered_length);
    master.0.drain(..trim);
    master.1.drain(..trim);
    let length = master.0.len();
    let stems = core
        .stems
        .take()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, buffers)| {
            let (mut l, mut r) = buffers?;
            l.resize(rendered_length, 0.0);
            r.resize(rendered_length, 0.0);
            let trim = stem_latency.min(rendered_length);
            l.drain(..trim);
            r.drain(..trim);
            l.resize(length, 0.0);
            r.resize(length, 0.0);
            Some((index, (l, r)))
        })
        .collect();
    let mut plugin_errors = plugin_errors;
    for name in rack.dead_plugins() {
        plugin_errors.push(format!("{name} dejó de responder durante el render: esa parte sale sin su efecto o en silencio"));
    }
    // primero los procesadores y después sus instancias
    drop(core);
    drop(rack);
    Rendered {
        master,
        stems,
        plugin_errors,
    }
}

/// Duración aproximada del render (sin la cola de cola, ver `TAIL_SECONDS`): ignora los clips
/// de tempo, como la estimación equivalente de FL Studio.
fn render_steps(project: &ProjectState, mode: LoopMode) -> f32 {
    match mode {
        LoopMode::Pattern => project.active_pattern().map(|p| p.length_steps as f32).unwrap_or(16.0),
        LoopMode::Song => project.song_length_steps(),
    }
}

pub fn estimated_duration_secs(project: &ProjectState, mode: LoopMode) -> f32 {
    const STEPS_PER_BEAT: f32 = 4.0;
    render_steps(project, mode) / STEPS_PER_BEAT / project.bpm.max(1.0) * 60.0
}

/// Duración en compases, como el «Duración: 1 compás» de FL Studio.
pub fn estimated_bars(project: &ProjectState, mode: LoopMode) -> u32 {
    (render_steps(project, mode) / project.steps_per_bar().max(1.0)).ceil() as u32
}

/// Tamaño de archivo aproximado para mostrar antes de exportar: PCM exacto para WAV,
/// bitrate nominal para los formatos comprimidos con uno fijo (MP3/M4A), y una estimación
/// genérica para FLAC/OGG (su compresión real depende del contenido).
pub fn estimated_bytes(seconds: f32, options: &Options) -> u64 {
    let seconds = seconds.max(0.0);
    let sample_rate = options.sample_rate;
    let pcm = |bytes_per_sample: f32| (seconds * sample_rate as f32 * 2.0 * bytes_per_sample) as u64;
    match options.format {
        Format::Wav16 => pcm(2.0),
        Format::Wav24 => pcm(3.0),
        Format::Wav32 => pcm(4.0),
        Format::Mp3 => (seconds * options.mp3_bitrate_kbps as f32 * 1000.0 / 8.0) as u64,
        Format::M4a => (seconds * 256_000.0 / 8.0) as u64,
        Format::Flac => pcm(2.0) / 2,
        Format::Ogg => (seconds * options.ogg_bitrate_kbps as f32 * 1000.0 / 8.0) as u64,
    }
}

pub fn write_audio(path: &Path, options: &Options, audio: &Stereo) -> Result<(), String> {
    use crate::wav::{Depth, write_wav_channels};
    let (format, sample_rate) = (options.format, options.sample_rate);
    let depth = match format {
        Format::Wav16 => Depth::Int16,
        Format::Wav24 => Depth::Int24,
        Format::Wav32 => Depth::Float32,
        Format::Flac => Depth::Int24,
        Format::Mp3 | Format::Ogg | Format::M4a => Depth::Float32,
    };
    // «Canales: Estéreo/Mono» de FL Studio: promedia L+R antes de escribir.
    let mono_buffer;
    let channels: Vec<&[f32]> = if options.mono {
        mono_buffer = audio.0.iter().zip(&audio.1).map(|(l, r)| (l + r) * 0.5).collect::<Vec<f32>>();
        vec![mono_buffer.as_slice()]
    } else {
        vec![audio.0.as_slice(), audio.1.as_slice()]
    };
    if matches!(format, Format::Wav16 | Format::Wav24 | Format::Wav32) {
        return write_wav_channels(path, sample_rate, &channels, depth);
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp.wav");
    let temporary = PathBuf::from(temporary);
    write_wav_channels(&temporary, sample_rate, &channels, depth)?;
    let mp3_bitrate = format!("{}k", options.mp3_bitrate_kbps.clamp(64, 320));
    let ogg_bitrate = format!("{}k", options.ogg_bitrate_kbps.clamp(64, 320));
    let flac_level = options.flac_compression.min(8).to_string();
    let codec: Vec<&str> = match format {
        Format::Mp3 => vec!["-codec:a", "libmp3lame", "-b:a", &mp3_bitrate],
        Format::Ogg => vec!["-codec:a", "libvorbis", "-b:a", &ogg_bitrate],
        Format::M4a => vec!["-codec:a", "aac", "-b:a", "256k"],
        _ => vec!["-codec:a", "flac", "-compression_level", &flac_level],
    };
    // argumentos sueltos, sin shell: los nombres de archivo no se interpretan
    let result = std::process::Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-i"])
        .arg(&temporary)
        .args(codec)
        .arg(path)
        .output();
    let _ = std::fs::remove_file(&temporary);
    match result {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => Err(format!(
            "ffmpeg falló: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
        Err(e) => Err(format!(
            "Para exportar {} hace falta ffmpeg: {e}",
            format.extension()
        )),
    }
}

/// Masteriza la mezcla final antes de escribirla: ajusta el volumen a un nivel de referencia de
/// streaming y mete un limitador de techo detrás para que el ajuste nunca recorte.
///
/// ponytail: el volumen se mide con RMS global de toda la mezcla, no con el filtro de ponderación
/// K y la puerta de silencio de ITU-R BS.1770 (el "LUFS" de verdad); es una aproximación razonable
/// para audio ya mezclado. Si hace falta cumplir el requisito exacto de alguna plataforma de
/// streaming, hay que implementar BS.1770 de verdad.
pub fn master_buffer(audio: &mut Stereo, sample_rate: u32) {
    const TARGET_RMS_DB: f32 = -14.0;
    let (l, r) = audio;
    let n = l.len();
    if n > 0 {
        let sum_sq: f64 = l.iter().zip(r.iter()).map(|(a, b)| (*a as f64).powi(2) + (*b as f64).powi(2)).sum();
        let rms = ((sum_sq / (2 * n) as f64).sqrt()) as f32;
        if rms > 1e-9 {
            let rms_db = 20.0 * rms.log10();
            let gain_db = (TARGET_RMS_DB - rms_db).clamp(-24.0, 24.0);
            let gain = 10f32.powf(gain_db / 20.0);
            for (a, b) in l.iter_mut().zip(r.iter_mut()) {
                *a *= gain;
                *b *= gain;
            }
        }
    }
    let mut limiter = crate::effects::LimiterDsp::default();
    let fx = crate::model::MixerEffect::new(0, crate::model::EffectType::Limiter);
    for (a, b) in l.iter_mut().zip(r.iter_mut()) {
        let [nl, nr] = limiter.process([*a, *b], &fx, sample_rate as f32);
        *a = nl;
        *b = nr;
    }
}

/// Agrupa las pistas de la Playlist en tramos consecutivos: una pista sin `grouped` (o la
/// primera) empieza un grupo nuevo, las siguientes con `grouped` se le suman. Mismo criterio que
/// `ProjectState::visible_tracks`.
fn track_groups(tracks: &[crate::model::PlaylistTrack]) -> Vec<(String, Vec<usize>)> {
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, t) in tracks.iter().enumerate() {
        if !t.grouped || i == 0 {
            groups.push((t.name.clone(), vec![i]));
        } else if let Some(last) = groups.last_mut() {
            last.1.push(i);
        }
    }
    groups
}

/// Exporta un archivo por pista (o por grupo de pistas) de la Playlist: aísla cada una mediante
/// `solo` y renderiza la canción entera para cada una, igual que "Todas las pistas de la
/// Playlist"/"Todos los grupos de pistas de la Playlist" en FL Studio.
pub fn export_playlist_tracks(
    project: &ProjectState,
    path: &Path,
    options: Options,
    by_group: bool,
) -> Result<usize, String> {
    let units: Vec<(String, Vec<usize>)> = if by_group {
        track_groups(&project.playlist_tracks)
    } else {
        project
            .playlist_tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.name.clone(), vec![i]))
            .collect()
    };
    // Con 100 pistas de Playlist por defecto, exportar las vacías sería lento y solo daría
    // archivos en silencio: se salta lo que no tiene ningún clip.
    let units: Vec<(String, Vec<usize>)> = units
        .into_iter()
        .filter(|(_, indices)| {
            project
                .playlist_clips
                .iter()
                .any(|c| indices.contains(&c.track_index))
        })
        .collect();
    let base = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut written = 0;
    for (name, indices) in units {
        let mut chosen = project.clone();
        for (i, track) in chosen.playlist_tracks.iter_mut().enumerate() {
            track.solo = indices.contains(&i);
        }
        let mut rendered = render(
            &chosen,
            LoopMode::Song,
            options.sample_rate,
            false,
            options.resampling_quality,
        );
        if !rendered.plugin_errors.is_empty() {
            return Err(format!(
                "No se puede exportar con plugins que faltan o no se pudieron cargar:\n{}",
                rendered.plugin_errors.join("\n")
            ));
        }
        if options.master {
            master_buffer(&mut rendered.master, options.sample_rate);
        }
        let file = path.with_file_name(format!(
            "{base} - {}.{}",
            safe_name(&name),
            options.format.extension()
        ));
        write_audio(&file, &options, &rendered.master)?;
        written += 1;
    }
    Ok(written)
}

/// Informe legible de la estructura del proyecto: patrones, pistas de la Playlist y mezclador.
pub fn project_structure_report(project: &ProjectState) -> String {
    let mut out = String::new();
    out.push_str(&format!("Proyecto: {}\n", project.name));
    out.push_str(&format!(
        "Tempo: {} BPM, {} tiempos por compás\n\n",
        project.bpm, project.beats_per_bar
    ));
    out.push_str("Patrones:\n");
    for p in &project.patterns {
        out.push_str(&format!("  - {} ({} pasos)\n", p.name, p.length_steps));
    }
    out.push_str("\nPistas de la Playlist:\n");
    for (name, indices) in track_groups(&project.playlist_tracks) {
        if indices.len() > 1 {
            out.push_str(&format!("  - Grupo \"{name}\" ({} pistas)\n", indices.len()));
        }
        for i in indices {
            let t = &project.playlist_tracks[i];
            let flags = match (t.muted, t.solo) {
                (true, _) => " [silenciada]",
                (_, true) => " [solo]",
                _ => "",
            };
            out.push_str(&format!("    - {}{flags}\n", t.name));
        }
    }
    out.push_str("\nMezclador:\n");
    for (i, m) in project.mixer_tracks.iter().enumerate() {
        out.push_str(&format!(
            "  {i:02}  {}  vol={:.2}  efectos={}\n",
            m.name,
            m.volume,
            m.effects.len()
        ));
    }
    out
}

/// El mismo proyecto que escribe "Guardar", pero comprimido con gzip en vez de en el .flrs de
/// siempre (que ya comprime cada muestra de audio por separado, ver `formats::pcm_base64`):
/// un solo archivo más pequeño para compartir, equivalente al "paquete de loop comprimido" de FL.
pub fn compressed_loop_package(project: &ProjectState, path: &Path) -> Result<(), String> {
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;
    let mut on_disk = project.clone();
    on_disk.drop_unused_samples();
    let json = serde_json::to_vec(&on_disk).map_err(|e| e.to_string())?;
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut encoder = GzEncoder::new(file, Compression::default());
    encoder.write_all(&json).map_err(|e| e.to_string())?;
    encoder.finish().map_err(|e| e.to_string())?;
    Ok(())
}

/// Nombre válido como parte de un archivo
pub fn safe_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_()".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    clean.trim().chars().take(60).collect()
}

/// Exporta la mezcla y, si se pide, un archivo por inserto junto a ella. Devuelve cuántos escribió.
pub fn export(project: &ProjectState, path: &Path, options: Options) -> Result<usize, String> {
    let mut chosen = project.clone();
    if options.only != 0 {
        for (i, track) in chosen.mixer_tracks.iter_mut().enumerate().skip(1) {
            track.solo = options.only >> i & 1 == 1;
        }
    }
    let mut rendered = render(
        &chosen,
        options.mode,
        options.sample_rate,
        options.stems,
        options.resampling_quality,
    );
    if !rendered.plugin_errors.is_empty() {
        return Err(format!(
            "No se puede exportar con plugins que faltan o no se pudieron cargar:\n{}",
            rendered.plugin_errors.join("\n")
        ));
    }
    if options.master {
        master_buffer(&mut rendered.master, options.sample_rate);
    }
    write_audio(path, &options, &rendered.master)?;
    let base = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if options.multichannel && !rendered.stems.is_empty() {
        let depth = match options.format {
            Format::Wav16 => crate::wav::Depth::Int16,
            Format::Wav24 => crate::wav::Depth::Int24,
            Format::Wav32 => crate::wav::Depth::Float32,
            _ => return Err("El archivo multicanal solo se puede escribir en WAV".into()),
        };
        let channels: Vec<&[f32]> = rendered
            .stems
            .iter()
            .flat_map(|(_, (l, r))| [l.as_slice(), r.as_slice()])
            .collect();
        let file = path.with_file_name(format!("{base} - multicanal.wav"));
        crate::wav::write_wav_channels(&file, options.sample_rate, &channels, depth)?;
        let map: String = rendered
            .stems
            .iter()
            .enumerate()
            .map(|(pair, (index, _))| {
                let name = project.mixer_tracks.get(*index).map(|t| t.name.as_str()).unwrap_or("");
                format!("Canales {}-{}: inserción {index} {name}\n", pair * 2 + 1, pair * 2 + 2)
            })
            .collect();
        std::fs::write(path.with_file_name(format!("{base} - multicanal.txt")), map).map_err(|e| e.to_string())?;
        return Ok(3);
    }
    for (index, audio) in &rendered.stems {
        let name = project
            .mixer_tracks
            .get(*index)
            .map(|t| safe_name(&t.name))
            .unwrap_or_default();
        let file = path.with_file_name(format!(
            "{base} - {index:02} {name}.{}",
            options.format.extension()
        ));
        write_audio(&file, &options, audio)?;
    }
    Ok(1 + rendered.stems.len())
}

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
}

impl Format {
    pub const ALL: [Format; 6] = [
        Format::Wav16,
        Format::Wav24,
        Format::Wav32,
        Format::Mp3,
        Format::Flac,
        Format::Ogg,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Format::Wav16 => "WAV 16 bits",
            Format::Wav24 => "WAV 24 bits",
            Format::Wav32 => "WAV 32 bits (coma flotante)",
            Format::Mp3 => "MP3 320 kbps",
            Format::Flac => "FLAC (sin pérdida)",
            Format::Ogg => "OGG Vorbis",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Wav16 | Format::Wav24 | Format::Wav32 => "wav",
            Format::Mp3 => "mp3",
            Format::Flac => "flac",
            Format::Ogg => "ogg",
        }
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

pub fn write_audio(
    path: &Path,
    format: Format,
    sample_rate: u32,
    audio: &Stereo,
) -> Result<(), String> {
    use crate::wav::{Depth, write_wav};
    let depth = match format {
        Format::Wav16 => return write_wav(path, sample_rate, &audio.0, &audio.1, Depth::Int16),
        Format::Wav24 => return write_wav(path, sample_rate, &audio.0, &audio.1, Depth::Int24),
        Format::Wav32 => return write_wav(path, sample_rate, &audio.0, &audio.1, Depth::Float32),
        Format::Flac => Depth::Int24,
        Format::Mp3 | Format::Ogg => Depth::Float32,
    };
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp.wav");
    let temporary = PathBuf::from(temporary);
    write_wav(&temporary, sample_rate, &audio.0, &audio.1, depth)?;
    let codec: &[&str] = match format {
        Format::Mp3 => &["-codec:a", "libmp3lame", "-b:a", "320k"],
        Format::Ogg => &["-codec:a", "libvorbis", "-q:a", "7"],
        _ => &["-codec:a", "flac"],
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
    let rendered = render(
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
    write_audio(path, options.format, options.sample_rate, &rendered.master)?;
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
        write_audio(&file, options.format, options.sample_rate, audio)?;
    }
    Ok(1 + rendered.stems.len())
}

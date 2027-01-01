use crate::audio::{AudioCommand, AudioCore, render_project_to_wav};
use crate::formats::{export_midi, import_midi, load_audio, time_stretch};
use crate::input::{MidiNote, parse_midi};
use crate::model::*;
use crate::wav::load_wav;
use std::sync::Arc;

/// Los plugins reales no se pueden cargar juntos en un mismo proceso (abortan con
/// "free(): invalid pointer") y los editores necesitan una pantalla X: cada test que los usa se
/// vuelve a lanzar solo, con un Xvfb propio y sin tocar el audio real. Si falta un plugin se salta
/// con un aviso. Devuelve true en el proceso padre, que ya comprobó el resultado.
macro_rules! own_process {
    ($needs:expr) => {{
        fn f() {}
        let full = std::any::type_name_of_val(&f);
        let name = full.trim_end_matches("::f").split_once("::").unwrap().1;
        if crate::tests_features::run_in_own_process(name, $needs) {
            return;
        }
    }};
}

pub(crate) fn run_in_own_process(test: &str, needs: &[&str]) -> bool {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    if std::env::var_os("RUSTBEAT_OWN_PROCESS").is_some() {
        return false;
    }
    // carpetas donde se buscan los plugins: las estándar del usuario más CLAP_PATH y VST3_PATH
    let mut dirs: Vec<std::path::PathBuf> = ["CLAP_PATH", "VST3_PATH"]
        .iter()
        .filter_map(std::env::var_os)
        .flat_map(|v| std::env::split_paths(&v).collect::<Vec<_>>())
        .collect();
    if let Some(home) = std::env::var_os("HOME") {
        dirs.extend([".clap", ".vst3"].map(|d| std::path::Path::new(&home).join(d)));
    }
    for want in needs {
        let found = dirs.iter().any(|d| {
            std::fs::read_dir(d)
                .map(|r| r.flatten().any(|e| e.file_name().to_string_lossy().ends_with(want)))
                .unwrap_or(false)
        });
        if !found {
            eprintln!("SALTADO {test}: no está instalado {want}");
            return true;
        }
    }
    // de uno en uno: con la máquina cargada un bloque tarda más del plazo de 150 ms y el plugin
    // remoto se da por perdido antes de tiempo
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // en Linux, con un Xvfb propio para los editores; en Windows, el escritorio del usuario
    let mut xvfb = None;
    let mut display = String::new();
    if cfg!(target_os = "linux") {
        let Ok(mut server) = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", "1280x800x24"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            eprintln!("SALTADO {test}: no hay Xvfb");
            return true;
        };
        BufReader::new(server.stdout.take().unwrap()).read_line(&mut display).unwrap();
        xvfb = Some(server);
    }
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env("RUSTBEAT_OWN_PROCESS", "1")
        .env("WINIT_UNIX_BACKEND", "x11")
        .env("PIPEWIRE_REMOTE", "/nonexistent")
        .env_remove("WAYLAND_DISPLAY")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if xvfb.is_some() {
        command.env("DISPLAY", format!(":{}", display.trim()));
    }
    let child = command.spawn().unwrap();
    let id = child.id();
    // ponytail: tope de 3 min por test; el hijo se mata si se cuelga
    let watchdog = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(180));
        #[cfg(unix)]
        unsafe {
            libc::kill(id as i32, libc::SIGKILL);
        }
    });
    let out = child.wait_with_output().unwrap();
    if let Some(mut server) = xvfb {
        let _ = server.kill();
        let _ = server.wait();
    }
    drop(watchdog);
    assert!(
        out.status.success(),
        "{test} falló en su propio proceso:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    true
}

fn tmp(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("flrs_{}_{name}", std::process::id()))
}

fn tone(seconds: f32, hz: f32) -> SampleBuffer {
    let v: Vec<f32> = (0..(44100.0 * seconds) as usize)
        .map(|i| (i as f32 / 44100.0 * hz * std::f32::consts::TAU).sin() * 0.4)
        .collect();
    SampleBuffer {
        name: "tono".into(),
        sample_rate: 44100,
        left: v.clone(),
        right: v,
    }
}

fn energy(v: &[f32]) -> f32 {
    (v.iter().map(|s| s * s).sum::<f32>() / v.len() as f32).sqrt()
}

/// Proyecto vacío con un clip de audio de 4 s en el inserto 1
fn clip_project() -> ProjectState {
    let mut p = ProjectState::new_empty();
    p.loop_mode = LoopMode::Song;
    p.bpm = 120.0;
    p.metronome_enabled = false;
    p.playlist_clips.clear();
    p.samples.insert("t".into(), Arc::new(tone(4.0, 220.0)));
    assert!(p.add_audio_clip("t", 0.0, 1));
    p
}

/// Los canales nuevos van al Maestro; estas pruebas necesitan sus inserciones, así que se mandan a mano
fn route_channels_to_inserts(p: &mut ProjectState) {
    for (i, c) in p.channels.iter_mut().enumerate() {
        c.mixer_track = i + 1;
    }
}

fn render(core: &mut AudioCore, frames: usize) -> Vec<f32> {
    let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
    core.render_block(&mut l, &mut r);
    l
}

#[test]
fn old_project_files_still_open() {
    let p: ProjectState = serde_json::from_str(include_str!("../tests/fixtures/v1.flrs")).unwrap();
    assert!(!p.playlist_clips.is_empty());
    assert!(
        p.playlist_clips
            .iter()
            .all(|c| matches!(c.kind, ClipKind::Pattern))
    );
}

#[test]
fn samples_are_stored_compactly_and_survive() {
    let p = clip_project();
    let json = serde_json::to_string(&p).unwrap();
    assert!(
        json.len() < 4 * 44100 * 2 * 4,
        "demasiado grande: {}",
        json.len()
    );
    let back: ProjectState = serde_json::from_str(&json).unwrap();
    let (a, b) = (&p.samples["t"], &back.samples["t"]);
    assert_eq!(a.left.len(), b.left.len());
    assert!(
        a.left
            .iter()
            .zip(&b.left)
            .all(|(x, y)| (x - y).abs() < 1e-3)
    );
}

#[test]
fn imports_mp3_flac_ogg() {
    let src = tmp("src.wav");
    crate::wav::write_wav_stereo_i16(&src, 44100, &tone(1.0, 440.0).left, &tone(1.0, 440.0).right)
        .unwrap();
    for ext in ["mp3", "flac", "ogg"] {
        let out = tmp(&format!("a.{ext}"));
        let ok = std::process::Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-i"])
            .arg(&src)
            .arg(&out)
            .status()
            .unwrap()
            .success();
        assert!(ok, "ffmpeg no pudo crear {ext}");
        let buf = load_audio(&out).unwrap_or_else(|e| panic!("{ext}: {e}"));
        assert!(
            (buf.left.len() as i64 - 44100).abs() < 4000,
            "{ext}: {}",
            buf.left.len()
        );
        assert!(energy(&buf.left) > 0.1, "{ext} en silencio");
        let _ = std::fs::remove_file(out);
    }
    let _ = std::fs::remove_file(src);
}

#[test]
fn midi_export_import_roundtrip() {
    let mut p = ProjectState::new_empty();
    let ch = p.selected_channel_id.clone();
    let wanted = vec![(0.0, 2.0, 60), (2.0, 1.0, 64), (14.0, 6.0, 67)];
    p.active_pattern_mut()
        .unwrap()
        .channels
        .get_mut(&ch)
        .unwrap()
        .notes = wanted
        .iter()
        .enumerate()
        .map(|(i, &(s, d, n))| NoteEvent {
            id: i as u64,
            pitch: n,
            start_step: s,
            duration_steps: d,
            velocity: 0.8,
            pan: 0.0,
            slide: false,
        })
        .collect();
    let path = tmp("x.mid");
    export_midi(&p, &path).unwrap();
    p.active_pattern_mut()
        .unwrap()
        .channels
        .get_mut(&ch)
        .unwrap()
        .notes
        .clear();
    assert_eq!(import_midi(&mut p, &path).unwrap(), 3);
    let mut got: Vec<(f32, f32, i32)> = p.active_pattern().unwrap().channels[&ch]
        .notes
        .iter()
        .map(|n| (n.start_step, n.duration_steps, n.pitch))
        .collect();
    got.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(got, wanted);
    assert_eq!(p.active_pattern().unwrap().length_steps, 32);
    let _ = std::fs::remove_file(path);
}

#[test]
fn midi_messages_are_parsed() {
    assert_eq!(
        parse_midi(&[0x90, 60, 127]),
        Some(MidiNote { channel: 0,
            note: 60,
            velocity: 1.0
        })
    );
    assert_eq!(
        parse_midi(&[0x80, 60, 40]),
        Some(MidiNote { channel: 0,
            note: 60,
            velocity: 0.0
        })
    );
    assert_eq!(
        parse_midi(&[0x93, 60, 0]),
        Some(MidiNote { channel: 3,
            note: 60,
            velocity: 0.0
        })
    );
    assert_eq!(parse_midi(&[0xB0, 1, 2]), None);
}

#[test]
fn midi_note_sounds_on_selected_channel() {
    let mut core = AudioCore::new(44100.0, ProjectState::new_trap_demo());
    core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0,
        note: 60,
        velocity: 0.9,
    }));
    assert!(energy(&render(&mut core, 4096)) > 0.001);
}

#[test]
fn audio_clip_follows_seek_and_stop() {
    let mut core = AudioCore::new(44100.0, clip_project());
    assert!(energy(&render(&mut core, 2048)) < 1e-6, "sin Play no suena");
    // saltar al medio del clip: debe sonar aunque no pasemos por su inicio
    core.handle_command(AudioCommand::SeekStep(16.0));
    core.handle_command(AudioCommand::Play);
    assert!(energy(&render(&mut core, 4096)) > 0.05);
    core.handle_command(AudioCommand::Stop);
    assert!(energy(&render(&mut core, 4096)) < 1e-6);
}

#[test]
fn recording_disables_song_loop() {
    let mut core = AudioCore::new(44100.0, clip_project());
    core.handle_command(AudioCommand::SetRecording(true));
    core.handle_command(AudioCommand::SeekStep(60.0));
    core.handle_command(AudioCommand::Play);
    render(&mut core, 44100 * 2);
    assert!(core.playhead_step > 70.0, "{}", core.playhead_step);
}

#[test]
fn send_feeds_later_insert() {
    let mut p = clip_project();
    p.mixer_tracks[1].volume = 1.0;
    let level = |p: ProjectState| {
        let mut core = AudioCore::new(44100.0, p);
        core.handle_command(AudioCommand::Play);
        energy(&render(&mut core, 8192))
    };
    let dry = level(p.clone());
    p.mixer_tracks[1].sends = vec![(2, 1.0)];
    assert!(level(p.clone()) > dry * 1.4);
    p.mixer_tracks[2].muted = true;
    assert!((level(p) - dry).abs() < 0.01);
}

/// Un envío añadido con el motor ya en marcha (no al crear `AudioCore`) debe sonar en el siguiente
/// bloque: la configuración de retardos (`Compensation`) tiene que recalcularse para la pista
/// destino, y no solo cuando el proyecto se crea.
#[test]
fn adding_a_send_while_running_is_heard_immediately() {
    let mut p = clip_project();
    p.mixer_tracks[1].volume = 1.0;
    p.mixer_tracks[1].route_to_master = false;
    let mut core = AudioCore::new(44100.0, p.clone());
    core.handle_command(AudioCommand::Play);
    assert_eq!(
        energy(&render(&mut core, 8192)),
        0.0,
        "sin envío ni ruta al Maestro, no debe sonar nada"
    );
    let mut fed = p.clone();
    fed.mixer_tracks[1].sends = vec![(2, 1.0)];
    core.handle_command(AudioCommand::SyncProject(Box::new(fed)));
    assert!(
        energy(&render(&mut core, 8192)) > 0.0,
        "el envío añadido con el motor en marcha debe sonar en el bloque siguiente"
    );
}

#[test]
fn sidechain_ducks_target() {
    let mut p = clip_project();
    // pista 2 dispara (silenciada en la mezcla), pista 1 se agacha
    p.samples.insert("k".into(), Arc::new(tone(4.0, 60.0)));
    assert!(p.add_audio_clip("k", 0.0, 2));
    p.mixer_tracks[2].muted = true;
    let level = |p: ProjectState| {
        let mut core = AudioCore::new(44100.0, p);
        core.handle_command(AudioCommand::Play);
        energy(&render(&mut core, 8192))
    };
    let free = level(p.clone());
    p.mixer_tracks[1].sidechain = Some((2, 1.0));
    assert!(level(p) < free * 0.35);
}

#[test]
fn automation_fades_master_in_exported_wav() {
    let mut p = clip_project();
    p.add_automation_clip(AutoTarget::MasterVolume, 0.0);
    let clip = p.playlist_clips.last_mut().unwrap();
    assert_ne!(clip.track_index, 0, "no debe pisar el clip de audio");
    let ClipKind::Automation { points, .. } = &mut clip.kind else {
        panic!()
    };
    *points = vec![(0.0, 0.0), (32.0, 0.8)];
    let path = tmp("auto.wav");
    render_project_to_wav(&p, &path, LoopMode::Song).unwrap();
    let w = load_wav(&path).unwrap();
    assert!(energy(&w.left[0..4000]) * 5.0 < energy(&w.left[88200..92200]));
    let _ = std::fs::remove_file(path);
}

#[test]
fn automation_interpolates() {
    let pts = [(0.0, 0.0), (10.0, 1.0)];
    assert_eq!(automation_value(&pts, 5.0), Some(0.5));
    assert_eq!(automation_value(&pts, 99.0), Some(1.0));
    assert_eq!(automation_value(&[], 1.0), None);
}

#[test]
fn slices_play_different_parts() {
    // primera mitad en silencio, segunda con tono
    let mut buf = tone(1.0, 300.0);
    for v in buf.left.iter_mut().chain(buf.right.iter_mut()).take(22050) {
        *v = 0.0;
    }
    buf.left[22050..].fill(0.3);
    buf.right = buf.left.clone();
    buf.right[..22050].fill(0.0);
    let mut p = ProjectState::new_empty();
    let id = p.add_channel_sampler("s".into(), Arc::new(buf));
    let ChannelInstrument::Sampler(s) = &mut p
        .channels
        .iter_mut()
        .find(|c| c.id == id)
        .unwrap()
        .instrument
    else {
        panic!()
    };
    s.slices = 2;
    let level = |note| {
        let mut core = AudioCore::new(44100.0, p.clone());
        core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0,
            note,
            velocity: 1.0,
        }));
        energy(&render(&mut core, 8192))
    };
    assert!(level(60) < 1e-4, "{}", level(60));
    assert!(level(61) > 0.02, "{}", level(61));
}

#[test]
fn time_stretch_changes_length_not_pitch() {
    let src = tone(1.0, 440.0);
    let out = time_stretch(&src, 66150);
    assert_eq!(out.left.len(), 66150);
    let body = &out.left[4410..61740];
    let crossings = body
        .windows(2)
        .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
        .count() as f32;
    let hz = crossings / (body.len() as f32 / 44100.0);
    assert!((hz - 440.0).abs() < 12.0, "tono {hz}");
    assert!((energy(body) - energy(&src.left)).abs() < 0.06);
}

/// Necesita el puerto ALSA "Midi Through" y aplaymidi:  cargo test -- --ignored midi_hardware
#[test]
#[ignore]
fn midi_hardware_path() {
    let mut p = ProjectState::new_empty();
    let ch = p.selected_channel_id.clone();
    p.active_pattern_mut()
        .unwrap()
        .channels
        .get_mut(&ch)
        .unwrap()
        .notes = vec![NoteEvent {
        id: 1,
        pitch: 64,
        start_step: 0.0,
        duration_steps: 2.0,
        velocity: 1.0,
        pan: 0.0,
        slide: false,
    }];
    let path = tmp("hw.mid");
    export_midi(&p, &path).unwrap();
    let (tx, rx) = crossbeam_channel::unbounded();
    let hub = crate::input::MidiHub::new(tx);
    println!("puertos: {:?}", hub.ports);
    assert!(
        std::process::Command::new("aplaymidi")
            .args(["-p", "14:0"])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    std::thread::sleep(std::time::Duration::from_millis(300));
    let ui: Vec<MidiNote> = hub.events.try_iter().collect();
    assert!(
        ui.contains(&MidiNote { channel: 0,
            note: 64,
            velocity: 1.0
        }),
        "{ui:?}"
    );
    assert!(
        ui.contains(&MidiNote { channel: 0,
            note: 64,
            velocity: 0.0
        }),
        "{ui:?}"
    );
    assert!(
        rx.try_iter()
            .any(|c| matches!(c, AudioCommand::MidiInput(n) if n.data1 == 64))
    );
}

/// Comprueba el reloj MIDI maestro contra el mismo puerto ALSA "Midi Through" que usa
/// `midi_hardware_path`: como es un puerto de paso, lo que `MasterSyncSender` manda por él se
/// puede leer de vuelta conectándose a él como entrada.  cargo test -- --ignored master_sync_hardware
#[test]
#[ignore]
fn master_sync_hardware_path() {
    use crate::audio::AudioTelemetry;
    use crate::midi_sync::MasterSyncSender;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};

    const PORT: &str = "Midi Through:Midi Through Port-0 14:0";
    let midi_in = midir::MidiInput::new("rustbeat-test").unwrap();
    let port = midi_in
        .ports()
        .into_iter()
        .find(|p| midi_in.port_name(p).as_deref() == Ok(PORT))
        .expect("necesita el puerto ALSA \"Midi Through\"");
    let received = Arc::new(Mutex::new(Vec::<u8>::new()));
    let received_cb = received.clone();
    let _conn = midi_in
        .connect(
            &port,
            "rustbeat-test-in",
            move |_, msg, _| received_cb.lock().unwrap().extend_from_slice(msg),
            (),
        )
        .unwrap();

    let telemetry = Arc::new(AudioTelemetry::new("test".into()));
    let sender = MasterSyncSender::start(PORT, telemetry.clone(), false, 0.0)
        .expect("no se pudo abrir el puerto de salida");

    telemetry.is_playing.store(true, Ordering::Relaxed);
    // Avanza la posición como lo haría el motor de audio, buffer a buffer: cada paso son 6 ticks
    // (24 ticks/negra, 4 pasos/negra), así que 40 pasos deberían mandar ~235 ticks en total. Con
    // el umbral de "esto es un seek" puesto demasiado bajo, cada paso se confundiría con un seek
    // y solo llegarían unos 40 (uno por paso) en vez de los ~235 reales: por eso el umbral importa
    // y por eso la comprobación de abajo pide bastante más de 40.
    for step in 0..40 {
        telemetry.playhead_step_bits.store((step as f32).to_bits(), Ordering::Relaxed);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::thread::sleep(std::time::Duration::from_millis(50));
    telemetry.is_playing.store(false, Ordering::Relaxed);
    std::thread::sleep(std::time::Duration::from_millis(50));
    drop(sender);
    std::thread::sleep(std::time::Duration::from_millis(50));

    let bytes = received.lock().unwrap().clone();
    assert!(bytes.first() == Some(&0xfa), "debe empezar con Start (0xFA): {bytes:?}");
    assert!(
        bytes.iter().filter(|&&b| b == 0xf8).count() >= 200,
        "no deben perderse ticks por confundir el avance normal con un seek: {bytes:?}"
    );
    assert!(bytes.last() == Some(&0xfc), "debe acabar con Stop (0xFC): {bytes:?}");
}

/// Graba 3 s de la entrada indicada por PIPEWIRE_NODE (usar una salida virtual, no el micrófono)
#[test]
#[ignore]
fn recorder_hardware_path() {
    assert!(
        std::env::var("PIPEWIRE_NODE").is_ok(),
        "define PIPEWIRE_NODE"
    );
    let rec = crate::input::Recorder::start().unwrap();
    std::thread::sleep(std::time::Duration::from_secs(3));
    let live = rec.peaks().lock().iter().fold(0.0f32, |m, v| m.max(*v));
    println!("pico en directo {live:.3}");
    assert!(live > 0.05, "la onda en directo debe llenarse mientras se graba");
    let buf = rec.finish("toma".into()).unwrap();
    println!(
        "{} muestras a {} Hz, rms {}",
        buf.left.len(),
        buf.sample_rate,
        energy(&buf.left)
    );
    assert!(buf.left.len() as u32 > buf.sample_rate * 2);
    assert!(energy(&buf.left) > 0.02, "silencio");
    let body = &buf.left[buf.left.len() / 4..buf.left.len() * 3 / 4];
    let hz = body
        .windows(2)
        .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
        .count() as f32
        / (body.len() as f32 / buf.sample_rate as f32);
    println!("frecuencia grabada: {hz:.0} Hz");
    assert!((hz - 440.0).abs() < 15.0, "no es el tono de prueba");
}

#[test]
fn param_eq_audio_matches_drawn_curve() {
    use crate::eq::{BandKind, ParamEqDsp, default_bands, magnitude_db};
    let mut bands = default_bands();
    // plano por defecto
    assert!(magnitude_db(&bands, 1000.0, 44100.0).abs() < 0.01);
    bands[3].freq = 1000.0;
    bands[3].gain_db = 12.0;
    let measured = |bands: &[crate::eq::EqBand], hz: f32| {
        let src = tone(1.0, hz);
        let mut dsp = ParamEqDsp::default();
        let out: Vec<f32> = src
            .left
            .iter()
            .map(|&x| dsp.process(x, x, bands, 44100.0).0)
            .collect();
        20.0 * (energy(&out[4410..]) / energy(&src.left[4410..])).log10()
    };
    assert!((measured(&bands, 1000.0) - 12.0).abs() < 0.5);
    assert!(measured(&bands, 100.0).abs() < 0.5);
    bands[0].kind = BandKind::HighPass;
    bands[0].freq = 500.0;
    for hz in [100.0, 500.0, 1000.0, 4000.0] {
        let drawn = magnitude_db(&bands, hz, 44100.0);
        assert!((measured(&bands, hz) - drawn).abs() < 0.5, "{hz} Hz");
    }
}

#[test]
fn keyboard_piano_ignores_shortcuts() {
    use crate::ui::toolbar::piano_press_allowed;
    assert!(piano_press_allowed(false, false));
    assert!(!piano_press_allowed(true, false));
    assert!(!piano_press_allowed(false, true));
}

fn render_song(p: &ProjectState, frames: usize) -> Vec<f32> {
    let mut core = AudioCore::new(44100.0, p.clone());
    core.handle_command(AudioCommand::Play);
    render(&mut core, frames)
}

#[test]
fn splitting_clips_does_not_change_the_sound() {
    // clip de audio
    let mut p = clip_project();
    let whole = render_song(&p, 44100);
    let id = p.playlist_clips[0].id;
    assert!(crate::edit::split_clip(&mut p, id, 3.0));
    assert_eq!(p.playlist_clips.len(), 2);
    let cut = render_song(&p, 44100);
    assert!(whole.iter().zip(&cut).all(|(a, b)| (a - b).abs() < 1e-4));
    p.playlist_clips[1].muted = true;
    assert!(
        energy(&render_song(&p, 44100)[22050..]) < 1e-5,
        "la mitad silenciada no suena"
    );

    // clip de patrón (sintes y batería de la demo)
    let mut p = ProjectState::new_house();
    p.loop_mode = LoopMode::Song;
    let whole = render_song(&p, 88200);
    let ids: Vec<u64> = p.playlist_clips.iter().map(|c| c.id).collect();
    for id in ids {
        let c = p.playlist_clips.iter().find(|c| c.id == id).unwrap();
        let at = c.start_step + 6.0;
        crate::edit::split_clip(&mut p, id, at);
    }
    let cut = render_song(&p, 88200);
    let difference: Vec<f32> = whole.iter().zip(&cut).map(|(a, b)| a - b).collect();
    // el ruido de la batería usa una semilla por golpe: se compara en nivel
    assert!(
        energy(&difference) < energy(&whole) * 0.2,
        "{} {}",
        energy(&difference),
        energy(&whole)
    );
}

#[test]
fn notes_copy_move_and_paste_as_a_block() {
    use crate::edit::*;
    let note = |id, pitch, start| NoteEvent {
        id,
        pitch,
        start_step: start,
        duration_steps: 2.0,
        velocity: 0.8,
        pan: 0.0,
        slide: false,
    };
    let mut notes = vec![note(1, 60, 0.0), note(2, 67, 4.0)];
    let both: std::collections::HashSet<u64> = [1, 2].into();
    // tope por la izquierda y por arriba sin deformar el bloque
    move_notes(&mut notes, &both, -5.0, 100, 16.0, (36, 84));
    assert_eq!(
        (
            notes[0].start_step,
            notes[0].pitch,
            notes[1].start_step,
            notes[1].pitch
        ),
        (0.0, 77, 4.0, 84)
    );
    let clipboard = copy_notes(&notes, &both);
    let mut next = 10;
    let added = paste_notes(&mut notes, &clipboard, 8.0, 16.0, &mut next);
    assert_eq!(added.len(), 2);
    assert_eq!(
        notes
            .iter()
            .filter(|n| added.contains(&n.id))
            .map(|n| n.start_step)
            .collect::<Vec<_>>(),
        vec![8.0, 12.0]
    );
}

#[test]
fn project_files_recent_and_autosave() {
    use crate::files::*;
    let dir = tmp("config");
    let path = dir.join("cancion.flrs");
    save_project(&ProjectState::new_house(), &path).unwrap();
    assert_eq!(
        load_project(&path).unwrap().name,
        ProjectState::new_house().name
    );
    let mut recent = Vec::new();
    add_recent(&dir, &mut recent, &path);
    add_recent(&dir, &mut recent, &path);
    assert_eq!(load_recent(&dir), vec![path.clone()]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn old_projects_gain_the_new_tracks() {
    let dir = tmp("upgrade");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("v1.flrs");
    std::fs::write(&path, include_str!("../tests/fixtures/v1.flrs")).unwrap();
    let mut p = crate::files::load_project(&path).unwrap();
    assert_eq!(p.mixer_tracks.len(), MIXER_TRACKS);
    assert_eq!(p.playlist_tracks.len(), PLAYLIST_TRACKS);
    assert!(p.mixer_tracks.iter().enumerate().all(|(i, t)| t.index == i));
    // el último inserto suena
    p.samples.insert("t".into(), Arc::new(tone(1.0, 220.0)));
    p.playlist_clips.clear();
    p.loop_mode = LoopMode::Song;
    p.add_audio_clip("t", 0.0, MAX_INSERT);
    assert!(energy(&render_song(&p, 8192)) > 0.05);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn audio_fades_shape_the_clip() {
    let mut p = clip_project();
    p.playlist_clips[0].fade_in = 4.0;
    let out = render_song(&p, 44100);
    assert!(energy(&out[0..2000]) < energy(&out[30000..32000]) * 0.2);
}

#[test]
fn slide_note_bends_the_playing_voice() {
    let mut p = ProjectState::new_empty();
    let id = p.add_channel_synth("3xOsc Sub");
    let note = |nid, pitch, start, dur, slide| NoteEvent {
        id: nid,
        pitch,
        start_step: start,
        duration_steps: dur,
        velocity: 0.9,
        pan: 0.0,
        slide,
    };
    p.active_pattern_mut()
        .unwrap()
        .channels
        .get_mut(&id)
        .unwrap()
        .notes = vec![note(1, 48, 0.0, 12.0, false), note(2, 60, 4.0, 2.0, true)];
    let mut core = AudioCore::new(44100.0, p);
    // 7 pasos: el deslizamiento empieza en el 4 y dura 2
    let frames = (7.0 * 44100.0 * 60.0 / core.project.bpm / 4.0) as usize;
    core.handle_command(AudioCommand::Play);
    render(&mut core, frames);
    assert_eq!(
        core.synth_voices.len(),
        1,
        "la nota deslizante no crea otra voz"
    );
    assert!((core.synth_voices[0].bend_semitones() - 12.0).abs() < 0.1);
}

#[test]
fn chord_strum_and_arpeggio() {
    use crate::edit::*;
    let mut notes = vec![NoteEvent {
        id: 1,
        pitch: 60,
        start_step: 0.0,
        duration_steps: 4.0,
        velocity: 0.8,
        pan: 0.0,
        slide: false,
    }];
    let mut selected: std::collections::HashSet<u64> = [1].into();
    let mut next = 1;
    add_chord(&mut notes, &mut selected, &[4, 7], 84, &mut next);
    assert_eq!(
        notes.iter().map(|n| n.pitch).collect::<Vec<_>>(),
        vec![60, 64, 67]
    );
    let mut strummed = notes.clone();
    strum(&mut strummed, &selected, 0.25);
    assert_eq!(
        strummed.iter().map(|n| n.start_step).collect::<Vec<_>>(),
        vec![0.0, 0.25, 0.5]
    );
    arpeggiate(&mut notes, &mut selected, 1.0, &mut next);
    assert_eq!(
        notes.iter().map(|n| n.pitch).collect::<Vec<_>>(),
        vec![60, 64, 67, 60]
    );
}

#[test]
fn collapsed_groups_hide_children_and_automation_moves_values() {
    let mut p = ProjectState::new_empty();
    p.playlist_tracks[1].grouped = true;
    p.playlist_tracks[2].grouped = true;
    p.playlist_tracks[0].collapsed = true;
    assert_eq!(p.visible_tracks()[..3], [0, 3, 4]);
    p.add_automation_clip(AutoTarget::MasterVolume, 0.0);
    let ClipKind::Automation { points, .. } = &mut p.playlist_clips.last_mut().unwrap().kind else {
        panic!()
    };
    *points = vec![(0.0, 0.0), (16.0, 1.0)];
    p.apply_automation(8.0);
    assert!((p.master_volume - 0.625).abs() < 1e-3);
}

#[test]
fn browser_lists_only_sounds_and_previews_them() {
    let dir = tmp("sonidos");
    std::fs::create_dir_all(dir.join("bombos")).unwrap();
    for f in ["b.WAV", "a.mp3", "notas.txt", ".oculto.wav"] {
        std::fs::write(dir.join(f), b"x").unwrap();
    }
    let (folders, sounds) = crate::files::list_sounds(&dir);
    assert_eq!(folders.len(), 1);
    assert_eq!(
        sounds
            .iter()
            .map(|p| p.file_name().unwrap().to_str().unwrap())
            .collect::<Vec<_>>(),
        ["a.mp3", "b.WAV"]
    );
    crate::files::save_folders(&dir, &[dir.join("bombos")]);
    assert_eq!(crate::files::load_folders(&dir), vec![dir.join("bombos")]);
    let mut core = AudioCore::new(44100.0, ProjectState::new_empty());
    core.handle_command(AudioCommand::PreviewSample(Arc::new(tone(1.0, 220.0))));
    assert!(energy(&render(&mut core, 4096)) > 0.05);
    core.handle_command(AudioCommand::Panic);
    assert!(energy(&render(&mut core, 4096)) < 1e-5);
    std::fs::remove_dir_all(dir).unwrap();
}

fn process_effect(kind: EffectType, tweak: impl Fn(&mut MixerEffect), input: &[f32]) -> Vec<f32> {
    let mut fx = MixerEffect::new(1, kind);
    fx.mix = 1.0;
    tweak(&mut fx);
    let mut dsp = crate::dsp::EffectDspInstance::new(kind, 44100.0);
    assert!(dsp.matches(kind));
    input
        .iter()
        .map(|&x| dsp.process(x, x, &fx, 44100.0).0)
        .collect()
}

#[test]
fn new_modulation_effects_change_the_sound_without_blowing_up() {
    let src = tone(2.0, 440.0).left;
    for kind in [EffectType::Chorus, EffectType::Flanger, EffectType::Phaser] {
        let out = process_effect(kind, |f| f.p3 = 1.0, &src);
        assert!(
            out.iter().all(|v| v.is_finite() && v.abs() < 4.0),
            "{kind:?}"
        );
        let diff: Vec<f32> = out.iter().zip(&src).map(|(a, b)| a - b).collect();
        assert!(energy(&diff) > 0.03, "{kind:?} no hace nada");
    }
}

#[test]
fn limiter_and_soft_clipper_respect_their_ceiling() {
    let loud: Vec<f32> = tone(1.0, 220.0).left.iter().map(|v| v * 4.0).collect();
    let limited = process_effect(
        EffectType::Limiter,
        |f| {
            f.p1 = 0.5;
            f.p2 = 0.5
        },
        &loud,
    );
    let ceiling = 10f32.powf(-6.0 / 20.0);
    assert!(limited.iter().all(|v| v.abs() <= ceiling + 1e-4));
    assert!(energy(&limited) > 0.2);
    let clipped = process_effect(EffectType::SoftClipper, |f| f.p2 = 0.5, &loud);
    assert!(clipped.iter().all(|v| v.abs() <= 1.0));
}

#[test]
fn slicer_finds_the_hits() {
    // cuatro golpes con caída, uno cada 0,25 s
    let mut v = vec![0.0f32; 44100];
    for hit in 0..4 {
        for i in 0..8000 {
            v[hit * 11025 + i] = (i as f32 * 0.07).sin() * 0.8 * (-(i as f32) / 1500.0).exp();
        }
    }
    let buf = SampleBuffer {
        name: "loop".into(),
        sample_rate: 44100,
        left: v.clone(),
        right: v,
    };
    let points = crate::formats::detect_transients(&buf, 0.6);
    assert_eq!(points.len(), 4, "{points:?}");
    for (i, p) in points.iter().enumerate() {
        assert!((*p as i64 - i as i64 * 11025).abs() < 500, "{points:?}");
    }
}

#[test]
fn cubic_interpolation_never_reads_outside_the_selected_range() {
    use crate::dsp::SamplerVoice;
    // Silencio en [0, 8) y un pico fuerte justo después: con interpolación cúbica, los taps
    // externos (i0/i3) no deben asomarse fuera del tramo seleccionado para "oler" ese pico.
    let mut v = vec![0.0f32; 20];
    for s in v.iter_mut().skip(8) {
        *s = 1.0;
    }
    let buf = Arc::new(SampleBuffer {
        name: "x".into(),
        sample_rate: 44100,
        left: v.clone(),
        right: v,
    });
    let mut voice = SamplerVoice::new(
        0,
        buf,
        60,
        0.0,
        0.9,
        0.0,
        0.9,
        0.001,
        0.05,
        18000.0,
        0,
        44100.0,
        crate::audio_settings::ResamplingQuality::Cubic,
    );
    voice.set_range(0, 8);
    let mut peak = 0.0f32;
    while !voice.is_done() {
        let (l, _) = voice.next_sample(44100.0);
        peak = peak.max(l.abs());
    }
    assert!(peak < 1e-6, "no debería oír nada del tramo [8, 20): peak={peak}");
}

#[test]
fn audio_edits_work_on_a_copy() {
    use crate::formats::{AudioEdit, edit_audio};
    let src = SampleBuffer {
        name: "x".into(),
        sample_rate: 44100,
        left: vec![0.0, 0.0, 0.25, 0.5, 0.0],
        right: vec![0.0, 0.0, 0.25, 0.5, 0.0],
    };
    assert_eq!(
        edit_audio(&src, AudioEdit::Reverse).left,
        vec![0.0, 0.5, 0.25, 0.0, 0.0]
    );
    assert_eq!(
        edit_audio(&src, AudioEdit::TrimSilence).left,
        vec![0.25, 0.5]
    );
    assert!((edit_audio(&src, AudioEdit::Normalize).left[3] - 0.98).abs() < 1e-6);
    assert_eq!(src.left[3], 0.5);
}

#[test]
fn spectrum_peaks_at_the_tone() {
    let src = tone(1.0, 1000.0);
    let n = crate::eq::SPECTRUM_SIZE;
    let spectrum = crate::eq::spectrum_db(&src.left[..n]);
    let peak = (0..spectrum.len())
        .max_by(|&a, &b| spectrum[a].total_cmp(&spectrum[b]))
        .unwrap();
    assert!((peak as f32 * 44100.0 / n as f32 - 1000.0).abs() < 30.0);
    // amplitud 0.4 = -8 dB
    assert!((spectrum[peak] + 8.0).abs() < 2.0, "{}", spectrum[peak]);
}

#[test]
fn pads_record_hits_into_the_pattern() {
    let mut p = ProjectState::new_trap_demo();
    let id = p.channels[0].id.clone();
    assert!(crate::ui::pads::record_step(&mut p, &id, 2.9));
    let data = &p.active_pattern().unwrap().channels[&id];
    assert!(data.steps[3].active || data.notes.iter().any(|n| n.start_step == 3.0));
}

#[test]
fn every_kind_of_change_is_detected_but_selection_is_not() {
    let base = ProjectState::new_trap_demo();
    let edits: [fn(&mut ProjectState); 6] = [
        |p| p.markers.push((0.0, "A".into())),
        |p| p.playlist_tracks[1].grouped = true,
        |p| p.playlist_tracks[0].name = "Voz".into(),
        |p| p.patterns[0].name = "Intro".into(),
        |p| p.mixer_tracks[40].volume = 0.5,
        |p| p.name = "Otra".into(),
    ];
    for (i, edit) in edits.iter().enumerate() {
        let mut p = base.clone();
        edit(&mut p);
        assert!(!base.same_content(&p), "cambio {i} no detectado");
    }
    let mut p = base.clone();
    p.selected_mixer_track = 5;
    p.selected_channel_id = p.channels[2].id.clone();
    p.loop_mode = LoopMode::Song;
    assert!(base.same_content(&p), "seleccionar no es editar");
}

#[test]
fn undo_has_one_step_per_commit_and_tracks_unsaved_changes() {
    use crate::history::History;
    let mut p = ProjectState::new_empty();
    let mut h = History::new(&p);
    assert!(!h.is_modified(&p) && !h.can_undo());
    p.markers.push((0.0, "A".into()));
    assert!(h.commit(&p));
    assert!(!h.commit(&p), "sin cambios no hay paso nuevo");
    p.markers.push((16.0, "B".into()));
    h.commit(&p);
    assert!(h.is_modified(&p));
    p.selected_mixer_track = 7;
    assert!(h.undo(&mut p));
    assert_eq!((p.markers.len(), p.selected_mixer_track), (1, 7));
    assert!(h.undo(&mut p));
    assert!(
        p.markers.is_empty() && !h.is_modified(&p),
        "deshacer todo = como estaba guardado"
    );
    assert!(h.redo(&mut p) && p.markers.len() == 1);
    h.mark_saved(&p);
    assert!(!h.is_modified(&p));
    h.mark_unsaved();
    assert!(h.is_modified(&p));
}

#[test]
fn lowering_undo_levels_trims_history_already_built_up() {
    use crate::history::History;
    let mut p = ProjectState::new_empty();
    let mut h = History::new(&p);
    for i in 0..5 {
        p.markers.push((i as f32, "M".into()));
        h.commit(&p);
    }
    assert!(h.can_undo());
    h.set_max_steps(2);
    // Los 3 pasos más antiguos se han descartado: solo caben los 2 últimos.
    for _ in 0..2 {
        assert!(h.undo(&mut p));
    }
    assert!(!h.undo(&mut p), "no debería quedar nada más que deshacer tras recortar a 2");
}

#[test]
fn redoing_past_the_undo_limit_after_lowering_it_still_respects_the_limit() {
    use crate::history::History;
    let mut p = ProjectState::new_empty();
    let mut h = History::new(&p);
    for i in 0..5 {
        p.markers.push((i as f32, "M".into()));
        h.commit(&p);
    }
    for _ in 0..5 {
        assert!(h.undo(&mut p));
    }
    h.set_max_steps(2);
    // Rehacer los 5 pasos no debería devolver más de los 2 que el límite permite conservar.
    for _ in 0..5 {
        h.redo(&mut p);
    }
    for _ in 0..2 {
        assert!(h.undo(&mut p));
    }
    assert!(!h.undo(&mut p), "rehacer no debería saltarse el límite bajado mientras tanto");
}

#[test]
fn automation_playback_is_not_a_user_change() {
    use crate::history::History;
    let mut p = ProjectState::new_empty();
    p.add_automation_clip(AutoTarget::MasterVolume, 0.0);
    let ClipKind::Automation { points, .. } = &mut p.playlist_clips.last_mut().unwrap().kind else {
        panic!()
    };
    *points = vec![(0.0, 0.1), (64.0, 0.9)];
    let mut h = History::new(&p);
    for step in [0.0, 20.0, 40.0] {
        p.apply_automation(step);
        h.absorb_automation(step);
    }
    assert!(!h.is_modified(&p) && !h.commit(&p));
}

#[test]
fn saving_drops_unused_audio_but_keeps_it_in_memory() {
    let mut p = clip_project();
    p.samples
        .insert("huerfano".into(), Arc::new(tone(0.5, 100.0)));
    let id = p.add_channel_sampler("usado".into(), Arc::new(tone(0.1, 200.0)));
    let path = tmp("limpio.flrs");
    crate::files::save_project(&p, &path).unwrap();
    let back = crate::files::load_project(&path).unwrap();
    let mut kept: Vec<&str> = back.samples.keys().map(|k| k.as_str()).collect();
    kept.sort();
    assert_eq!(kept, ["t", "usado"]);
    assert!(
        p.samples.contains_key("huerfano"),
        "deshacer lo puede necesitar"
    );
    p.channels.retain(|c| c.id != id);
    p.drop_unused_samples();
    assert_eq!(p.samples.len(), 1);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn autosaves_keep_several_copies_per_session() {
    use crate::files::*;
    let dir = tmp("copias");
    let project = ProjectState::new_empty();
    for session in 1..=10u64 {
        for number in 0..7 {
            save_project(&project, &autosave_file(&dir, session, number)).unwrap();
        }
    }
    std::fs::write(dir.join("autoguardado.flrs"), "{}").unwrap();
    prune_autosaves(&dir);
    let list = list_autosaves(&dir);
    // 8 sesiones x 5 copias + la del formato antiguo, que no se borra
    assert_eq!(list.len(), 41);
    assert!(!autosave_file(&dir, 2, 0).exists() && autosave_file(&dir, 3, 4).exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn clicking_a_step_toggles_it_exactly_once() {
    use crate::ui::channel_rack::step_gesture;
    let mut paint = None;
    let mut step = false;
    // pulsar, mantener varios fotogramas y soltar
    for (pressed, down) in [(true, true), (false, true), (false, true), (false, false)] {
        if let Some(v) = step_gesture(pressed, down, true, step, &mut paint) {
            step = v;
        }
    }
    assert!(step, "un clic debe encender el paso y dejarlo encendido");
    assert_eq!(
        step_gesture(true, true, true, step, &mut paint),
        Some(false)
    );
    // arrastrando sobre otro paso se pinta el mismo valor; sin pulsar antes, nada
    assert_eq!(
        step_gesture(false, true, true, true, &mut paint),
        Some(false)
    );
    assert_eq!(step_gesture(false, true, true, false, &mut None), None);
}

fn song_with_send() -> ProjectState {
    let mut p = clip_project();
    p.mixer_tracks[1].sends = vec![(2, 0.8)];
    p
}

#[test]
fn exporting_uses_the_configured_resampling_quality_not_always_the_default() {
    use crate::audio_settings::ResamplingQuality;
    let mut p = ProjectState::new_empty();
    let id = p.add_channel_sampler("s".into(), Arc::new(tone(1.0, 220.0)));
    p.active_pattern_mut().unwrap().length_steps = 4;
    // +7 semitonos: velocidad de lectura ≈1.498, no entera, para que la fase caiga entre muestras
    // y de verdad se note la diferencia entre interpolar lineal o cúbico (con una relación entera
    // la fase siempre cae justo en una muestra y ambas leen exactamente lo mismo).
    p.active_pattern_mut().unwrap().channels.get_mut(&id).unwrap().notes = vec![NoteEvent {
        id: 1,
        pitch: 67,
        start_step: 0.0,
        duration_steps: 4.0,
        velocity: 0.6,
        pan: 0.0,
        slide: false,
    }];
    let linear = crate::export::render(&p, LoopMode::Pattern, 44100, false, ResamplingQuality::Linear).master.0;
    let cubic = crate::export::render(&p, LoopMode::Pattern, 44100, false, ResamplingQuality::Cubic).master.0;
    assert_ne!(
        linear, cubic,
        "exportar con Cúbica debería sonar distinto de exportar con Lineal (si no, el ajuste no está llegando al motor)"
    );
}

#[test]
fn mastering_raises_a_quiet_mix_towards_the_streaming_target_without_clipping() {
    use crate::export::master_buffer;
    let quiet: Vec<f32> = (0..44100)
        .map(|i| (i as f32 / 44100.0 * 220.0 * std::f32::consts::TAU).sin() * 0.05)
        .collect();
    let mut audio = (quiet.clone(), quiet);
    let before = energy(&audio.0);
    master_buffer(&mut audio, 44100);
    let after = energy(&audio.0);
    assert!(after > before * 2.0, "debería subir bastante el volumen: antes {before} después {after}");
    assert!(
        audio.0.iter().chain(audio.1.iter()).all(|s| s.abs() <= 1.0001),
        "el limitador no debería dejar pasar nada por encima de 0 dBFS"
    );
}

#[test]
fn mastering_keeps_an_already_loud_mix_from_clipping() {
    use crate::export::master_buffer;
    let loud: Vec<f32> = (0..44100)
        .map(|i| (i as f32 / 44100.0 * 220.0 * std::f32::consts::TAU).sin() * 0.98)
        .collect();
    let mut audio = (loud.clone(), loud);
    master_buffer(&mut audio, 44100);
    assert!(
        audio.0.iter().chain(audio.1.iter()).all(|s| s.abs() <= 1.0001),
        "una mezcla ya alta no debería acabar recortando"
    );
}

#[test]
fn exporting_playlist_tracks_separately_writes_one_file_per_used_track() {
    use crate::export::*;
    let mut p = ProjectState::new_empty();
    p.loop_mode = LoopMode::Song;
    p.bpm = 120.0;
    p.metronome_enabled = false;
    p.playlist_clips.clear();
    p.samples.insert("a".into(), Arc::new(tone(2.0, 220.0)));
    p.samples.insert("b".into(), Arc::new(tone(2.0, 440.0)));
    assert!(p.add_audio_clip("a", 0.0, 1));
    assert!(p.add_audio_clip("b", 0.0, 1));
    assert_eq!(p.playlist_clips[0].track_index, 0);
    assert_eq!(p.playlist_clips[1].track_index, 1);

    let out = tmp("playlist_tracks.wav");
    let options = Options {
        mode: LoopMode::Song,
        format: Format::Wav16,
        sample_rate: 44100,
        stems: false,
        multichannel: false,
        only: 0,
        resampling_quality: Default::default(),
        master: false,
        playlist_split: Some(false), mp3_bitrate_kbps: 192, ogg_bitrate_kbps: 192, flac_compression: 5, mono: false,
    };
    // Con 100 pistas de Playlist por defecto, solo las 2 que de verdad llevan un clip cuentan.
    let written = export_playlist_tracks(&p, &out, options, false).unwrap();
    assert_eq!(written, 2);
    let base = out.file_stem().unwrap().to_string_lossy();
    let track0 = out.with_file_name(format!("{base} - {}.wav", safe_name(&p.playlist_tracks[0].name)));
    let track1 = out.with_file_name(format!("{base} - {}.wav", safe_name(&p.playlist_tracks[1].name)));
    assert!(energy(&load_audio(&track0).unwrap().left) > 0.01, "la pista 0 debería sonar por sí sola");
    assert!(energy(&load_audio(&track1).unwrap().left) > 0.01, "la pista 1 debería sonar por sí sola");
}

#[test]
fn exporting_playlist_groups_bundles_grouped_tracks_into_one_file() {
    use crate::export::*;
    let mut p = ProjectState::new_empty();
    p.loop_mode = LoopMode::Song;
    p.bpm = 120.0;
    p.metronome_enabled = false;
    p.playlist_clips.clear();
    p.samples.insert("a".into(), Arc::new(tone(2.0, 220.0)));
    p.samples.insert("b".into(), Arc::new(tone(2.0, 440.0)));
    assert!(p.add_audio_clip("a", 0.0, 1));
    assert!(p.add_audio_clip("b", 0.0, 1));
    p.playlist_tracks[1].grouped = true; // pista 1 se une al grupo de la pista 0

    let out = tmp("playlist_groups.wav");
    let options = Options {
        mode: LoopMode::Song,
        format: Format::Wav16,
        sample_rate: 44100,
        stems: false,
        multichannel: false,
        only: 0,
        resampling_quality: Default::default(),
        master: false,
        playlist_split: Some(true), mp3_bitrate_kbps: 192, ogg_bitrate_kbps: 192, flac_compression: 5, mono: false,
    };
    let written = export_playlist_tracks(&p, &out, options, true).unwrap();
    assert_eq!(written, 1, "las dos pistas están en el mismo grupo: un solo archivo");
    let base = out.file_stem().unwrap().to_string_lossy();
    let group_file = out.with_file_name(format!("{base} - {}.wav", safe_name(&p.playlist_tracks[0].name)));
    assert!(energy(&load_audio(&group_file).unwrap().left) > 0.01, "el grupo debería llevar el audio de ambas pistas");
}

#[test]
fn compressed_loop_package_round_trips_the_project() {
    use crate::export::compressed_loop_package;
    use flate2::read::GzDecoder;
    use std::io::Read;
    let p = clip_project();
    let out = tmp("paquete.flrs.gz");
    compressed_loop_package(&p, &out).unwrap();
    let mut decoded = String::new();
    GzDecoder::new(std::fs::File::open(&out).unwrap())
        .read_to_string(&mut decoded)
        .unwrap();
    let reloaded: ProjectState = serde_json::from_str(&decoded).unwrap();
    assert_eq!(reloaded.playlist_clips.len(), p.playlist_clips.len());
    assert_eq!(reloaded.samples.len(), p.samples.len());
}

#[test]
fn project_structure_report_lists_patterns_tracks_and_mixer() {
    use crate::export::project_structure_report;
    let p = clip_project();
    let report = project_structure_report(&p);
    assert!(report.contains(&p.name));
    assert!(report.contains(&p.patterns[0].name));
    assert!(report.contains("Mezclador"));
    assert!(report.contains(&p.mixer_tracks[1].name));
}

#[test]
fn every_export_format_reloads_with_the_right_length() {
    use crate::export::*;
    let p = clip_project();
    for format in Format::ALL {
        for rate in [44100u32, 48000] {
            let path = tmp(&format!("e{rate}{:?}.{}", format, format.extension()));
            export(
                &p,
                &path,
                Options {
                    mode: LoopMode::Song,
                    format,
                    sample_rate: rate,
                    stems: false,
                multichannel: false, only: 0,
                    resampling_quality: Default::default(), master: false, playlist_split: None, mp3_bitrate_kbps: 192, ogg_bitrate_kbps: 192, flac_compression: 5, mono: false,
                },
            )
            .unwrap();
            let audio = load_audio(&path).unwrap_or_else(|e| panic!("{format:?}: {e}"));
            assert_eq!(audio.sample_rate, rate, "{format:?}");
            // 64 pasos a 120 BPM = 8 s, más 1,25 s de cola
            let seconds = audio.left.len() as f32 / rate as f32;
            assert!((seconds - 9.25).abs() < 0.15, "{format:?}: {seconds}");
            assert!(
                energy(&audio.left[..rate as usize]) > 0.05,
                "{format:?} en silencio"
            );
            std::fs::remove_file(path).unwrap();
        }
    }
}

#[test]
fn mono_option_downmixes_left_and_right_before_writing() {
    use crate::export::*;
    let options = Options {
        mode: LoopMode::Song,
        format: Format::Wav16,
        sample_rate: 44100,
        stems: false,
        multichannel: false,
        only: 0,
        resampling_quality: Default::default(),
        master: false,
        playlist_split: None,
        mp3_bitrate_kbps: 192,
        ogg_bitrate_kbps: 192,
        flac_compression: 5,
        mono: true,
    };
    let audio: Stereo = (vec![1.0, -1.0, 0.5], vec![-1.0, 1.0, 0.5]);
    let path = tmp("mono_downmix.wav");
    write_audio(&path, &options, &audio).unwrap();
    let back = load_audio(&path).unwrap();
    assert_eq!(back.left, back.right, "en mono, los dos canales deben ser idénticos");
    let expected = [0.0, 0.0, 0.5]; // promedio de audio.0/audio.1 por muestra
    for (got, want) in back.left.iter().zip(expected) {
        assert!((got - want).abs() < 0.01, "promedio esperado {want}, salió {got}");
    }

    let stereo_path = tmp("mono_downmix_stereo.wav");
    write_audio(&stereo_path, &Options { mono: false, ..options }, &audio).unwrap();
    let stereo_back = load_audio(&stereo_path).unwrap();
    assert_ne!(stereo_back.left, stereo_back.right, "sin mono, los canales deben seguir siendo distintos");

    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(stereo_path).unwrap();
}

#[test]
fn mp3_bitrate_and_flac_compression_options_reach_ffmpeg() {
    use crate::export::*;
    let p = clip_project();
    let base = Options {
        mode: LoopMode::Song,
        format: Format::Mp3,
        sample_rate: 44100,
        stems: false,
        multichannel: false,
        only: 0,
        resampling_quality: Default::default(),
        master: false,
        playlist_split: None,
        mp3_bitrate_kbps: 64,
        ogg_bitrate_kbps: 192,
        flac_compression: 5, mono: false,
    };
    let low = tmp("bitrate_low.mp3");
    let high = tmp("bitrate_high.mp3");
    export(&p, &low, base).unwrap();
    export(&p, &high, Options { mp3_bitrate_kbps: 320, ..base }).unwrap();
    let low_size = std::fs::metadata(&low).unwrap().len();
    let high_size = std::fs::metadata(&high).unwrap().len();
    assert!(high_size > low_size, "320kbps ({high_size}) debería pesar más que 64kbps ({low_size})");
    std::fs::remove_file(low).unwrap();
    std::fs::remove_file(high).unwrap();
}

#[test]
fn export_dialog_estimates_duration_and_size_from_the_song_length() {
    use crate::export::{Format, Options, estimated_bars, estimated_bytes, estimated_duration_secs};
    let p = clip_project();
    // 64 pasos a 120 BPM = 8 s (ver every_export_format_reloads_with_the_right_length)
    let seconds = estimated_duration_secs(&p, LoopMode::Song);
    assert!((seconds - 8.0).abs() < 0.01, "{seconds}");
    // 64 pasos / 16 pasos por compás (4/4) = 4 compases
    assert_eq!(estimated_bars(&p, LoopMode::Song), 4);
    let options = Options {
        mode: LoopMode::Song,
        format: Format::Wav16,
        sample_rate: 44100,
        stems: false,
        multichannel: false,
        only: 0,
        resampling_quality: Default::default(),
        master: false,
        playlist_split: None,
        mp3_bitrate_kbps: 320,
        ogg_bitrate_kbps: 192,
        flac_compression: 5, mono: false,
    };
    let wav_bytes = estimated_bytes(seconds, &options);
    assert_eq!(wav_bytes, (8.0 * 44100.0 * 2.0 * 2.0) as u64);
    let mp3_bytes = estimated_bytes(seconds, &Options { format: Format::Mp3, ..options });
    assert_eq!(mp3_bytes, (8.0 * 320_000.0 / 8.0) as u64);
    assert!(mp3_bytes < wav_bytes, "el MP3 estimado debería pesar menos que el WAV");
    let low_bitrate_mp3 = estimated_bytes(
        seconds,
        &Options { format: Format::Mp3, mp3_bitrate_kbps: 64, ..options },
    );
    assert!(low_bitrate_mp3 < mp3_bytes, "bajar el bitrate debería reducir el tamaño estimado");
}

#[test]
fn wav_24_bits_keeps_the_detail() {
    use crate::wav::{Depth, write_wav};
    let source = tone(0.2, 333.0);
    let path = tmp("fino.wav");
    write_wav(&path, 44100, &source.left, &source.right, Depth::Int24).unwrap();
    let back = load_wav(&path).unwrap();
    assert!(
        source
            .left
            .iter()
            .zip(&back.left)
            .all(|(a, b)| (a - b).abs() < 1e-5)
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn stems_include_sends_and_skip_silent_tracks() {
    let rendered = crate::export::render(&song_with_send(), LoopMode::Song, 44100, true, Default::default());
    let tracks: Vec<usize> = rendered.stems.iter().map(|s| s.0).collect();
    assert_eq!(tracks, vec![1, 2]);
    assert!(
        energy(&rendered.stems[1].1.0[..44100]) > 0.05,
        "el envío aparece en la pista 2"
    );
    assert_eq!(rendered.stems[0].1.0.len(), rendered.master.0.len());
    assert_eq!(crate::export::safe_name("../a:b"), "___a_b");
}

#[test]
fn three_four_time_moves_bars_accents_and_midi() {
    let mut p = ProjectState::new_empty();
    assert_eq!(p.steps_per_bar(), 16.0);
    p.beats_per_bar = 3;
    assert_eq!(
        (p.steps_per_bar(), p.bar_start(25.0), p.song_length_steps()),
        (12.0, 24.0, 48.0)
    );
    p.add_pattern();
    assert_eq!(p.active_pattern().unwrap().length_steps, 12);
    // el metrónomo acentúa cada 12 pasos
    p.metronome_enabled = true;
    p.loop_mode = LoopMode::Song;
    let frames_per_step = (44100.0 * 15.0 / p.bpm) as usize;
    let mut core = AudioCore::new(44100.0, p.clone());
    core.handle_command(AudioCommand::Play);
    let out = render(&mut core, frames_per_step * 26);
    let beat = |step: usize| energy(&out[step * frames_per_step..step * frames_per_step + 600]);
    assert!(
        beat(12) > beat(4) * 1.1 && beat(24) > beat(16) * 1.1,
        "{} {} {}",
        beat(12),
        beat(4),
        beat(16)
    );
    // el compás viaja en el MIDI
    let ch = p.selected_channel_id.clone();
    p.active_pattern_mut()
        .unwrap()
        .channels
        .get_mut(&ch)
        .unwrap()
        .notes = vec![NoteEvent {
        id: 1,
        pitch: 60,
        start_step: 13.0,
        duration_steps: 1.0,
        velocity: 0.8,
        pan: 0.0,
        slide: false,
    }];
    let path = tmp("34.mid");
    export_midi(&p, &path).unwrap();
    p.beats_per_bar = 4;
    import_midi(&mut p, &path).unwrap();
    assert_eq!(
        (p.beats_per_bar, p.active_pattern().unwrap().length_steps),
        (3, 24)
    );
    let old: ProjectState =
        serde_json::from_str(include_str!("../tests/fixtures/v1.flrs")).unwrap();
    assert_eq!(old.beats_per_bar, 4);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn tempo_ramp_changes_song_length_but_not_audio_pitch() {
    let mut p = clip_project();
    p.add_automation_clip(AutoTarget::Tempo, 0.0);
    let (min, max) = AutoTarget::Tempo.range();
    let ClipKind::Automation { points, .. } = &mut p.playlist_clips.last_mut().unwrap().kind else {
        panic!()
    };
    // de 120 a 60 BPM en 64 pasos
    *points = vec![
        (0.0, (120.0 - min) / (max - min)),
        (64.0, (60.0 - min) / (max - min)),
    ];
    assert!((p.bpm_at(32.0).unwrap() - 90.0).abs() < 0.1);
    assert!(
        (p.bpm_at(500.0).unwrap() - 60.0).abs() < 0.1,
        "se mantiene el último valor"
    );
    let rendered = crate::export::render(&p, LoopMode::Song, 44100, false, Default::default());
    // integral de 15/bpm sobre 64 pasos = 16·ln 2 = 11,09 s, más la cola
    let seconds = rendered.master.0.len() as f32 / 44100.0;
    assert!(
        (seconds - (16.0 * std::f32::consts::LN_2 + 1.25)).abs() < 0.1,
        "{seconds}"
    );
    // el clip de audio sigue sonando a 220 Hz mientras el tempo baja
    let body = &rendered.master.0[44100..132300];
    let hz = body
        .windows(2)
        .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
        .count() as f32
        / 2.0;
    assert!((hz - 220.0).abs() < 2.0, "{hz}");
}

#[test]
fn fm_synth_adds_sidebands_and_releases() {
    use crate::fm::FmParams;
    let peaks = |modulator: f32| {
        let mut p = ProjectState::new_empty();
        let id = p.add_channel_fm("Órgano FM");
        let ChannelInstrument::Fm(f) = &mut p
            .channels
            .iter_mut()
            .find(|c| c.id == id)
            .unwrap()
            .instrument
        else {
            panic!()
        };
        f.algorithm = 0;
        f.feedback = 0.0;
        for (i, o) in f.operators.iter_mut().enumerate() {
            o.ratio = if i == 1 { 2.0 } else { 1.0 };
            o.level = match i {
                0 => 0.8,
                1 => modulator,
                _ => 0.0,
            };
            o.sustain = 1.0;
        }
        let mut core = AudioCore::new(44100.0, p);
        core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0,
            note: 69,
            velocity: 1.0,
        }));
        render(&mut core, 4096);
        let n = crate::eq::SPECTRUM_SIZE;
        let spectrum = crate::eq::spectrum_db(&render(&mut core, n));
        let found = (2..spectrum.len() - 2)
            .filter(|&i| spectrum[i] > -45.0 && (i - 2..=i + 2).all(|j| spectrum[j] <= spectrum[i]))
            .count();
        core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0,
            note: 69,
            velocity: 0.0,
        }));
        render(&mut core, 44100);
        assert!(core.fm_voices.is_empty(), "la nota soltada debe terminar");
        found
    };
    assert_eq!(peaks(0.0), 1, "sin modulación, un solo tono");
    assert!(peaks(0.4) >= 3, "con modulación aparecen armónicos");
    assert_eq!(FmParams::preset("no existe").preset_name, "Piano eléctrico");
}

#[test]
fn pitch_correction_snaps_to_the_nearest_note_and_keeps_length() {
    use crate::pitch::*;
    let measure = |buf: &SampleBuffer| {
        let body = &buf.left[8000..36000];
        let rising: Vec<f32> = body
            .windows(2)
            .enumerate()
            .filter(|(_, w)| w[0] <= 0.0 && w[1] > 0.0)
            .map(|(i, w)| i as f32 + -w[0] / (w[1] - w[0]))
            .collect();
        (rising.len() - 1) as f32 * 44100.0 / (rising[rising.len() - 1] - rising[0])
    };
    for (input, expected) in [(450.0, 440.0), (440.0, 440.0), (428.0, 440.0)] {
        let source = tone(1.0, input);
        let fixed = tune(&source, ScaleType::None, 0);
        assert_eq!(fixed.left.len(), source.left.len());
        let hz = measure(&fixed);
        assert!((hz - expected).abs() < 1.5, "{input} -> {hz}");
        assert!(
            (energy(&fixed.left[8000..36000]) - energy(&source.left[8000..36000])).abs() < 0.05
        );
    }
    // en Do mayor, un Do# va al Do o al Re
    let ratio = correction_ratio(277.18, ScaleType::Major, 0);
    assert!((ratio - 1.0).abs() > 0.04);
}

/// .flp mínimo construido a mano con la estructura documentada
fn tiny_flp(version: &str, record: usize) -> Vec<u8> {
    fn text(out: &mut Vec<u8>, id: u8, value: &str) {
        let bytes: Vec<u8> = value
            .encode_utf16()
            .chain([0])
            .flat_map(|c| c.to_le_bytes())
            .collect();
        out.push(id);
        out.push(bytes.len() as u8);
        out.extend(bytes);
    }
    let mut e = vec![199, version.len() as u8 + 1];
    e.extend(version.as_bytes());
    e.push(0);
    if version.starts_with("25") {
        e.extend([172, 1, 1, 0]);
    }
    e.push(156);
    e.extend(150_000u32.to_le_bytes());
    e.extend([17, 3, 18, 4]);
    e.extend([64, 0, 0, 21, 0]);
    text(&mut e, 203, "Kick");
    e.extend([65, 1, 0]);
    text(&mut e, 193, "Intro");
    let mut note = [0u8; 24];
    note[0..4].copy_from_slice(&96u32.to_le_bytes());
    note[8..12].copy_from_slice(&48u32.to_le_bytes());
    note[12] = 60;
    note[20] = 64;
    note[21] = 100;
    e.extend([224, 24]);
    e.extend(note);
    let mut clip = vec![0u8; record];
    clip[4..6].copy_from_slice(&20480u16.to_le_bytes());
    clip[6..8].copy_from_slice(&20481u16.to_le_bytes());
    clip[8..12].copy_from_slice(&288u32.to_le_bytes());
    clip[12..14].copy_from_slice(&497u16.to_le_bytes());
    e.extend([233, record as u8]);
    e.extend(clip);
    let mut file = b"FLhd".to_vec();
    file.extend(6u32.to_le_bytes());
    file.extend([0, 0, 1, 0, 96, 0]);
    file.extend(b"FLdt");
    file.extend((e.len() as u32).to_le_bytes());
    file.extend(e);
    file
}

#[test]
fn flp_import_reads_tempo_notes_and_clips() {
    for (version, record) in [("21.0.3.100", 60), ("25.2.5.5319", 80), ("20.8.0.1", 32)] {
        let report = crate::flp::import(
            &tiny_flp(version, record),
            &std::env::temp_dir(),
            None,
            "mini",
        )
        .unwrap();
        let p = report.project;
        assert_eq!(
            (p.bpm, p.beats_per_bar, p.channels.len()),
            (150.0, 3, 1),
            "{version}"
        );
        assert_eq!(p.channels[0].name, "Kick");
        assert!(matches!(
            p.channels[0].instrument,
            ChannelInstrument::Drum(_)
        ));
        let pattern = &p.patterns[0];
        assert_eq!((pattern.name.as_str(), pattern.length_steps), ("Intro", 12));
        let note = &pattern.channels[&p.channels[0].id].notes[0];
        assert_eq!(
            (note.start_step, note.duration_steps, note.pitch),
            (4.0, 2.0, 60)
        );
        let clip = &p.playlist_clips[0];
        assert_eq!(
            (clip.track_index, clip.length_steps),
            (2, 12.0),
            "{version}"
        );
    }
}

#[test]
fn flp_roundtrip_preserves_unmodified_bytes_and_known_edits() {
    let original = tiny_flp("25.2.5.5319", 80);
    let mut report = crate::flp::import(
        &original,
        &std::env::temp_dir(),
        None,
        "roundtrip",
    )
    .unwrap();
    let output = tmp("roundtrip.flp");
    crate::flp::save(&report.project, &output).unwrap();
    assert_eq!(std::fs::read(&output).unwrap(), original);

    report.project.bpm = 128.5;
    report.project.channels[0].name = "Kick editado".into();
    let pattern = &mut report.project.patterns[0];
    pattern.name = "Intro editado".into();
    pattern.channels.values_mut().next().unwrap().notes[0].pitch = 64;
    report.project.playlist_clips[0].start_step = 8.0;
    crate::flp::save(&report.project, &output).unwrap();

    let edited = std::fs::read(&output).unwrap();
    let reimported = crate::flp::import(
        &edited,
        &std::env::temp_dir(),
        None,
        "roundtrip",
    )
    .unwrap()
    .project;
    assert_eq!(reimported.bpm, 128.5);
    assert_eq!(reimported.channels[0].name, "Kick editado");
    assert_eq!(reimported.patterns[0].name, "Intro editado");
    assert_eq!(
        reimported.patterns[0]
            .channels
            .values()
            .next()
            .unwrap()
            .notes[0]
            .pitch,
        64
    );
    assert_eq!(reimported.playlist_clips[0].start_step, 8.0);
    std::fs::remove_file(output).unwrap();
}

#[test]
fn flp_import_reads_mixer_sends() {
    let mut file = tiny_flp("25.2.5.5319", 80);
    // inserto 1 envía al inserto 3 (sin salida al Master); inserto 2 sale al Master y al 1
    file.extend([147, 0, 0, 0, 0, 235, 4, 0, 0, 0, 1]);
    file.extend([147, 0, 0, 0, 0, 235, 2, 1, 1]);
    let body = (file.len() - 22) as u32;
    file[18..22].copy_from_slice(&body.to_le_bytes());
    let report = crate::flp::import(&file, &std::env::temp_dir(), None, "envios").unwrap();
    let tracks = &report.project.mixer_tracks;
    assert_eq!(tracks[1].sends, vec![(3, 1.0)]);
    assert!(!tracks[1].route_to_master);
    assert_eq!(tracks[2].sends, vec![(1, 1.0)]);
    assert!(tracks[2].route_to_master);
    assert!(report.summary.contains("2 envíos"), "{}", report.summary);
    let saved = tmp("envios.flp");
    crate::flp::save(&report.project, &saved).unwrap();
    assert_eq!(std::fs::read(saved).unwrap(), file, "guardar sin cambios conserva los bytes");
}

#[test]
fn flp_saves_added_and_removed_notes_and_pattern_clips() {
    let original = tiny_flp("25.2.5.5319", 80);
    let mut report = crate::flp::import(&original, &std::env::temp_dir(), None, "seguro").unwrap();
    let pattern_id = report.project.patterns[0].id.clone();
    let channel_id = report.project.patterns[0].channels.keys().next().unwrap().clone();
    let note = report.project.patterns[0].channels[&channel_id].notes[0].clone();
    let clip = report.project.playlist_clips[0].clone();
    let data = report.project.patterns[0].channels.get_mut(&channel_id).unwrap();
    data.notes.push(NoteEvent { id: 99_999, pitch: 67, start_step: 0.0, ..note.clone() });
    report.project.playlist_clips.push(PlaylistClip {
        id: 99_998,
        start_step: 32.0,
        track_index: 2,
        ..clip.clone()
    });
    let path = tmp("added.flp");
    crate::flp::save(&report.project, &path).unwrap();
    let again = crate::flp::import(&std::fs::read(&path).unwrap(), &std::env::temp_dir(), None, "x").unwrap();
    let notes = &again.project.patterns[0].channels.values().next().unwrap().notes;
    assert_eq!(notes.len(), 2);
    assert!(notes[0].start_step <= notes[1].start_step, "las notas quedan ordenadas por posición");
    assert!(notes.iter().any(|n| n.pitch == 67 && n.start_step == 0.0));
    assert_eq!(again.project.playlist_clips.len(), 2);
    assert!(again.project.playlist_clips.iter().any(|c| c.start_step == 32.0 && c.track_index == 2));

    // y se pueden quitar las originales
    let mut report = again;
    report.project.patterns[0].channels.values_mut().next().unwrap().notes.retain(|n| n.pitch == 67);
    report.project.playlist_clips.retain(|c| c.start_step == 32.0);
    let path = tmp("removed.flp");
    crate::flp::save(&report.project, &path).unwrap();
    let last = crate::flp::import(&std::fs::read(&path).unwrap(), &std::env::temp_dir(), None, "x").unwrap();
    let notes = &last.project.patterns[0].channels.values().next().unwrap().notes;
    assert_eq!((notes.len(), notes[0].pitch), (1, 67));
    assert_eq!(last.project.playlist_clips.len(), 1);
    assert_eq!(pattern_id, last.project.patterns[0].id);
}

#[test]
fn broken_flp_files_are_rejected_without_panicking() {
    let good = tiny_flp("21.0.3.100", 60);
    let empty = tmp("empty_flp_import");
    std::fs::create_dir_all(&empty).unwrap();
    assert!(crate::flp::import(b"no es un flp", &empty, None, "x").is_err());
    for cut in (0..good.len()).step_by(8) {
        let _ = crate::flp::import(&good[..cut], &empty, None, "x");
    }
    // bytes alterados: puede fallar, pero nunca reventar
    for i in (22..good.len()).step_by(8) {
        let mut bad = good.clone();
        bad[i] ^= 0xff;
        let _ = crate::flp::import(&bad, &empty, None, "x");
    }
    std::fs::remove_dir_all(empty).unwrap();
}

/// Con FLP_FILE=ruta se prueba ese archivo real (FLP_EDIT_OUT=ruta además guarda una copia editada);
/// sin ella, el .flp mínimo de las pruebas.
#[test]
fn real_flp() {
    let (path, original) = match std::env::var("FLP_FILE") {
        Ok(path) => (std::path::PathBuf::from(&path), std::fs::read(&path).unwrap()),
        Err(_) => (tmp("minimo.flp"), tiny_flp("25.2.5.5319", 80)),
    };
    let report = crate::flp::import(&original, path.parent().unwrap(), None, "demo").unwrap();
    let p = report.project;
    let roundtrip = tmp("real_flp_roundtrip.flp");
    crate::flp::save(&p, &roundtrip).unwrap();
    assert_eq!(std::fs::read(&roundtrip).unwrap(), original);
    std::fs::remove_file(roundtrip).unwrap();
    // FLP_NEWPAT_OUT=ruta: añade un patrón con una nota y un clip y lo guarda ahí
    if let Ok(output) = std::env::var("FLP_NEWPAT_OUT") {
        let mut edited = p.clone();
        let channel = edited.channels[0].id.clone();
        let seed = edited.patterns.iter().flat_map(|x| x.channels.values()).flat_map(|c| c.notes.iter()).next().unwrap().clone();
        let before = edited.patterns.len();
        let channels_before = edited.channels.len();
        let mut voice = tone(0.4, 440.0);
        voice.name = "Canal de Rustbeat".into();
        let new_channel = edited.add_channel_sampler("canal_rustbeat".into(), Arc::new(voice));
        edited.patterns[0].channels.get_mut(&new_channel).unwrap().notes =
            vec![NoteEvent { id: 8_000_003, pitch: 67, start_step: 1.0, duration_steps: 1.0, ..seed.clone() }];
        edited.add_pattern();
        let fresh = edited.patterns.last_mut().unwrap();
        fresh.name = "Patrón de Rustbeat".into();
        fresh.channels.get_mut(&channel).unwrap().notes =
            vec![NoteEvent { id: 8_000_001, pitch: 64, start_step: 2.0, duration_steps: 2.0, ..seed }];
        let fresh_id = fresh.id.clone();
        let mut clip = edited.playlist_clips.iter().find(|c| c.kind == ClipKind::Pattern).unwrap().clone();
        clip.id = 8_000_002;
        clip.pattern_id = fresh_id;
        clip.start_step += 1024.0;
        edited.playlist_clips.push(clip);
        let output = std::path::PathBuf::from(output);
        crate::flp::save(&edited, &output).unwrap();
        let reopened = crate::flp::import(&std::fs::read(&output).unwrap(), output.parent().unwrap(), None, "nuevo").unwrap().project;
        assert_eq!(reopened.patterns.len(), before + 1);
        assert_eq!(reopened.channels.len(), channels_before + 1);
        let added = reopened.channels.iter().find(|c| c.name == "Canal de Rustbeat").expect("canal nuevo");
        assert_eq!(reopened.patterns[0].channels[&added.id].notes.len(), 1);
        let new = reopened.patterns.iter().find(|x| x.name == "Patrón de Rustbeat").expect("nombre");
        assert_eq!(new.channels.values().map(|c| c.notes.len()).sum::<usize>(), 1);
        assert!(reopened.playlist_clips.iter().any(|c| c.pattern_id == new.id));
        assert_eq!(reopened.playlist_clips.len(), p.playlist_clips.len() + 1);
    }
    if let Ok(output) = std::env::var("FLP_EDIT_OUT") {
        let mut edited = p.clone();
        edited.bpm = 128.0;
        let first_channel = edited.channels.first_mut().unwrap();
        first_channel.name.push_str(" [Rust]");
        let first_note = edited
            .patterns
            .iter_mut()
            .flat_map(|pattern| pattern.channels.values_mut())
            .flat_map(|channel| channel.notes.iter_mut())
            .next()
            .unwrap();
        first_note.pitch = (first_note.pitch + 1).min(127);
        let first_clip = edited.playlist_clips.first_mut().unwrap();
        first_clip.start_step += 4.0;
        let output = std::path::PathBuf::from(output);
        crate::flp::save(&edited, &output).unwrap();
        let reopened = crate::flp::import(
            &std::fs::read(&output).unwrap(),
            output.parent().unwrap(),
            None,
            "editado",
        )
        .unwrap()
        .project;
        assert_eq!(reopened.bpm, 128.0);
        assert_eq!(reopened.channels[0].name, edited.channels[0].name);
        assert_eq!(
            reopened.playlist_clips[0].start_step,
            edited.playlist_clips[0].start_step
        );
        println!("FLP editado: {}", output.display());
    }
    println!("{}", report.summary);
    println!("BPM {} compás {}/4", p.bpm, p.beats_per_bar);
    println!(
        "canales: {:?}",
        p.channels.iter().map(|c| &c.name).collect::<Vec<_>>()
    );
    println!(
        "patrones: {:?}",
        p.patterns
            .iter()
            .map(|x| (&x.name, x.length_steps))
            .collect::<Vec<_>>()
    );
    println!(
        "pistas: {:?}",
        p.playlist_tracks
            .iter()
            .take(14)
            .map(|t| &t.name)
            .collect::<Vec<_>>()
    );
    println!(
        "mixer: {:?}",
        p.mixer_tracks
            .iter()
            .take(16)
            .map(|t| format!("{} {:.2}/{:+.2}", t.name, t.volume, t.pan))
            .collect::<Vec<_>>()
    );
    println!(
        "rutas: {:?}",
        p.channels
            .iter()
            .filter(|c| c.name.starts_with("PAD") || c.name == "Chorus - Lead")
            .map(|c| (&c.name, c.mixer_track))
            .collect::<Vec<_>>()
    );
    assert!(!p.channels.is_empty() && !p.patterns.is_empty());
    let audio = crate::export::render(&p, LoopMode::Song, 22050, false, Default::default());
    println!(
        "canción: {:.1} s, nivel {:.3}",
        audio.master.0.len() as f32 / 22050.0,
        energy(&audio.master.0)
    );
    assert!(energy(&audio.master.0) > 0.001);
}

/// CLAP_PATH=carpeta con DragonflyRoomReverb.clap; cargo test -- --ignored clap_plugin --nocapture
#[test]
fn clap_plugin_processes_and_exports() {
    own_process!(&["RoomReverb.clap"]);
    let found = crate::clap_host::scan();
    println!(
        "encontrados: {:?}",
        found.iter().map(|p| &p.name).collect::<Vec<_>>()
    );
    let info = found
        .iter()
        .find(|p| p.name.contains("Room"))
        .expect("falta Dragonfly Room Reverb")
        .clone();
    let fx = crate::clap_host::new_effect(77, &info, 44100.0).unwrap();
    let params = &fx.plugin.as_ref().unwrap().params;
    println!(
        "{} parámetros: {:?}",
        params.len(),
        params
            .iter()
            .map(|p| (&p.name, p.value))
            .collect::<Vec<_>>()
    );
    assert!(!params.is_empty());
    let mut p = clip_project();
    p.playlist_clips[0].length_steps = 4.0;
    // la canción dura 8 s; el clip de audio solo el primer medio segundo
    let dry = crate::export::render(&p, LoopMode::Song, 44100, false, Default::default())
        .master
        .0;
    p.mixer_tracks[1].effects.push(fx);
    let wet = crate::export::render(&p, LoopMode::Song, 44100, false, Default::default())
        .master
        .0;
    let tail = 30000..44100;
    println!(
        "cola sin plugin {:.5}, con reverb {:.5}",
        energy(&dry[tail.clone()]),
        energy(&wet[tail.clone()])
    );
    assert!(wet.iter().all(|v| v.is_finite()));
    assert!(
        energy(&wet[tail.clone()]) > energy(&dry[tail]) + 0.001,
        "la reverb debe dejar cola"
    );
    // un parámetro cambia el sonido, y el proyecto lo guarda
    let plugin = p.mixer_tracks[1].effects[0].plugin.as_mut().unwrap();
    for param in plugin
        .params
        .iter_mut()
        .filter(|x| x.name.to_lowercase().contains("level"))
    {
        param.value = param.min;
    }
    let muted = crate::export::render(&p, LoopMode::Song, 44100, false, Default::default())
        .master
        .0;
    assert!(
        energy(&muted[..20000]) < energy(&wet[..20000]) * 0.5,
        "bajar los niveles debe bajar el sonido"
    );
    let back: ProjectState = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    // (el audio se guarda en 16 bits; aquí importa que el plugin y sus valores sobrevivan)
    assert_eq!(back.mixer_tracks[1].effects, p.mixer_tracks[1].effects);
}

#[test]
fn a_missing_plugin_lets_the_audio_through() {
    let mut p = clip_project();
    let mut fx = MixerEffect::new(9, EffectType::Clap);
    fx.plugin = Some(PluginRef {
        path: "/no/existe.clap".into(),
        id: "x".into(),
        name: "Fantasma".into(),
        params: vec![],
        state: None,
    });
    p.mixer_tracks[1].effects.push(fx);
    let out = crate::export::render(&p, LoopMode::Song, 44100, false, Default::default());
    assert!(energy(&out.master.0[..44100]) > 0.05);
}

/// SONG_FILE=ruta cargo test -- --ignored saved_song --nocapture
#[test]
fn saved_song_reopens_and_exports_in_every_format() {
    use crate::export::*;
    // SONG_FILE=ruta prueba una canción guardada por la interfaz; sin ella, la plantilla de pruebas
    let custom = std::env::var("SONG_FILE").ok();
    let path = match &custom {
        Some(path) => std::path::PathBuf::from(path),
        None => std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1.flrs"),
    };
    let p = crate::files::load_project(&path).unwrap();
    let original: ProjectState =
        serde_json::from_str(include_str!("../tests/fixtures/v1.flrs")).unwrap();
    let notes = |p: &ProjectState| {
        p.patterns
            .iter()
            .flat_map(|x| x.channels.values())
            .map(|c| c.notes.len() + c.steps.iter().filter(|s| s.active).count())
            .sum::<usize>()
    };
    println!(
        "golpes y notas: {} antes, {} ahora",
        notes(&original),
        notes(&p)
    );
    assert!(
        custom.is_none() || notes(&p) >= notes(&original) + 3,
        "los cambios hechos en la interfaz deben estar en el archivo"
    );
    for format in Format::ALL {
        let out = tmp(&format!("cancion.{}", format.extension()));
        let files = export(
            &p,
            &out,
            Options {
                mode: LoopMode::Song,
                format,
                sample_rate: 44100,
                stems: false,
                multichannel: false, only: 0,
                resampling_quality: Default::default(), master: false, playlist_split: None, mp3_bitrate_kbps: 192, ogg_bitrate_kbps: 192, flac_compression: 5, mono: false,
            },
        )
        .unwrap();
        let audio = load_audio(&out).unwrap();
        println!(
            "{}: {files} archivo, {:.1} s, nivel {:.3}",
            format.label(),
            audio.left.len() as f32 / audio.sample_rate as f32,
            energy(&audio.left)
        );
        assert!(energy(&audio.left) > 0.02);
        std::fs::remove_file(out).unwrap();
    }
    let out = tmp("pistas.wav");
    let files = export(
        &p,
        &out,
        Options {
            mode: LoopMode::Song,
            format: Format::Wav24,
            sample_rate: 48000,
            stems: true,
                multichannel: false, only: 0,
            resampling_quality: Default::default(), master: false, playlist_split: None, mp3_bitrate_kbps: 192, ogg_bitrate_kbps: 192, flac_compression: 5, mono: false,
        },
    )
    .unwrap();
    println!("con pistas separadas: {files} archivos");
    assert!(files >= 4);
    for entry in std::fs::read_dir(std::env::temp_dir()).unwrap().flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(&format!("flrs_{}_pistas", std::process::id()))
        {
            std::fs::remove_file(entry.path()).unwrap();
        }
    }
    // un solo WAV con un par de canales por inserto, más el mapa de canales
    let out = tmp("multi.wav");
    let files = export(
        &p,
        &out,
        Options { mode: LoopMode::Song, format: Format::Wav24, sample_rate: 48000, stems: true, multichannel: true, only: 0, resampling_quality: Default::default(), master: false, playlist_split: None, mp3_bitrate_kbps: 192, ogg_bitrate_kbps: 192, flac_compression: 5, mono: false },
    )
    .unwrap();
    assert_eq!(files, 3);
    let multi = out.with_file_name(format!("{} - multicanal.wav", out.file_stem().unwrap().to_string_lossy()));
    let bytes = std::fs::read(&multi).unwrap();
    let channels = u16::from_le_bytes([bytes[22], bytes[23]]) as usize;
    assert!(channels >= 4 && channels % 2 == 0, "canales: {channels}");
    let data = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
    assert_eq!(data % (channels * 3), 0);
    assert!(bytes[44..44 + data].iter().any(|&b| b != 0), "el WAV multicanal no está vacío");
    let map = std::fs::read_to_string(multi.with_extension("txt")).unwrap();
    assert!(map.starts_with("Canales 1-2: inserción"), "{map}");
    for file in [out.clone(), multi.clone(), multi.with_extension("txt")] {
        let _ = std::fs::remove_file(file);
    }
}

/// CLAP_PATH=carpeta con Nekobi.clap y Kars.clap; cargo test -- --ignored clap_instrument --nocapture
#[test]
fn clap_instrument_plays_releases_and_exports() {
    own_process!(&["Nekobi.clap", "Kars.clap"]);
    let found = crate::clap_host::scan();
    println!(
        "instrumentos: {:?}",
        found
            .iter()
            .filter(|p| p.instrument)
            .map(|p| &p.name)
            .collect::<Vec<_>>()
    );
    for wanted in ["Nekobi", "Kars"] {
        let info = found
            .iter()
            .find(|p| p.instrument && p.name == wanted)
            .unwrap_or_else(|| panic!("falta {wanted}"));
        let plugin = crate::clap_host::new_instrument(info, 44100.0).unwrap();
        println!("{wanted}: {} controles", plugin.params.len());
        let mut p = ProjectState::new_empty();
        p.metronome_enabled = false;
        let id = p.add_channel_clap(plugin);
        let load = |p: &ProjectState| {
            let mut rack = crate::clap_host::Rack::default();
            let mut core = AudioCore::new(44100.0, p.clone());
            let (list, errors) = rack.missing_instruments(&p.channels, 44100.0);
            assert!(errors.is_empty(), "{errors:?}");
            for (channel, instrument) in list {
                core.handle_command(AudioCommand::AddInstrument(channel, Box::new(instrument)));
            }
            (core, rack)
        };
        // nota en directo: suena y al soltar se apaga
        let (mut core, rack) = load(&p);
        core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0,
            note: 48,
            velocity: 0.9,
        }));
        let playing = energy(&render(&mut core, 8192));
        core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0,
            note: 48,
            velocity: 0.0,
        }));
        assert_eq!(core.instruments[&id].held_notes(), 0);
        render(&mut core, 44100 * 4);
        let after = energy(&render(&mut core, 8192));
        println!("{wanted}: sonando {playing:.5}, soltada {after:.6}");
        assert!(playing > 0.003, "{wanted} no suena");
        assert!(after < playing * 0.05, "{wanted} se queda sonando");
        // Detener no deja notas colgadas
        core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0,
            note: 52,
            velocity: 0.9,
        }));
        render(&mut core, 4096);
        core.handle_command(AudioCommand::Stop);
        render(&mut core, 44100 * 4);
        assert!(
            energy(&render(&mut core, 8192)) < playing * 0.05,
            "{wanted} sigue tras Detener"
        );
        drop(core);
        drop(rack);
        // una nota del Piano Roll aparece en la exportación y termina
        p.active_pattern_mut()
            .unwrap()
            .channels
            .get_mut(&id)
            .unwrap()
            .notes = vec![NoteEvent {
            id: 1,
            pitch: 48,
            start_step: 0.0,
            duration_steps: 4.0,
            velocity: 0.9,
            pan: 0.0,
            slide: false,
        }];
        let out = crate::export::render(&p, LoopMode::Pattern, 44100, false, Default::default())
            .master
            .0;
        assert!(
            energy(&out[..22050]) > 0.003,
            "{wanted} no sale en la exportación"
        );
    }
}

/// CLAP_PATH=carpeta con Nekobi.clap; cargo test -- --ignored reset_plugins_on_transport --nocapture
#[test]
fn reset_plugins_on_transport_kills_voices_on_play() {
    own_process!(&["Nekobi.clap"]);
    let found = crate::clap_host::scan();
    let info = found
        .iter()
        .find(|p| p.instrument && p.name == "Nekobi")
        .expect("falta Nekobi");
    let plugin = crate::clap_host::new_instrument(info, 44100.0).unwrap();
    let mut p = ProjectState::new_empty();
    p.metronome_enabled = false;
    let id = p.add_channel_clap(plugin);
    let load = |p: &ProjectState, reset_on_transport: bool| {
        let mut rack = crate::clap_host::Rack::default();
        let mut core = AudioCore::new(44100.0, p.clone());
        core.reset_plugins_on_transport = reset_on_transport;
        let (list, errors) = rack.missing_instruments(&p.channels, 44100.0);
        assert!(errors.is_empty(), "{errors:?}");
        for (channel, instrument) in list {
            core.handle_command(AudioCommand::AddInstrument(channel, Box::new(instrument)));
        }
        (core, rack)
    };
    // Sin el ajuste: pulsar Play no corta la nota que está sonando.
    let (mut core, rack) = load(&p, false);
    core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0, note: 48, velocity: 0.9 }));
    render(&mut core, 4096);
    core.handle_command(AudioCommand::Play);
    let still_sounding = energy(&render(&mut core, 4096));
    assert!(still_sounding > 0.003, "sin el ajuste, Play no debería cortar la nota");
    assert_eq!(core.instruments[&id].held_notes(), 1, "sin el ajuste, la nota sigue registrada");
    drop(core);
    drop(rack);
    // Con el ajuste activado: pulsar Play reinicia el plugin, así que Rustbeat ya no lo considera
    // sonando una nota (el silencio real que produzca de más depende del propio plugin: el reset
    // de CLAP garantiza que el host olvide la nota, no que el plugin corte su envolvente al instante).
    let (mut core, rack) = load(&p, true);
    core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0, note: 48, velocity: 0.9 }));
    render(&mut core, 4096);
    assert_eq!(core.instruments[&id].held_notes(), 1);
    core.handle_command(AudioCommand::Play);
    assert_eq!(core.instruments[&id].held_notes(), 0, "«Reiniciar plugins en transporte» debe soltar las notas");
    render(&mut core, 44100 * 4);
    let after_reset = energy(&render(&mut core, 4096));
    println!("sonando antes del reset: {still_sounding:.5}, tras el reset y 4s: {after_reset:.5}");
    assert!(after_reset < still_sounding * 0.05, "con el ajuste, Play debería acabar cortando la nota");
    drop(core);
    drop(rack);
}

/// El manual de FL dice que «Reset plugins on transport» salta con «start/stop, moving the song
/// position marker», no solo al arrancar: comprueba que Detener y Saltar también lo disparan.
#[test]
fn reset_plugins_on_transport_also_fires_on_stop_and_seek() {
    own_process!(&["Nekobi.clap"]);
    let found = crate::clap_host::scan();
    let info = found.iter().find(|p| p.instrument && p.name == "Nekobi").expect("falta Nekobi");
    let plugin = crate::clap_host::new_instrument(info, 44100.0).unwrap();
    let mut p = ProjectState::new_empty();
    p.metronome_enabled = false;
    let id = p.add_channel_clap(plugin);
    let load = |p: &ProjectState| {
        let mut rack = crate::clap_host::Rack::default();
        let mut core = AudioCore::new(44100.0, p.clone());
        core.reset_plugins_on_transport = true;
        let (list, errors) = rack.missing_instruments(&p.channels, 44100.0);
        assert!(errors.is_empty(), "{errors:?}");
        for (channel, instrument) in list {
            core.handle_command(AudioCommand::AddInstrument(channel, Box::new(instrument)));
        }
        (core, rack)
    };
    // Detener
    let (mut core, rack) = load(&p);
    core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0, note: 48, velocity: 0.9 }));
    render(&mut core, 4096);
    assert_eq!(core.instruments[&id].held_notes(), 1);
    core.handle_command(AudioCommand::Stop);
    assert_eq!(core.instruments[&id].held_notes(), 0, "Detener también debe soltar las notas");
    drop(core);
    drop(rack);
    // Saltar a otro punto
    let (mut core, rack) = load(&p);
    core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0, note: 48, velocity: 0.9 }));
    render(&mut core, 4096);
    assert_eq!(core.instruments[&id].held_notes(), 1);
    core.handle_command(AudioCommand::SeekStep(32.0));
    assert_eq!(core.instruments[&id].held_notes(), 0, "Saltar también debe soltar las notas");
    drop(core);
    drop(rack);
}

/// Lo mismo que `reset_plugins_on_transport_kills_voices_on_play` pero con el plugin en un
/// proceso aparte (`RUSTBEAT_ISOLATE=1`, el modo por defecto fuera de los tests): comprueba que
/// la orden de reset realmente cruza la tubería hasta el hijo, no solo que compila.
#[cfg(unix)]
#[test]
fn reset_plugins_on_transport_reaches_the_remote_plugin_host() {
    own_process!(&["Nekobi.clap"]);
    // SAFETY: el test se ejecuta solo en su propio proceso (own_process!) y nadie más lee esto a la vez
    unsafe { std::env::set_var("RUSTBEAT_ISOLATE", "1") };
    let found = crate::clap_host::scan();
    let info = found
        .iter()
        .find(|p| p.instrument && p.name == "Nekobi")
        .expect("falta Nekobi");
    let plugin = crate::clap_host::new_instrument(info, 44100.0).unwrap();
    let mut p = ProjectState::new_empty();
    p.metronome_enabled = false;
    let id = p.add_channel_clap(plugin);
    let mut rack = crate::clap_host::Rack::default();
    let mut core = AudioCore::new(44100.0, p.clone());
    core.reset_plugins_on_transport = true;
    let (list, errors) = rack.missing_instruments(&p.channels, 44100.0);
    assert!(errors.is_empty(), "{errors:?}");
    for (channel, instrument) in list {
        core.handle_command(AudioCommand::AddInstrument(channel, Box::new(instrument)));
    }
    core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0, note: 48, velocity: 0.9 }));
    render(&mut core, 4096);
    assert_eq!(core.instruments[&id].held_notes(), 1);
    core.handle_command(AudioCommand::Play);
    render(&mut core, 4096);
    assert_eq!(
        core.instruments[&id].held_notes(),
        0,
        "el reset debe llegar al proceso remoto y que confirme la nota soltada"
    );
    drop(core);
    drop(rack);
    unsafe { std::env::remove_var("RUSTBEAT_ISOLATE") };
}

#[test]
fn play_truncated_notes_on_transport_triggers_notes_already_sounding_at_seek() {
    let mut p = ProjectState::new_empty();
    let id = p.add_channel_synth(SynthParams::PRESETS[0]);
    p.active_pattern_mut().unwrap().length_steps = 32;
    p.active_pattern_mut().unwrap().channels.get_mut(&id).unwrap().notes = vec![NoteEvent {
        id: 1,
        pitch: 60,
        start_step: 0.0,
        duration_steps: 16.0,
        velocity: 0.9,
        pan: 0.0,
        slide: false,
    }];
    // sin el ajuste (lo de siempre): saltar a mitad de una nota que ya sonaba no la dispara.
    let mut core = AudioCore::new(44100.0, p.clone());
    core.handle_command(AudioCommand::SeekStep(8.0));
    core.handle_command(AudioCommand::Play);
    assert!(
        energy(&render(&mut core, 4096)) < 1e-6,
        "sin el ajuste no debería sonar la nota truncada"
    );
    // con el ajuste activado: la dispara con lo que le queda.
    let mut core = AudioCore::new(44100.0, p);
    core.play_truncated_notes_on_transport = true;
    core.handle_command(AudioCommand::SeekStep(8.0));
    core.handle_command(AudioCommand::Play);
    assert!(
        energy(&render(&mut core, 4096)) > 0.001,
        "con el ajuste debería sonar la nota truncada"
    );
}

#[test]
fn seeking_mid_note_with_truncated_notes_enabled_does_not_duplicate_the_already_sounding_voice() {
    let mut p = ProjectState::new_empty();
    let id = p.add_channel_synth(SynthParams::PRESETS[0]);
    p.active_pattern_mut().unwrap().length_steps = 32;
    p.active_pattern_mut().unwrap().channels.get_mut(&id).unwrap().notes = vec![NoteEvent {
        id: 1,
        pitch: 60,
        start_step: 0.0,
        duration_steps: 16.0,
        velocity: 0.9,
        pan: 0.0,
        slide: false,
    }];
    let mut core = AudioCore::new(44100.0, p);
    core.play_truncated_notes_on_transport = true;
    // Arranca desde el principio: la nota suena de verdad, con su propia voz viva.
    core.handle_command(AudioCommand::Play);
    render(&mut core, 4096);
    assert_eq!(
        core.synth_voices.iter().filter(|v| v.note_id == Some(1)).count(),
        1,
        "la nota debería estar sonando con una sola voz antes del salto"
    );
    // Saltar a mitad de esa misma nota (todavía sonando) no debe sumar una segunda voz solapada:
    // la vieja debe quedar soltándose (y acabar desapareciendo), no seguir sonando en paralelo con
    // la nueva. Dejamos pasar el tiempo de soltado (release ~0.14s) pero menos que la duración de
    // la nueva nota (~0.92s), para pillar el punto en que solo debería quedar una viva.
    core.handle_command(AudioCommand::SeekStep(8.0));
    render(&mut core, 35_000);
    assert_eq!(
        core.synth_voices.iter().filter(|v| v.note_id == Some(1)).count(),
        1,
        "el salto a mitad de nota no debe dejar dos voces solapadas para la misma nota"
    );
}

/// Confirma que el reset también llega a un EFECTO (no solo a un instrumento) en un proceso
/// aparte: con una reverb de verdad, deja que se forme cola y comprueba que el reset la corta.
#[cfg(unix)]
#[test]
fn reset_plugins_on_transport_silences_a_remote_effects_reverb_tail() {
    own_process!(&["RoomReverb.clap"]);
    // SAFETY: el test se ejecuta solo en su propio proceso (own_process!) y nadie más lee esto a la vez
    unsafe { std::env::set_var("RUSTBEAT_ISOLATE", "1") };
    let found = crate::clap_host::scan();
    let info = found.iter().find(|p| p.name.contains("Room")).expect("falta Dragonfly Room Reverb").clone();
    let fx = crate::clap_host::new_effect(900, &info, 44100.0).unwrap();
    let mut p = ProjectState::new_empty();
    p.add_channel_synth(SynthParams::PRESETS[0]);
    p.mixer_tracks[0].effects.push(fx);
    let mut rack = crate::clap_host::Rack::default();
    let mut core = AudioCore::new(44100.0, p.clone());
    core.reset_plugins_on_transport = true;
    for (c, i) in rack.missing_instruments(&p.channels, 44100.0).0 {
        core.handle_command(AudioCommand::AddInstrument(c, Box::new(i)));
    }
    for (fx_id, proc_) in rack.missing(&p.mixer_tracks, 44100.0).0 {
        core.handle_command(AudioCommand::AddPlugin(fx_id, Box::new(proc_)));
    }
    core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0, note: 60, velocity: 0.9 }));
    render(&mut core, 8192);
    core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0, note: 60, velocity: 0.0 }));
    render(&mut core, 8192);
    let tail_before = energy(&render(&mut core, 8192));
    assert!(tail_before > 0.0001, "hace falta cola de reverb para la prueba: {tail_before:.6}");
    core.handle_command(AudioCommand::Play);
    render(&mut core, 8192); // deja que el CMD_RESET llegue al proceso remoto y vuelva la respuesta
    let tail_after = energy(&render(&mut core, 8192));
    assert!(
        tail_after < tail_before * 0.1,
        "el reset debería cortar la cola de la reverb: antes {tail_before:.6}, después {tail_after:.6}"
    );
    unsafe { std::env::remove_var("RUSTBEAT_ISOLATE") };
}

#[test]
fn a_missing_instrument_plugin_is_silent_but_safe() {
    let mut p = ProjectState::new_empty();
    p.metronome_enabled = false;
    let id = p.add_channel_clap(PluginRef {
        path: "/no/existe.clap".into(),
        id: "x".into(),
        name: "Fantasma".into(),
        params: vec![],
        state: None,
    });
    p.active_pattern_mut()
        .unwrap()
        .channels
        .get_mut(&id)
        .unwrap()
        .notes = vec![NoteEvent {
        id: 1,
        pitch: 60,
        start_step: 0.0,
        duration_steps: 4.0,
        velocity: 0.9,
        pan: 0.0,
        slide: false,
    }];
    let out = crate::export::render(&p, LoopMode::Pattern, 44100, false, Default::default())
        .master
        .0;
    assert!(energy(&out) < 1e-6);
    let mut rack = crate::clap_host::Rack::default();
    assert_eq!(rack.missing_instruments(&p.channels, 44100.0).1.len(), 1);
    assert!(
        rack.missing_instruments(&p.channels, 44100.0).1.is_empty(),
        "no se reintenta en cada fotograma"
    );
}

#[test]
fn mouse_wheel_turns_knobs_within_their_range() {
    use crate::ui::theme::wheel_value;
    assert!((wheel_value(0.5, 1.0, 0.0, 1.0, false) - 0.52).abs() < 1e-6);
    assert!((wheel_value(0.5, -2.0, 0.0, 1.0, false) - 0.46).abs() < 1e-6);
    assert!((wheel_value(0.0, 1.0, -1.0, 1.0, true) - 0.008).abs() < 1e-6);
    assert_eq!(wheel_value(0.99, 5.0, 0.0, 1.0, false), 1.0);
    assert_eq!(wheel_value(-1.0, -1.0, -1.0, 1.0, false), -1.0);
}

/// Con Nekobi y Dragonfly en ~/.clap: cargo test -- --ignored clap_state --nocapture
#[test]
fn clap_state_survives_save_and_reload() {
    own_process!(&["Nekobi.clap", "RoomReverb.clap"]);
    use crate::clap_host::*;
    let found = scan();
    let by_name = |n: &str| {
        found
            .iter()
            .find(|p| p.name == n)
            .unwrap_or_else(|| panic!("falta {n}"))
            .clone()
    };
    let mut p = ProjectState::new_empty();
    let channel = p.add_channel_clap(new_instrument(&by_name("Nekobi"), 44100.0).unwrap());
    p.mixer_tracks[1]
        .effects
        .push(new_effect(501, &by_name("Dragonfly Room Reverb"), 44100.0).unwrap());

    // el estado guardado por un plugin ya modificado se recupera en una instancia nueva
    let changed = |p: &mut ProjectState| {
        let ChannelInstrument::Clap(r) = &mut p
            .channels
            .iter_mut()
            .find(|c| c.id == channel)
            .unwrap()
            .instrument
        else {
            panic!()
        };
        let cutoff = r.params.iter_mut().find(|x| x.name == "Cutoff").unwrap();
        cutoff.value = 88.0;
        let size = p.mixer_tracks[1].effects[0]
            .plugin
            .as_mut()
            .unwrap()
            .params
            .iter_mut()
            .find(|x| x.name == "Size")
            .unwrap();
        size.value = 37.0;
    };
    changed(&mut p);
    let mut rack = Rack::default();
    let mut core = AudioCore::new(44100.0, p.clone());
    for (c, i) in rack.missing_instruments(&p.channels, 44100.0).0 {
        core.handle_command(AudioCommand::AddInstrument(c, Box::new(i)));
    }
    for (fx, proc_) in rack.missing(&p.mixer_tracks, 44100.0).0 {
        core.handle_command(AudioCommand::AddPlugin(fx, Box::new(proc_)));
    }
    // los valores llegan al plugin al procesar audio
    core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0,
        note: 48,
        velocity: 0.8,
    }));
    core.handle_command(AudioCommand::PreviewDrum(DrumType::Kick808));
    p.channels.iter().find(|c| c.id == channel).unwrap();
    render(&mut core, 8192);
    let mut fed = p.clone();
    fed.mixer_tracks[1].volume = 1.0;
    core.handle_command(AudioCommand::SyncProject(Box::new(fed)));
    render(&mut core, 8192);
    let before = p.clone();
    rack.capture_states(&mut p);
    assert!(
        before.same_content(&p),
        "recoger el estado no cuenta como cambio"
    );
    let states = |p: &ProjectState| {
        let ChannelInstrument::Clap(r) = &p
            .channels
            .iter()
            .find(|c| c.id == channel)
            .unwrap()
            .instrument
        else {
            panic!()
        };
        (
            r.state.clone().expect("Nekobi sin estado"),
            p.mixer_tracks[1].effects[0]
                .plugin
                .as_ref()
                .unwrap()
                .state
                .clone(),
        )
    };
    let (instrument_state, effect_state) = states(&p);
    println!(
        "estado Nekobi {} caracteres, Dragonfly {:?}",
        instrument_state.len(),
        effect_state.as_ref().map(|s| s.len())
    );

    // instancia nueva a partir del estado: el parámetro leído del propio plugin coincide
    let nekobi = by_name("Nekobi");
    let (_i, _a, params) =
        instantiate_instrument(&nekobi.path, &nekobi.id, 44100.0, Some(&instrument_state)).unwrap();
    let current = current_values(_i, &params);
    let cutoff = params.iter().position(|x| x.name == "Cutoff").unwrap();
    assert!(
        (current[cutoff] - 88.0).abs() < 0.01,
        "Cutoff recuperado: {}",
        current[cutoff]
    );

    let json = serde_json::to_string(&p).unwrap();
    let back: ProjectState = serde_json::from_str(&json).unwrap();
    assert_eq!(states(&back), (instrument_state, effect_state));
    drop(core);
}

#[test]
fn flp_fader_curve_hits_its_documented_points() {
    use crate::flp::mixer_gain;
    assert_eq!(mixer_gain(12800), 1.0);
    assert_eq!(mixer_gain(0), 0.0);
    assert!(
        (mixer_gain(16000) - 1.25).abs() < 1e-6,
        "limitado a nuestro máximo"
    );
}

/// VOICE_FILE=ruta a una voz cantada; cargo test -- --ignored real_voice --nocapture
#[test]
fn pitch_correction_on_a_real_voice() {
    use crate::pitch::{detect_period, tune};
    // VOICE_FILE=ruta prueba una voz real; sin ella, una voz sintética (armónicos, vibrato) 35 cents alta
    let src = match std::env::var("VOICE_FILE") {
        Ok(path) => load_audio(std::path::Path::new(&path)).unwrap(),
        Err(_) => {
            let hz = 220.0 * 2f32.powf(0.35 / 12.0);
            let v: Vec<f32> = (0..44100 * 3)
                .map(|i| {
                    let t = i as f32 / 44100.0;
                    let phase = std::f32::consts::TAU * (hz * t + 0.1 * (t * 5.0 * std::f32::consts::TAU).sin());
                    (1..=4).map(|h| (phase * h as f32).sin() / h as f32).sum::<f32>() * 0.25
                })
                .collect();
            SampleBuffer { name: "voz".into(), sample_rate: 44100, left: v.clone(), right: v }
        }
    };
    let sr = src.sample_rate as f32;
    // desviación en cents respecto al semitono más cercano, cada 1024 muestras
    let deviations = |buf: &SampleBuffer| -> Vec<f32> {
        let mono: Vec<f32> = buf
            .left
            .iter()
            .zip(&buf.right)
            .map(|(l, r)| (l + r) * 0.5)
            .collect();
        (0..mono.len() / 1024)
            .filter_map(|i| detect_period(&mono, i * 1024, sr))
            .map(|p| {
                let note = 69.0 + 12.0 * (sr / p / 440.0).log2();
                ((note - note.round()) * 100.0).abs()
            })
            .collect()
    };
    let within =
        |d: &[f32]| 100.0 * d.iter().filter(|&&c| c <= 15.0).count() as f32 / d.len().max(1) as f32;
    let started = std::time::Instant::now();
    let fixed = tune(&src, ScaleType::None, 0);
    let (before, after) = (deviations(&src), deviations(&fixed));
    println!(
        "{:.1} s de voz, afinada en {:.2} s",
        src.left.len() as f32 / sr,
        started.elapsed().as_secs_f32()
    );
    println!(
        "antes: {:.0} % de {} tramos dentro de ±15 cents; después: {:.0} % de {} tramos",
        within(&before),
        before.len(),
        within(&after),
        after.len()
    );
    println!(
        "nivel antes {:.3}, después {:.3}",
        energy(&src.left),
        energy(&fixed.left)
    );
    assert_eq!(fixed.left.len(), src.left.len());
    assert!(fixed.left.iter().chain(&fixed.right).all(|v| v.is_finite()));
    assert!(within(&after) > within(&before), "la corrección debe acercar la voz a las notas");
}

#[test]
fn audio_index_finds_nested_files_once_and_respects_its_limit() {
    let dir = tmp("indice");
    std::fs::create_dir_all(dir.join("a/b")).unwrap();
    for f in ["Kick.WAV", "a/b/Voz Principal.wav", "a/notas.txt"] {
        std::fs::write(dir.join(f), b"x").unwrap();
    }
    let index = crate::flp::index_audio(&[(dir.as_path(), 3)], 1000);
    assert_eq!(index.len(), 2);
    assert!(index.contains_key("kick.wav") && index.contains_key("voz principal.wav"));
    assert!(
        crate::flp::index_audio(&[(dir.as_path(), 0)], 1000).len() == 1,
        "profundidad 0: solo la raíz"
    );
    assert!(crate::flp::index_audio(&[(dir.as_path(), 3)], 1).len() <= 1);
    std::fs::remove_dir_all(dir).unwrap();
}

/// VST3_PATH=carpeta con DragonflyRoomReverb.vst3; cargo test -- --ignored vst3_effect --nocapture
#[test]
fn vst3_effect_processes_exports_and_keeps_params() {
    own_process!(&["RoomReverb.vst3"]);
    let info = crate::vst3_fx::scan()
        .into_iter()
        .find(|p| p.name.contains("Room"))
        .expect("falta Dragonfly Room VST3");
    let fx = crate::clap_host::new_effect(91, &info, 44100.0).unwrap();
    let count = fx.plugin.as_ref().unwrap().params.len();
    println!(
        "{}: {count} controles: {:?}",
        info.name,
        fx.plugin
            .as_ref()
            .unwrap()
            .params
            .iter()
            .take(6)
            .map(|p| (&p.name, p.value))
            .collect::<Vec<_>>()
    );
    assert!(count >= 10);
    let mut p = clip_project();
    p.playlist_clips[0].length_steps = 4.0;
    let dry = crate::export::render(&p, LoopMode::Song, 44100, false, Default::default())
        .master
        .0;
    p.mixer_tracks[1].effects.push(fx);
    let wet = crate::export::render(&p, LoopMode::Song, 44100, false, Default::default())
        .master
        .0;
    let tail = 30000..44100;
    println!(
        "cola sin plugin {:.5}, con reverb VST3 {:.5}",
        energy(&dry[tail.clone()]),
        energy(&wet[tail.clone()])
    );
    assert!(wet.iter().all(|v| v.is_finite()));
    assert!(energy(&wet[tail.clone()]) > energy(&dry[tail]) + 0.001);
    // bajar todos los niveles cambia el sonido, y los valores se guardan
    for param in p.mixer_tracks[1].effects[0]
        .plugin
        .as_mut()
        .unwrap()
        .params
        .iter_mut()
        .filter(|x| x.name.contains("Level"))
    {
        param.value = 0.0;
    }
    let muted = crate::export::render(&p, LoopMode::Song, 44100, false, Default::default())
        .master
        .0;
    assert!(
        energy(&muted[..20000]) < energy(&wet[..20000]) * 0.5,
        "{} {}",
        energy(&muted[..20000]),
        energy(&wet[..20000])
    );
    let back: ProjectState = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(back.mixer_tracks[1].effects, p.mixer_tracks[1].effects);
}

/// Requires an installed Dragonfly Room Reverb VST3. Run under X11/XWayland.
#[test]
fn vst3_effect_state_survives_reload_and_editor() {
    own_process!(&["RoomReverb.vst3"]);
    let found = crate::vst3_fx::scan();
    let info = found
        .iter()
        .find(|p| p.name.contains("Room"))
        .expect("falta DragonflyRoomReverb VST3");
    assert!(!info.instrument);
    let mut fx = crate::clap_host::new_effect(501, info, 44100.0).unwrap();
    assert!(!fx.plugin.as_ref().unwrap().params.is_empty());
    fx.plugin.as_mut().unwrap().params[0].value = 0.35;
    let mut p = clip_project();
    p.mixer_tracks[1].effects.push(fx);
    let mut rack = crate::clap_host::Rack::default();
    let (processors, errors) = rack.missing(&p.mixer_tracks, 44100.0);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(processors.len(), 1);
    rack.capture_states(&mut p);
    let reference = p.mixer_tracks[1].effects[0].plugin.as_ref().unwrap();
    assert!(reference.state.as_ref().is_some_and(|s| !s.is_empty()));
    let restored = crate::vst3_fx::Effect::load_state(
        std::path::Path::new(&reference.path),
        44100.0,
        false,
        reference.state.as_deref(),
    )
    .unwrap();
    let restored_params = restored.params();
    assert!(
        (restored_params
            .iter()
            .find(|v| v.id == reference.params[0].id)
            .unwrap()
            .value
            - 0.35)
            .abs()
            < 0.02
    );
    let mut core = AudioCore::new(44100.0, p.clone());
    for (id, processor) in processors {
        core.handle_command(AudioCommand::AddPlugin(id, Box::new(processor)));
    }
    core.handle_command(AudioCommand::Play);
    let out = render(&mut core, 8192);
    assert!(out.iter().all(|v| v.is_finite()));
    assert!(energy(&out) > 0.001);
    let target = crate::clap_host::Target::Effect(501, reference.id.clone());
    rack.open_window(target.clone(), "Prueba VST3").unwrap();
    assert_eq!(rack.window_open(), Some(&target));
    rack.tick(&mut p);
    rack.close_window();
    assert!(rack.window_open().is_none());
}

#[test]
fn external_plugin_automation_uses_ids_and_real_parameter_ranges() {
    let mut p = ProjectState::new_empty();
    let reference = PluginRef {
        path: "/missing.clap".into(),
        id: "test".into(),
        name: "Prueba".into(),
        params: vec![PluginParam {
            id: 42,
            name: "Tono".into(),
            min: -12.0,
            max: 12.0,
            value: 0.0,
            stepped: false,
        }],
        state: None,
    };
    let channel = p.add_channel_clap(reference.clone());
    let target = AutoTarget::InstrumentParam {
        channel_id: channel.clone(),
        param_id: 42,
    };
    p.add_automation_clip(target.clone(), 0.0);
    if let ClipKind::Automation { points, .. } = &mut p.playlist_clips.last_mut().unwrap().kind {
        *points = vec![(0.0, 0.0), (16.0, 1.0)];
    }
    p.apply_automation(12.0);
    let ChannelInstrument::Clap(plugin) = &p.selected_channel().unwrap().instrument else {
        panic!()
    };
    assert_eq!(plugin.params[0].value, 6.0);
    let mut fx = MixerEffect::new(999, EffectType::Clap);
    fx.plugin = Some(reference);
    p.mixer_tracks[3].effects.push(fx);
    let effect = AutoTarget::PluginFxParam {
        track: 3,
        fx_id: 999,
        param_id: 42,
    };
    p.automation_write(&effect, 0.25);
    assert_eq!(
        p.mixer_tracks[3].effects[0].plugin.as_ref().unwrap().params[0].value,
        -6.0
    );
    assert_eq!(p.automation_read(&effect), Some(0.25));
    p.mixer_tracks[3].effects[0]
        .plugin
        .as_mut()
        .unwrap()
        .params
        .clear();
    p.automation_write(&effect, 1.0); // deleting/replacing a plugin parameter never targets a different control
    assert_eq!(p.automation_read(&effect), None);
    let restored: ProjectState = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert!(matches!(
        restored.playlist_clips.last().unwrap().kind,
        ClipKind::Automation {
            target: AutoTarget::InstrumentParam { param_id: 42, .. },
            ..
        }
    ));
}

#[test]
fn automation_curve_shapes_share_endpoints_and_tempo_behavior() {
    let points = [(0.0, 0.0), (16.0, 1.0)];
    for (curve, _) in AutomationCurve::ALL {
        assert_eq!(automation_value_with_curve(&points, 0.0, curve), Some(0.0));
        assert_eq!(automation_value_with_curve(&points, 16.0, curve), Some(1.0));
    }
    assert_eq!(
        automation_value_with_curve(&points, 8.0, AutomationCurve::Hold),
        Some(0.0)
    );
    assert_eq!(
        automation_value_with_curve(&points, 8.0, AutomationCurve::Slow),
        Some(0.25)
    );
    assert!(automation_value_with_curve(&points, 4.0, AutomationCurve::Smooth).unwrap() < 0.25);
    let mut p = ProjectState::new_empty();
    p.add_automation_clip(AutoTarget::Tempo, 0.0);
    let clip = p.playlist_clips.last_mut().unwrap();
    clip.automation_curve = AutomationCurve::Hold;
    if let ClipKind::Automation { points, .. } = &mut clip.kind {
        *points = vec![(0.0, 0.0), (16.0, 1.0)];
    }
    assert_eq!(p.bpm_at(8.0), Some(40.0));
    assert_eq!(p.bpm_at(16.0), Some(240.0));
}

#[test]
fn a_backward_bus_can_replace_the_direct_master_connection() {
    let mut direct = clip_project();
    if let ClipKind::Audio { mixer_track, .. } = &mut direct.playlist_clips[0].kind {
        *mixer_track = 2;
    }
    let mut bus = direct.clone();
    if let ClipKind::Audio { mixer_track, .. } = &mut bus.playlist_clips[0].kind {
        *mixer_track = 7;
    }
    bus.mixer_tracks[7].route_to_master = false;
    bus.mixer_tracks[7].sends = vec![(2, 1.0)];
    let run = |p: ProjectState| {
        let mut core = AudioCore::new(44100.0, p);
        core.handle_command(AudioCommand::Play);
        render(&mut core, 8192)
    };
    let a = run(direct);
    let b = run(bus);
    assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-6));
    assert!(energy(&b) > 0.01);
}

/// Requires Dragonfly Room Reverb VST3. Dry effect still incurs the host block latency.
#[test]
fn vst3_parallel_dry_export_is_compensated_and_has_no_leading_delay() {
    own_process!(&["RoomReverb.vst3"]);
    let found = crate::vst3_fx::scan();
    let info = found.iter().find(|p| p.name.contains("Room")).unwrap();
    let mut p = clip_project();
    p.add_audio_clip("t", 0.0, 2);
    let expected = crate::export::render(&p, LoopMode::Song, 44100, true, Default::default());
    let mut fx = crate::clap_host::new_effect(995, info, 44100.0).unwrap();
    fx.mix = 0.0;
    p.mixer_tracks[1].effects.push(fx);
    let actual = crate::export::render(&p, LoopMode::Song, 44100, true, Default::default());
    assert_eq!(actual.master.0.len(), expected.master.0.len());
    let error = actual
        .master
        .0
        .iter()
        .zip(&expected.master.0)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(error < 1e-5, "error de alineación {error}");
    assert_eq!(actual.stems.len(), expected.stems.len());
    for ((id, a), (expected_id, b)) in actual.stems.iter().zip(&expected.stems) {
        assert_eq!(id, expected_id);
        assert_eq!(a.0.len(), b.0.len());
        assert!(a.0.iter().zip(&b.0).all(|(a, b)| (a - b).abs() < 1e-5));
    }
}

/// VST3_PATH must include the DPF Nekobi and Kars bundles. Uses an X11/XWayland display.
#[test]
fn vst3_instruments_play_release_restore_export_and_open_editors() {
    own_process!(&["Nekobi.vst3", "Kars.vst3"]);
    let found = crate::vst3_fx::scan();
    for name in ["Nekobi", "Kars"] {
        let info = found
            .iter()
            .find(|p| p.instrument && p.name.contains(name))
            .unwrap_or_else(|| panic!("falta {name} VST3"));
        let reference = crate::clap_host::new_instrument(info, 44100.0).unwrap();
        assert!(!reference.params.is_empty());
        let mut p = ProjectState::new_empty();
        p.metronome_enabled = false;
        let id = p.add_channel_clap(reference);
        let mut rack = crate::clap_host::Rack::default();
        let (instruments, errors) = rack.missing_instruments(&p.channels, 44100.0);
        assert!(errors.is_empty(), "{errors:?}");
        let mut core = AudioCore::new(44100.0, p.clone());
        for (channel, instrument) in instruments {
            core.handle_command(AudioCommand::AddInstrument(channel, Box::new(instrument)));
        }
        core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0,
            note: 48,
            velocity: 0.9,
        }));
        let playing = energy(&render(&mut core, 8192));
        assert!(playing > 0.001, "{name} no suena: {playing}");
        core.handle_command(AudioCommand::MidiNote(MidiNote { channel: 0,
            note: 48,
            velocity: 0.0,
        }));
        assert_eq!(core.instruments[&id].held_notes(), 0);
        render(&mut core, 44100 * 4);
        assert!(
            energy(&render(&mut core, 8192)) < playing * 0.05,
            "{name} deja notas colgadas"
        );
        rack.capture_states(&mut p);
        let ChannelInstrument::Clap(plugin) = &p.selected_channel().unwrap().instrument else {
            panic!()
        };
        assert!(plugin.state.as_ref().is_some_and(|s| !s.is_empty()));
        let target = crate::clap_host::Target::Instrument(id.clone(), plugin.id.clone());
        if rack.has_gui(&target) {
            rack.open_window(target, "Prueba instrumento VST3").unwrap();
            rack.tick(&mut p);
            rack.close_window();
        } else {
            assert!(rack.open_window(target, "Sin editor").is_err());
        }
        p.active_pattern_mut()
            .unwrap()
            .channels
            .get_mut(&id)
            .unwrap()
            .notes = vec![NoteEvent {
            id: 1,
            pitch: 48,
            start_step: 0.0,
            duration_steps: 4.0,
            velocity: 0.9,
            pan: 0.0,
            slide: false,
        }];
        let exported = crate::export::render(&p, LoopMode::Pattern, 44100, false, Default::default());
        assert!(
            energy(&exported.master.0[..22050]) > 0.001,
            "{name} no se exporta"
        );
        assert!(exported.master.0.iter().all(|v| v.is_finite()));
    }
}

#[test]
fn export_refuses_to_write_a_mix_when_a_required_plugin_is_missing() {
    let mut p = ProjectState::new_empty();
    p.add_channel_clap(PluginRef {
        path: "/missing/instrument.vst3".into(),
        id: "missing".into(),
        name: "Instrumento ausente".into(),
        params: Vec::new(),
        state: None,
    });
    let path = tmp("refused-export.wav");
    let result = crate::export::export(
        &p,
        &path,
        crate::export::Options {
            mode: LoopMode::Pattern,
            format: crate::export::Format::Wav16,
            sample_rate: 8000,
            stems: false,
                multichannel: false, only: 0,
            resampling_quality: Default::default(), master: false, playlist_split: None, mp3_bitrate_kbps: 192, ogg_bitrate_kbps: 192, flac_compression: 5, mono: false,
        },
    );
    assert!(result.unwrap_err().contains("Instrumento ausente"));
    assert!(!path.exists());
}

#[test]
fn project_information_is_saved_and_participates_in_undo_history() {
    let mut p = ProjectState::new_empty();
    let mut history = crate::history::History::new(&p);
    p.metadata.author = "Autora".into();
    p.metadata.genre = "Electrónica".into();
    p.metadata.comments = "Toma buena: pista 3".into();
    history.commit(&p);
    assert!(history.is_modified(&p));
    assert!(history.undo(&mut p));
    assert!(p.metadata.author.is_empty());
    assert!(history.redo(&mut p));
    let copy: ProjectState = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(copy.metadata, p.metadata);
    let old: ProjectState =
        serde_json::from_str(include_str!("../tests/fixtures/v1.flrs")).unwrap();
    assert_eq!(old.metadata, ProjectMetadata::default());
}

#[test]
fn lossless_audio_storage_and_legacy_compatibility() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Audio(#[serde(with = "crate::formats::pcm_base64")] Vec<f32>);
    let original = vec![0.0, -0.0, 1e-8, 0.12345679, -1.25, 2.5];
    let json = serde_json::to_string(&Audio(original.clone())).unwrap();
    let back: Audio = serde_json::from_str(&json).unwrap();
    assert_eq!(original.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
        back.0.iter().map(|x| x.to_bits()).collect::<Vec<_>>());
    let legacy = STANDARD.encode([0u8, 0, 255, 127, 1, 128]);
    let back: Audio = serde_json::from_value(serde_json::json!(legacy)).unwrap();
    assert_eq!(back.0, vec![0.0, 1.0, -1.0]);
    let back: Audio = serde_json::from_str("[0.25,-0.5]").unwrap();
    assert_eq!(back.0, vec![0.25, -0.5]);
    for invalid in ["f32z1:1:", "f32z1:99999999999999999:AA==", "AA=="] {
        assert!(serde_json::from_value::<Audio>(serde_json::json!(invalid)).is_err());
    }
    let bad = json.replacen("f32z1:6:", "f32z1:7:", 1);
    assert!(serde_json::from_str::<Audio>(&bad).is_err());
}

#[test]
fn float_wav_keeps_headroom_and_quiet_samples() {
    let path = tmp("float-precision.wav");
    let samples = [0.0, -0.0, 1e-8, 0.12345679, -1.25, 2.5];
    crate::wav::write_wav(&path, 48000, &samples, &samples, crate::wav::Depth::Float32).unwrap();
    let back = crate::wav::load_wav(&path).unwrap();
    assert_eq!(samples.map(f32::to_bits).as_slice(), back.left.iter().map(|x| x.to_bits()).collect::<Vec<_>>());
    assert_eq!(back.left, back.right);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn muted_tracks_are_silent_in_every_mode() {
    let rms = |p: &ProjectState| energy(&render_song(p, 44100 * 3));
    for mode in [LoopMode::Pattern, LoopMode::Song] {
        let mut base = ProjectState::new_trap_demo();
        base.loop_mode = mode;
        base.metronome_enabled = false;
        route_channels_to_inserts(&mut base);
        assert!(rms(&base) > 0.01, "{mode:?}: la demo debe sonar");
        let mut p = base.clone();
        for c in &mut p.channels { c.muted = true; }
        assert!(rms(&p) < 1e-4, "{mode:?}: canales silenciados siguen sonando: {}", rms(&p));
        let mut p = base.clone();
        for t in p.mixer_tracks.iter_mut().skip(1) { t.muted = true; }
        let all_mixer = rms(&p);
        let mut p2 = base.clone();
        for t in p2.playlist_tracks.iter_mut() { t.muted = true; }
        println!("{mode:?}: mixer mute {all_mixer:.5}, playlist mute {:.5}", rms(&p2));
        if mode == LoopMode::Song { assert!(rms(&p2) < 1e-4, "pistas de Playlist silenciadas siguen sonando"); }
        assert!(all_mixer < 0.02, "{mode:?}: insertos silenciados siguen sonando: {all_mixer}");
    }
}

#[test]
fn muting_a_channel_cuts_its_sustained_voice() {
    let mut p = ProjectState::new_empty();
    let id = p.add_channel_synth("3xOsc Sub");
    let mut core = AudioCore::new(44100.0, p.clone());
    core.handle_command(AudioCommand::PreviewChannelNoteOn { channel_id: id.clone(), note: 48, velocity: 0.9 });
    assert!(energy(&render(&mut core, 4096)) > 0.01);
    p.channels.iter_mut().find(|c| c.id == id).unwrap().muted = true;
    core.handle_command(AudioCommand::SyncProject(Box::new(p)));
    render(&mut core, 44100 * 3);
    assert!(energy(&render(&mut core, 4096)) < 1e-4, "la nota sostenida sigue sonando tras silenciar");
}

#[test]
fn count_in_clicks_then_starts_playing_from_the_chosen_step() {
    let mut p = clip_project();
    p.bpm = 120.0;
    p.metronome_enabled = false;
    let mut core = AudioCore::new(44100.0, p);
    core.handle_command(AudioCommand::SeekStep(8.0));
    core.handle_command(AudioCommand::CountIn(16.0)); // un compás = 2 s a 120 BPM
    let one_step = (44100.0 * 15.0 / 120.0) as usize;
    // primer segundo: clics, cabezal quieto, el clip de audio aún no suena
    let first = render(&mut core, one_step * 4);
    assert!(energy(&first) > 0.002, "debe oírse el clic");
    assert_eq!(core.playhead_step, 8.0, "el cabezal no avanza durante la cuenta");
    assert!(!core.playing);
    // pasados 2 s y medio ya está reproduciendo y el cabezal avanza
    render(&mut core, one_step * 14);
    assert!(core.playing && core.playhead_step > 8.0, "{}", core.playhead_step);
    // Detener durante la cuenta la cancela
    core.handle_command(AudioCommand::CountIn(16.0));
    core.handle_command(AudioCommand::Stop);
    render(&mut core, one_step * 20);
    assert!(!core.playing);
}

#[test]
fn recording_click_follows_the_setting_even_with_metronome_off() {
    let run = |click: bool| {
        let mut p = ProjectState::new_empty();
        p.metronome_enabled = false;
        p.loop_mode = LoopMode::Song;
        let mut core = AudioCore::new(44100.0, p);
        core.handle_command(AudioCommand::SetRecording(true));
        core.handle_command(AudioCommand::ClickWhileRecording(click));
        core.handle_command(AudioCommand::Play);
        energy(&render(&mut core, 44100))
    };
    assert!(run(true) > 0.002 && run(false) < 1e-5);
}

#[test]
fn clip_gain_scales_the_rendered_audio() {
    let base = clip_project();
    let level = |db: f32| {
        let mut p = base.clone();
        p.playlist_clips[0].gain_db = db;
        energy(&render_song(&p, 44100))
    };
    let (e0, e6, em) = (level(0.0), level(-6.0), level(-120.0));
    assert!(e0 > 0.01);
    assert!((e6 / e0 - 0.501).abs() < 0.03, "-6 dB debe reducir a la mitad: {}", e6 / e0);
    assert!(em < e0 * 1e-3, "-120 dB debe ser silencio");
}

#[test]
fn audio_editor_normalize_and_reverse_helpers() {
    use crate::formats::{AudioEdit, edit_audio};
    let t = tone(1.0, 220.0);
    let rev = edit_audio(&t, AudioEdit::Reverse);
    assert_eq!(rev.left.len(), t.left.len());
    assert_eq!(rev.left[0], *t.left.last().unwrap());
    let doubled = edit_audio(&rev, AudioEdit::Reverse);
    assert_eq!(doubled.left, t.left);
}

#[test]
#[ignore = "necesita dispositivos de audio reales"]
fn device_list_has_readable_unique_names() {
    let settings = crate::audio_settings::Settings::default();
    for input in [true, false] {
        let labels = crate::audio_settings::device_labels(input, &settings);
        println!("{} -> {labels:#?}", if input { "entradas" } else { "salidas" });
        let mut sorted = labels.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), labels.len(), "nombres repetidos");
        assert!(labels.iter().all(|l| !l.contains("Rate Converter") && !l.contains("Discard all")));
    }
}

#[test]
#[ignore = "necesita dispositivos de audio reales"]
fn named_input_devices_report_a_format() {
    use cpal::traits::DeviceTrait;
    let settings = crate::audio_settings::Settings::default();
    for (label, dev) in crate::audio_settings::list_devices(true, &settings) {
        println!("{label}: {:?}", dev.default_input_config().map(|c| (c.channels(), c.sample_rate(), c.sample_format())));
    }
}

fn take_project(len_a: f32, len_b: f32, start_b: f32) -> (ProjectState, u64, u64) {
    let mut p = ProjectState::new_empty();
    p.loop_mode = LoopMode::Song;
    p.bpm = 120.0;
    p.metronome_enabled = false;
    p.playlist_clips.clear();
    let mut a = tone(4.0, 220.0);
    a.name = "Grabacion_a".into();
    let mut b = tone(4.0, 330.0);
    b.name = "Grabacion_b".into();
    p.samples.insert("a".into(), Arc::new(a));
    p.samples.insert("b".into(), Arc::new(b));
    assert!(p.add_audio_clip("a", 0.0, 1));
    let ia = p.playlist_clips.last().unwrap().id;
    p.playlist_clips.last_mut().unwrap().length_steps = len_a;
    assert!(p.add_audio_clip("b", start_b, 1));
    let ib = p.playlist_clips.last().unwrap().id;
    p.playlist_clips.last_mut().unwrap().length_steps = len_b;
    (p, ia, ib)
}

#[test]
fn a_new_take_over_an_old_one_groups_them_and_replaces_it() {
    let (mut p, ia, ib) = take_project(16.0, 16.0, 0.0);
    assert!(crate::edit::auto_take(&mut p, ib));
    let a = p.playlist_clips.iter().find(|c| c.id == ia).unwrap();
    let b = p.playlist_clips.iter().find(|c| c.id == ib).unwrap();
    assert!(a.take_group != 0 && a.take_group == b.take_group);
    assert!(a.muted && !b.muted, "suena solo la toma nueva");
    // un clip que no es grabación no se agrupa
    let (mut q, _, ib2) = take_project(16.0, 16.0, 0.0);
    q.samples.insert("a".into(), Arc::new(tone(4.0, 220.0)));
    assert!(!crate::edit::auto_take(&mut q, ib2));
}

#[test]
fn comping_a_short_take_splits_the_old_one_around_it() {
    let (mut p, ia, ib) = take_project(16.0, 4.0, 6.0);
    assert!(crate::edit::auto_take(&mut p, ib));
    let mut pieces: Vec<_> = p.playlist_clips.iter().filter(|c| c.take_group != 0 && c.id != ib).collect();
    pieces.sort_by(|x, y| x.start_step.total_cmp(&y.start_step));
    assert_eq!(pieces.len(), 3, "la toma vieja se corta en tres");
    assert_eq!((pieces[0].start_step, pieces[0].length_steps, pieces[0].muted), (0.0, 6.0, false));
    assert_eq!((pieces[1].start_step, pieces[1].length_steps, pieces[1].muted), (6.0, 4.0, true));
    assert_eq!((pieces[2].start_step, pieces[2].length_steps, pieces[2].muted), (10.0, 6.0, false));
    assert_eq!(pieces[2].offset_steps, 10.0, "el trozo final sigue leyendo el audio donde le toca");
    // elegir de nuevo la vieja en la zona intermedia cambia cuál suena
    let mid = pieces[1].id;
    assert!(crate::edit::comp_select(&mut p, mid));
    assert!(p.playlist_clips.iter().find(|c| c.id == ib).unwrap().muted);
    assert!(!p.playlist_clips.iter().find(|c| c.id == mid).unwrap().muted);
    let _ = ia;
    // y suena exactamente un clip a la vez: la energía es la de un solo clip
    let one = {
        let (mut q, _, _) = take_project(16.0, 16.0, 0.0);
        q.playlist_clips.retain(|c| matches!(&c.kind, ClipKind::Audio { sample_id, .. } if sample_id == "a"));
        energy(&render_song(&q, 44100))
    };
    assert!(energy(&render_song(&p, 44100)) < one * 1.3, "no deben sonar dos tomas a la vez");
}

#[test]
fn take_groups_survive_save_and_load() {
    let (mut p, _, ib) = take_project(16.0, 16.0, 0.0);
    crate::edit::auto_take(&mut p, ib);
    let q: ProjectState = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert!(q.playlist_clips.iter().all(|c| c.take_group != 0));
}

#[test]
fn recordings_land_on_the_armed_playlist_track() {
    let mut p = ProjectState::new_empty();
    p.playlist_clips.clear();
    p.samples.insert("r".into(), Arc::new(tone(1.0, 220.0)));
    assert!(p.add_recorded_clip("r", 0.0, 1));
    assert_eq!(p.playlist_clips[0].track_index, 0, "sin pista armada, la primera libre");
    p.playlist_tracks[3].record_armed = true;
    assert!(p.add_recorded_clip("r", 0.0, 1));
    assert_eq!(p.playlist_clips[1].track_index, 3);
    assert!(p.add_recorded_clip("r", 0.0, 1));
    assert_eq!(p.playlist_clips[2].track_index, 4, "ocupada: la siguiente libre, no una anterior");
    p.add_audio_clip("r", 0.0, 1);
    assert_eq!(p.playlist_clips[3].track_index, 1, "importar audio sigue usando la primera libre");
}

#[test]
fn voice_template_is_ready_to_record_and_survives_a_roundtrip() {
    let p = ProjectState::preset_project("Grabar voz");
    let voz = &p.mixer_tracks[1];
    assert_eq!((voz.name.as_str(), voz.record_input, voz.record_stereo), ("Voz", Some(0), false));
    assert!(!voz.input_monitor, "escuchar empieza apagado (realimentación)");
    assert_eq!(voz.effects.len(), 3);
    assert_eq!(p.mixer_tracks[2].name, "Inserción 2");
    assert!(p.playlist_tracks[0].record_armed && p.channels.is_empty());
    let q: ProjectState = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert!(q.same_content(&p));
    // un proyecto sin canales se puede reproducir sin fallar
    let _ = render_song(&p, 4410);
}

#[test]
fn track_delay_and_frozen_track_survive_save_and_reload() {
    let mut p = ProjectState::preset_project("Trap Demo 140");
    route_channels_to_inserts(&mut p);
    p.mixer_tracks[2].delay_ms = -35.5;
    p.mixer_tracks[3].delay_ms = 120.0;
    let idx = (1..p.mixer_tracks.len())
        .find(|&i| p.channels.iter().any(|c| c.mixer_track == i))
        .unwrap();
    crate::edit::freeze_track(&mut p, idx).unwrap();
    let path = tmp("freeze_roundtrip.flrs");
    crate::files::save_project(&p, &path).unwrap();
    let back = crate::files::load_project(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(back.mixer_tracks[2].delay_ms, -35.5);
    assert_eq!(back.mixer_tracks[3].delay_ms, 120.0);
    let id = back.mixer_tracks[idx].frozen.clone().expect("sigue congelada");
    assert!(back.samples.contains_key(&id), "la muestra congelada se guarda con el proyecto");
    assert!(back.mixer_tracks[idx].muted);
    // y se puede descongelar tras reabrir
    let mut back = back;
    crate::edit::unfreeze_track(&mut back, idx).unwrap();
    assert!(!back.samples.contains_key(&id));
}

#[test]
fn async_import_delivers_the_sample_without_blocking() {
    let path = std::env::temp_dir().join(format!("rustbeat-async-{}.wav", std::process::id()));
    let tone: Vec<f32> = (0..44100).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
    crate::wav::write_wav_stereo_i16(&path, 44100, &tone, &tone).unwrap();
    crate::formats::load_audio_async(path.clone(), eframe::egui::Context::default());
    let mut got = Vec::new();
    for _ in 0..200 {
        got = crate::formats::take_imports();
        if !got.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let _ = std::fs::remove_file(&path);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].1.as_ref().unwrap().left.len(), 44100);
}

/// El mismo plugin en proceso aparte suena igual que dentro, y su caída no tumba nada.
/// Necesita el programa compilado (`cargo build --release`), Dragonfly instalado y un servidor X para la ventana.
#[test]
fn isolated_clap_effect_matches_in_process_and_survives_kill() {
    own_process!(&["RoomReverb.clap"]);
    let info = crate::clap_host::scan().into_iter().find(|p| p.name.contains("Room")).expect("falta Dragonfly Room Reverb");
    let fx = crate::clap_host::new_effect(5, &info, 44100.0).unwrap();
    let plugin = fx.plugin.clone().unwrap();
    let (mut local, mut local_processor, _) =
        crate::clap_host::instantiate(std::path::Path::new(&plugin.path), &plugin.id, 44100.0, None).unwrap();
    let (mut control, audio, latency) = crate::remote::spawn_effect(&plugin, 44100.0).unwrap();
    let mut remote_processor = crate::clap_host::Processor::remote(&plugin.id, audio, latency);
    assert_eq!(local_processor.latency_samples(), remote_processor.latency_samples());

    let mut seed = 12345u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    };
    let mut worst = 0.0f32;
    let mut energy_out = 0.0f32;
    for _ in 0..64 * 40 {
        let (l, r) = (noise() * 0.3, noise() * 0.3);
        let a = local_processor.process(l, r, &fx);
        let b = remote_processor.process(l, r, &fx);
        worst = worst.max((a.0 - b.0).abs()).max((a.1 - b.1).abs());
        energy_out += b.0 * b.0;
    }
    assert!(energy_out > 0.001, "el efecto remoto debe producir sonido");
    assert!(worst < 1e-5, "diferencia entre dentro y fuera del proceso: {worst}");

    // ventana, cambios y estado a través del proceso hijo
    control.open_gui("prueba", &plugin.id).unwrap();
    let result = control.tick();
    assert!(!result.closed);
    assert!(control.save_state(&plugin.params).is_some());
    control.close_gui();

    // si el proceso muere, la señal pasa tal cual y nada se rompe
    control.kill_for_test();
    let mut passed = 0;
    for _ in 0..64 * 4 {
        let out = remote_processor.process(0.25, -0.25, &fx);
        assert!(out.0.is_finite() && out.1.is_finite());
        passed += 1;
    }
    assert_eq!(passed, 256);
    assert_eq!(remote_processor.latency_samples(), 64, "tras la caída el efecto queda en modo paso");
    let _ = &mut local;
}

/// Un plugin colgado (proceso detenido) no cuelga el audio: tras el plazo el efecto pasa a modo paso.
#[test]
#[cfg(unix)]
fn isolated_clap_effect_that_hangs_is_given_up_on() {
    own_process!(&["RoomReverb.clap"]);
    let info = crate::clap_host::scan().into_iter().find(|p| p.name.contains("Room")).expect("falta Dragonfly Room Reverb");
    let fx = crate::clap_host::new_effect(6, &info, 44100.0).unwrap();
    let plugin = fx.plugin.clone().unwrap();
    let (control, audio, latency) = crate::remote::spawn_effect(&plugin, 44100.0).unwrap();
    let mut processor = crate::clap_host::Processor::remote(&plugin.id, audio, latency);
    for _ in 0..128 {
        processor.process(0.1, 0.1, &fx);
    }
    // SAFETY: detiene solo el proceso hijo que acabamos de lanzar
    unsafe { libc::kill(control.pid() as i32, libc::SIGSTOP) };
    // la señal no es instantánea: con la máquina cargada el hijo aún puede contestar un bloque en
    // vuelo, así que se dan varios bloques y solo el primero que lo necesite espera el plazo
    std::thread::sleep(std::time::Duration::from_millis(30));
    let started = std::time::Instant::now();
    for _ in 0..64 * 4 {
        processor.process(0.1, 0.1, &fx);
    }
    let waited = started.elapsed();
    // esperó el plazo una vez (150 ms) y después ya no volvió a esperar
    assert!(waited >= std::time::Duration::from_millis(100), "no esperó al plugin: {waited:?}");
    assert!(waited < std::time::Duration::from_millis(400), "esperó demasiado: {waited:?}");
    // SAFETY: igual que arriba; el hijo se mata al soltar `control`
    unsafe { libc::kill(control.pid() as i32, libc::SIGKILL) };
}

/// Un instrumento CLAP en proceso aparte toca lo mismo que dentro, y su caída solo lo silencia.
#[test]
fn isolated_clap_instrument_matches_in_process_and_survives_kill() {
    own_process!(&["Nekobi.clap"]);
    use crate::instrument::{HostedInstrument, RemoteInstrument};
    let info = crate::clap_host::scan().into_iter().find(|p| p.name.contains("Nekobi")).expect("falta Nekobi");
    let plugin = crate::clap_host::new_instrument(&info, 44100.0).unwrap();
    let (_instance, local, _) =
        crate::clap_host::instantiate_instrument(std::path::Path::new(&plugin.path), &plugin.id, 44100.0, None).unwrap();
    let mut local = HostedInstrument::Clap(local);
    let (mut control, audio, latency) = crate::remote::spawn_instrument(&plugin, 44100.0).unwrap();
    let mut remote = HostedInstrument::Remote(RemoteInstrument::new(&plugin.id, audio, latency));
    assert_eq!(local.latency_samples(), remote.latency_samples());

    let (mut worst, mut loud) = (0.0f32, 0.0f32);
    for block in 0..200 {
        if block == 0 {
            for i in [&mut local, &mut remote] {
                i.note_on(48, 0.9, 3000);
            }
        }
        if block == 30 {
            for i in [&mut local, &mut remote] {
                i.note_on(60, 0.7, 0); // en directo
            }
        }
        if block == 60 {
            for i in [&mut local, &mut remote] {
                i.release_live(60);
            }
        }
        let a = *local.render(&plugin, 64);
        let b = *remote.render(&plugin, 64);
        for c in 0..2 {
            for k in 0..64 {
                worst = worst.max((a[c][k] - b[c][k]).abs());
                loud = loud.max(b[c][k].abs());
            }
        }
        assert_eq!(local.held_notes() > 0, remote.held_notes() > 0, "bloque {block}");
    }
    assert!(loud > 0.01, "el instrumento remoto debe sonar");
    assert!(worst < 1e-5, "diferencia entre dentro y fuera del proceso: {worst}");

    control.open_gui("prueba", &plugin.id).unwrap();
    assert!(!control.tick().closed);
    assert!(control.save_state(&plugin.params).is_some());
    control.close_gui();

    remote.note_on(50, 1.0, 0);
    control.kill_for_test();
    for _ in 0..10 {
        let out = *remote.render(&plugin, 64);
        assert!(out.iter().flatten().all(|v| *v == 0.0 || v.is_finite()));
    }
    assert!(control.is_dead() || remote.render(&plugin, 64).iter().flatten().all(|v| *v == 0.0));
}

/// Con dos instrumentos CLAP aislados a la vez (`RUSTBEAT_ISOLATE=1`), pedirles el bloque en
/// paralelo (`multithread_generators` + `generator_pool`) debe sonar igual que pedírselo uno
/// detrás de otro: solo cambia quién hace la llamada al proceso aparte, no el resultado.
#[cfg(unix)]
#[test]
fn multithread_generators_matches_serial_rendering() {
    own_process!(&["Nekobi.clap", "Kars.clap"]);
    // SAFETY: el test se ejecuta solo en su propio proceso (own_process!) y nadie más lee esto a la vez
    unsafe { std::env::set_var("RUSTBEAT_ISOLATE", "1") };
    let found = crate::clap_host::scan();
    let mut p = ProjectState::new_empty();
    p.metronome_enabled = false;
    p.loop_mode = LoopMode::Pattern;
    let mut ids = Vec::new();
    for wanted in ["Nekobi", "Kars"] {
        let info = found
            .iter()
            .find(|p| p.instrument && p.name == wanted)
            .unwrap_or_else(|| panic!("falta {wanted}"));
        let plugin = crate::clap_host::new_instrument(info, 44100.0).unwrap();
        ids.push(p.add_channel_clap(plugin));
    }
    route_channels_to_inserts(&mut p);
    p.active_pattern_mut().unwrap().length_steps = 32;
    for (i, id) in ids.iter().enumerate() {
        p.active_pattern_mut().unwrap().channels.get_mut(id).unwrap().notes = vec![NoteEvent {
            id: 1,
            pitch: 48 + i as i32 * 5,
            start_step: 0.0,
            duration_steps: 16.0,
            velocity: 0.9,
            pan: 0.0,
            slide: false,
        }];
    }

    let run = |pool: bool| {
        let mut rack = crate::clap_host::Rack::default();
        let mut core = AudioCore::new(44100.0, p.clone());
        let (list, errors) = rack.missing_instruments(&p.channels, 44100.0);
        assert!(errors.is_empty(), "{errors:?}");
        for (channel, instrument) in list {
            core.handle_command(AudioCommand::AddInstrument(channel, Box::new(instrument)));
        }
        core.multithread_generators = pool;
        if pool {
            core.generator_pool = Some(crate::parallel::WorkerPool::new(3, || {}));
        }
        core.handle_command(AudioCommand::Play);
        let out = render(&mut core, 44100 * 2);
        drop(core);
        drop(rack);
        out
    };
    let serial = run(false);
    let parallel = run(true);
    assert!(energy(&serial) > 0.003, "deben sonar los dos instrumentos");
    let worst = serial.iter().zip(&parallel).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(worst < 1e-5, "diferencia entre serie y paralelo: {worst}");
    unsafe { std::env::remove_var("RUSTBEAT_ISOLATE") };
}

/// Con un único instrumento aislado, el reparto en el pool (`len <= 1` se ejecuta ahí mismo, sin
/// tocar los hilos) no debe dejarlo en silencio: regresión de una condición `pending.len() > 1`
/// que se saltaba tanto la parte paralela como la serie para este caso.
#[cfg(unix)]
#[test]
fn multithread_generators_does_not_silence_a_single_isolated_plugin() {
    own_process!(&["Nekobi.clap"]);
    // SAFETY: el test se ejecuta solo en su propio proceso (own_process!) y nadie más lee esto a la vez
    unsafe { std::env::set_var("RUSTBEAT_ISOLATE", "1") };
    let info = crate::clap_host::scan()
        .into_iter()
        .find(|p| p.instrument && p.name == "Nekobi")
        .expect("falta Nekobi");
    let plugin = crate::clap_host::new_instrument(&info, 44100.0).unwrap();
    let mut p = ProjectState::new_empty();
    p.metronome_enabled = false;
    p.loop_mode = LoopMode::Pattern;
    let id = p.add_channel_clap(plugin);
    route_channels_to_inserts(&mut p);
    p.active_pattern_mut().unwrap().length_steps = 32;
    p.active_pattern_mut().unwrap().channels.get_mut(&id).unwrap().notes = vec![NoteEvent {
        id: 1,
        pitch: 48,
        start_step: 0.0,
        duration_steps: 16.0,
        velocity: 0.9,
        pan: 0.0,
        slide: false,
    }];

    let mut rack = crate::clap_host::Rack::default();
    let mut core = AudioCore::new(44100.0, p.clone());
    let (list, errors) = rack.missing_instruments(&p.channels, 44100.0);
    assert!(errors.is_empty(), "{errors:?}");
    for (channel, instrument) in list {
        core.handle_command(AudioCommand::AddInstrument(channel, Box::new(instrument)));
    }
    core.multithread_generators = true;
    core.generator_pool = Some(crate::parallel::WorkerPool::new(3, || {}));
    core.handle_command(AudioCommand::Play);
    let out = render(&mut core, 44100 * 2);
    drop(core);
    drop(rack);
    assert!(energy(&out) > 0.003, "con un solo plugin aislado no debe sonar en silencio");
    unsafe { std::env::remove_var("RUSTBEAT_ISOLATE") };
}

/// Con "manda todo al pool" (truco de prueba: ignora si el efecto es un plugin aislado o no, para
/// poder probar el mecanismo de reparto en sí con efectos nativos deterministas) el resultado debe
/// ser exactamente igual al de siempre en serie, muchas veces seguidas: cualquier carrera entre
/// hilos saldría como una diferencia, por pequeña que fuera.
#[test]
fn multithread_mixer_matches_serial_rendering_exactly() {
    let mut p = ProjectState::new_empty();
    p.loop_mode = LoopMode::Song;
    p.bpm = 120.0;
    p.metronome_enabled = false;
    p.playlist_clips.clear();
    for (track, hz) in [(1usize, 220.0), (2, 330.0), (3, 440.0), (4, 550.0)] {
        let name = format!("s{track}");
        p.samples.insert(name.clone(), Arc::new(tone(2.0, hz)));
        assert!(p.add_audio_clip(&name, 0.0, track));
    }
    p.mixer_tracks[1].effects.push(crate::model::MixerEffect::new(1, EffectType::Delay));
    p.mixer_tracks[2].effects.push(crate::model::MixerEffect::new(2, EffectType::Reverb));
    p.mixer_tracks[3].eq_bands[0].gain_db = 6.0;
    p.mixer_tracks[1].pan = -0.3;
    p.mixer_tracks[2].pan = 0.3;
    p.mixer_tracks[1].sidechain = Some((3, 0.8));
    p.mixer_tracks[1].sends = vec![(5, 0.6)];
    p.mixer_tracks[2].sends = vec![(5, 0.4)];
    p.mixer_tracks[5].delay_ms = 5.0;

    let run = |pool: bool| {
        let mut core = AudioCore::new(44100.0, p.clone());
        core.multithread_mixer = pool;
        core.force_pool_all = pool;
        if pool {
            core.generator_pool = Some(crate::parallel::WorkerPool::new(4, || {}));
        }
        core.handle_command(AudioCommand::Play);
        let frames = 44100 * 2;
        let (mut l, mut r) = (vec![0.0f32; frames], vec![0.0f32; frames]);
        let sizes = [100usize, 512, 37, 256, 64, 1];
        let (mut offset, mut i) = (0, 0);
        while offset < frames {
            let n = sizes[i % sizes.len()].min(frames - offset);
            core.render_block(&mut l[offset..offset + n], &mut r[offset..offset + n]);
            offset += n;
            i += 1;
        }
        let dispatches = core.pool_dispatch_count.load(std::sync::atomic::Ordering::Relaxed);
        (l, r, dispatches)
    };

    for _ in 0..20 {
        let (serial_l, serial_r, serial_dispatches) = run(false);
        let (pooled_l, pooled_r, pooled_dispatches) = run(true);
        assert_eq!(serial_dispatches, 0);
        assert!(pooled_dispatches > 0, "la prueba tiene que llegar de verdad al pool");
        assert_eq!(serial_l, pooled_l, "canal izquierdo distinto entre serie y pool");
        assert_eq!(serial_r, pooled_r, "canal derecho distinto entre serie y pool");
    }
}

/// Con dos efectos de Mezclador aislados de verdad (uno por pista), repartirlos entre hilos suena
/// igual que pedirlos uno detrás de otro, y de verdad se llega al pool (no solo en teoría).
#[test]
fn multithread_mixer_isolated_effects_match_serial_and_reach_the_pool() {
    own_process!(&["RoomReverb.clap"]);
    let info = crate::clap_host::scan().into_iter().find(|p| p.name.contains("Room")).expect("falta Dragonfly Room Reverb");

    let mut p = ProjectState::new_empty();
    p.loop_mode = LoopMode::Song;
    p.bpm = 120.0;
    p.metronome_enabled = false;
    p.playlist_clips.clear();
    p.samples.insert("a".into(), Arc::new(tone(1.0, 220.0)));
    p.samples.insert("b".into(), Arc::new(tone(1.0, 330.0)));
    assert!(p.add_audio_clip("a", 0.0, 1));
    assert!(p.add_audio_clip("b", 0.0, 2));
    let fx1 = crate::clap_host::new_effect(101, &info, 44100.0).unwrap();
    let fx2 = crate::clap_host::new_effect(102, &info, 44100.0).unwrap();
    p.mixer_tracks[1].effects.push(fx1.clone());
    p.mixer_tracks[2].effects.push(fx2.clone());

    // `_control` tiene que vivir hasta después del render: al soltarlo se cierra el socket de
    // control y el proceso del plugin sale solo en milisegundos (ver `host_run`'s `Wait::Closed`),
    // así que si se suelta al final de cada vuelta del for (en vez de guardarse aquí) el plugin ya
    // está muerto antes de renderizar nada y la comparación serie/pool pasaría igual sin haber
    // tocado nunca un proceso aislado de verdad.
    let run = |pool: bool| {
        let mut core = AudioCore::new(44100.0, p.clone());
        let mut controls = Vec::new();
        for fx in [&fx1, &fx2] {
            let plugin = fx.plugin.clone().unwrap();
            let (control, audio, latency) = crate::remote::spawn_effect(&plugin, 44100.0).unwrap();
            let processor = crate::clap_host::Processor::remote(&plugin.id, audio, latency);
            core.handle_command(AudioCommand::AddPlugin(fx.id, Box::new(processor)));
            controls.push(control);
        }
        core.multithread_mixer = pool;
        if pool {
            core.generator_pool = Some(crate::parallel::WorkerPool::new(3, || {}));
        }
        core.handle_command(AudioCommand::Play);
        let out = render(&mut core, 44100 * 2);
        let dispatches = core.pool_dispatch_count.load(std::sync::atomic::Ordering::Relaxed);
        drop(controls);
        (out, dispatches)
    };
    let dry = {
        let mut core = AudioCore::new(44100.0, {
            let mut p = p.clone();
            p.mixer_tracks[1].effects.clear();
            p.mixer_tracks[2].effects.clear();
            p
        });
        core.handle_command(AudioCommand::Play);
        render(&mut core, 44100 * 2)
    };
    let (serial, serial_dispatches) = run(false);
    let (parallel, parallel_dispatches) = run(true);
    assert!(energy(&serial) > 0.003, "deben sonar las dos pistas");
    assert_eq!(serial_dispatches, 0);
    assert!(parallel_dispatches > 0, "la prueba tiene que llegar de verdad al pool");
    let worst = serial.iter().zip(&parallel).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(worst < 1e-5, "diferencia entre serie y pool: {worst}");
    // comparar la señal entera contra la seca no sirve: el propio retardo que añade el plugin
    // (`latency_samples`) ya desplaza la onda lo bastante como para superar cualquier margen
    // razonable, incluso con el proceso muerto. En vez de eso, se mide la cola después de que el
    // clip de 1 s termine: sin reverberación de verdad ahí no debería quedar nada sonando.
    let tail = |v: &[f32]| energy(&v[(44100 * 11 / 10)..(44100 * 19 / 10)]);
    assert!(tail(&dry) < 1e-4, "no debería quedar nada sonando tras el clip sin efecto");
    assert!(tail(&serial) > 1e-3, "la cola de la reverberación aislada no se nota: ¿de verdad se está procesando?");
}

/// Si uno de los dos efectos aislados de la tanda muere a mitad de render, el audio sigue siendo
/// finito y la otra pista (con su propio proceso, aparte) sigue sonando.
#[test]
fn multithread_mixer_survives_an_isolated_effect_crash() {
    own_process!(&["RoomReverb.clap"]);
    let info = crate::clap_host::scan().into_iter().find(|p| p.name.contains("Room")).expect("falta Dragonfly Room Reverb");

    let mut p = ProjectState::new_empty();
    p.loop_mode = LoopMode::Song;
    p.bpm = 120.0;
    p.metronome_enabled = false;
    p.playlist_clips.clear();
    // Los clips terminan justo cuando se mata la pista 1 (ver más abajo): así, si la pista 2
    // muriera también, su reserva en seco no tendría nada que dejar pasar y «after» se quedaría
    // en silencio en vez de seguir sonando por casualidad.
    p.samples.insert("a".into(), Arc::new(tone(1.0, 220.0)));
    p.samples.insert("b".into(), Arc::new(tone(1.0, 330.0)));
    assert!(p.add_audio_clip("a", 0.0, 1));
    assert!(p.add_audio_clip("b", 0.0, 2));
    let fx1 = crate::clap_host::new_effect(201, &info, 44100.0).unwrap();
    let fx2 = crate::clap_host::new_effect(202, &info, 44100.0).unwrap();
    p.mixer_tracks[1].effects.push(fx1.clone());
    p.mixer_tracks[2].effects.push(fx2.clone());
    // La pista 1 (la que se va a matar) no llega al Maestro: así lo que se mida en «after» es
    // solo lo que produce la pista 2, con su propio proceso aparte. Si se leyera la mezcla
    // completa, el paso de la pista 1 a seco al fallar deja un golpe breve (~2000 muestras) al
    // fallar el plugin, indistinguible de una cola de reverberación real y de parecida magnitud
    // tanto si la pista 2 sigue viva como si también hubiera muerto: no sirve para demostrar nada.
    p.mixer_tracks[1].route_to_master = false;

    let mut core = AudioCore::new(44100.0, p);
    let plugin1 = fx1.plugin.clone().unwrap();
    let (mut control1, audio1, latency1) = crate::remote::spawn_effect(&plugin1, 44100.0).unwrap();
    core.handle_command(AudioCommand::AddPlugin(
        fx1.id,
        Box::new(crate::clap_host::Processor::remote(&plugin1.id, audio1, latency1)),
    ));
    let plugin2 = fx2.plugin.clone().unwrap();
    let (_control2, audio2, latency2) = crate::remote::spawn_effect(&plugin2, 44100.0).unwrap();
    core.handle_command(AudioCommand::AddPlugin(
        fx2.id,
        Box::new(crate::clap_host::Processor::remote(&plugin2.id, audio2, latency2)),
    ));
    core.multithread_mixer = true;
    core.generator_pool = Some(crate::parallel::WorkerPool::new(3, || {}));
    core.handle_command(AudioCommand::Play);

    let before = render(&mut core, 44100);
    // `before` solo lleva la pista 2 (la 1 no va al Maestro), pero las dos se procesan: lo
    // confirma `pool_dispatch_count`, no la energía de esta mezcla.
    assert!(energy(&before) > 0.003, "la pista 2 debe sonar antes de matar nada");
    assert!(core.pool_dispatch_count.load(std::sync::atomic::Ordering::Relaxed) > 0);

    control1.kill_for_test();
    let after = render(&mut core, 44100);
    assert!(after.iter().all(|v| v.is_finite()), "la caída de un efecto no debe dejar basura en el audio");
    // Al fallar un plugin remoto, el propio cambio de retardo de la reserva en seco dentro de
    // `Processor::run` deja un golpe breve (bajo 5000 muestras, ~113 ms) en lo que vaya por esa
    // pista, con o sin señal de entrada detrás: medir el silencio entero de «after» no distingue
    // una pista 2 viva de una muerta (las dos pasan de 0.003 con solo ese golpe). Pasado ese
    // margen, sin ningún golpe de por medio, lo único que puede seguir sonando es la cola de
    // reverberación de verdad de la pista 2.
    assert!(
        energy(&after[5000..]) > 5e-4,
        "la cola de reverberación de la pista 2, con su propio proceso aparte, debe seguir sonando tras matar al otro"
    );
}

/// Un efecto VST3 en proceso aparte suena igual que dentro; ventana y estado pasan por el hijo.
#[test]
fn isolated_vst3_effect_matches_in_process_and_survives_kill() {
    own_process!(&["RoomReverb.vst3"]);
    let info = crate::vst3_fx::scan().into_iter().find(|p| p.name.contains("Room")).expect("falta Dragonfly Room VST3");
    let fx = crate::clap_host::new_effect(8, &info, 44100.0).unwrap();
    let plugin = fx.plugin.clone().unwrap();
    let local = crate::vst3_fx::Effect::load_state(&info.path, 44100.0, false, None).unwrap();
    let mut local = crate::clap_host::Processor::vst3(&plugin.id, local);
    let (mut control, audio, latency) = crate::remote::spawn_effect(&plugin, 44100.0).unwrap();
    let mut remote = crate::clap_host::Processor::remote(&plugin.id, audio, latency);
    assert_eq!(local.latency_samples(), remote.latency_samples());

    let mut seed = 777u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    };
    let (mut worst, mut energy_out) = (0.0f32, 0.0f32);
    for _ in 0..64 * 40 {
        let (l, r) = (noise() * 0.3, noise() * 0.3);
        let a = local.process(l, r, &fx);
        let b = remote.process(l, r, &fx);
        worst = worst.max((a.0 - b.0).abs()).max((a.1 - b.1).abs());
        energy_out += b.0 * b.0;
    }
    assert!(energy_out > 0.001, "el efecto remoto debe producir sonido");
    assert!(worst < 1e-4, "diferencia entre dentro y fuera del proceso: {worst}");

    control.open_gui("prueba", &plugin.id).unwrap();
    for _ in 0..5 {
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(!control.tick().closed);
    }
    let state = control.save_state(&plugin.params).expect("estado VST3");
    assert!(!state.is_empty());
    control.close_gui();

    control.kill_for_test();
    for _ in 0..64 * 4 {
        let out = remote.process(0.25, -0.25, &fx);
        assert!(out.0.is_finite() && out.1.is_finite());
    }
    assert_eq!(remote.latency_samples(), 64, "tras la caída el efecto queda en modo paso");
}

/// Exportar con el plugin en proceso aparte da lo mismo que dentro; y si el proceso muere a mitad, se avisa.
#[cfg(unix)]
#[test]
fn isolated_export_matches_in_process_and_reports_a_dead_plugin() {
    own_process!(&["RoomReverb.clap"]);
    let info = crate::clap_host::scan().into_iter().find(|p| p.name.contains("Room")).expect("falta Dragonfly Room Reverb");
    let fx = crate::clap_host::new_effect(81, &info, 44100.0).unwrap();
    let mut p = clip_project();
    p.playlist_clips[0].length_steps = 4.0;
    p.mixer_tracks[1].effects.push(fx);
    let local = crate::export::render(&p, LoopMode::Song, 44100, true, Default::default());
    assert!(local.plugin_errors.is_empty());

    // SAFETY: el test se ejecuta solo (scripts/test-plugins.sh) y nadie más lee el entorno a la vez
    unsafe { std::env::set_var("RUSTBEAT_ISOLATE", "1") };
    let remote = crate::export::render(&p, LoopMode::Song, 44100, true, Default::default());
    assert!(remote.plugin_errors.is_empty(), "{:?}", remote.plugin_errors);
    assert_eq!(local.master.0.len(), remote.master.0.len());
    let worst = local.master.0.iter().zip(&remote.master.0).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(worst < 1e-4, "diferencia exportando dentro y fuera del proceso: {worst}");
    assert_eq!(local.stems.len(), remote.stems.len());
    assert!(energy(&remote.master.0[30000..44100]) > 0.001, "la cola de la reverb debe estar");

    // un proceso de plugin que muere durante el render se nota
    let me = std::process::id().to_string();
    let killer = std::thread::spawn(move || {
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(25));
            let out = std::process::Command::new("pgrep").args(["-P", &me, "-f", "plugin-host"]).output().unwrap();
            let pids = String::from_utf8_lossy(&out.stdout).to_string();
            if let Some(pid) = pids.split_whitespace().next() {
                std::process::Command::new("kill").args(["-9", pid]).status().unwrap();
                return true;
            }
        }
        false
    });
    let broken = crate::export::render(&p, LoopMode::Song, 44100, false, Default::default());
    assert!(killer.join().unwrap(), "no se encontró el proceso del plugin para matarlo");
    assert!(
        broken.plugin_errors.iter().any(|e| e.contains("dejó de responder")),
        "debe avisar: {:?}",
        broken.plugin_errors
    );
    assert!(broken.master.0.iter().all(|v| v.is_finite()));
    // y exportar a archivo falla en vez de escribir una mezcla sin el efecto
    let kill_again = std::thread::spawn({
        let me = std::process::id().to_string();
        move || {
            for _ in 0..200 {
                std::thread::sleep(std::time::Duration::from_millis(25));
                let out = std::process::Command::new("pgrep").args(["-P", &me, "-f", "plugin-host"]).output().unwrap();
                if let Some(pid) = String::from_utf8_lossy(&out.stdout).split_whitespace().next() {
                    std::process::Command::new("kill").args(["-9", pid]).status().unwrap();
                    return;
                }
            }
        }
    });
    let frozen = crate::edit::freeze_render(&p, 1, Default::default());
    kill_again.join().unwrap();
    assert!(frozen.is_err(), "congelar con el plugin muerto debe fallar");
    unsafe { std::env::remove_var("RUSTBEAT_ISOLATE") };
}

/// Tras caerse el proceso de un plugin, «Recargar» lo lanza de nuevo y vuelve a procesar.
#[cfg(unix)]
#[test]
fn isolated_plugin_can_be_reloaded_after_a_crash() {
    own_process!(&["RoomReverb.clap"]);
    let info = crate::clap_host::scan().into_iter().find(|p| p.name.contains("Room")).expect("falta Dragonfly Room Reverb");
    let fx = crate::clap_host::new_effect(82, &info, 44100.0).unwrap();
    let mut tracks = clip_project().mixer_tracks;
    tracks[1].effects.push(fx.clone());
    // SAFETY: el test se ejecuta solo (scripts/test-plugins.sh)
    unsafe { std::env::set_var("RUSTBEAT_ISOLATE", "1") };
    let mut rack = crate::clap_host::Rack::default();
    let (mut ready, errors) = rack.missing(&tracks, 44100.0);
    assert!(errors.is_empty(), "{errors:?}");
    let (_, mut processor) = ready.pop().unwrap();
    let healthy = processor.latency_samples();
    assert_eq!(rack.reload_dead(), 0, "nada que recargar mientras vive");

    rack.kill_remotes_for_test();
    for _ in 0..128 {
        processor.process(0.2, 0.2, &fx);
    }
    assert_eq!(rack.dead_plugins().len(), 1);
    assert_eq!(processor.latency_samples(), 64, "caído: modo paso");
    assert!(rack.missing(&tracks, 44100.0).0.is_empty(), "sin recargar no se vuelve a lanzar");

    assert_eq!(rack.reload_dead(), 1);
    assert!(rack.dead_plugins().is_empty());
    let (mut again, errors) = rack.missing(&tracks, 44100.0);
    assert!(errors.is_empty() && again.len() == 1, "{errors:?}");
    let (_, mut fresh) = again.pop().unwrap();
    assert_eq!(fresh.latency_samples(), healthy);
    let mut energy_out = 0.0f32;
    for i in 0..64 * 40 {
        let x = if i % 50 < 25 { 0.3 } else { -0.3 };
        let out = fresh.process(x, x, &fx);
        energy_out += out.0 * out.0;
    }
    assert!(energy_out > 0.001, "el plugin recargado debe procesar");
    assert!(rack.dead_plugins().is_empty());
    unsafe { std::env::remove_var("RUSTBEAT_ISOLATE") };
}

/// Con el aislamiento, añadir un plugin lee sus parámetros en otro proceso: el principal no carga el plugin.
#[cfg(unix)]
#[test]
fn isolated_discovery_reads_parameters_without_loading_the_plugin_here() {
    own_process!(&["RoomReverb.clap", "Nekobi.clap", "RoomReverb.vst3"]);
    let loaded = |word: &str| std::fs::read_to_string("/proc/self/maps").unwrap().to_lowercase().contains(word);
    let found = crate::clap_host::scan();
    let room = found.iter().find(|p| p.name.contains("Room")).expect("falta Dragonfly Room Reverb").clone();
    let nekobi = found.iter().find(|p| p.name.contains("Nekobi")).expect("falta Nekobi").clone();
    let vst_room = crate::vst3_fx::scan().into_iter().find(|p| p.name.contains("Room")).expect("falta Dragonfly Room VST3");

    // SAFETY: el test se ejecuta solo (scripts/test-plugins.sh)
    unsafe { std::env::set_var("RUSTBEAT_ISOLATE", "1") };
    // un hilo vigila los mapas de memoria: si el plugin se cargara aquí, aunque fuera un instante, se vería
    let watching = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let sighted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watcher = {
        let (watching, sighted) = (watching.clone(), sighted.clone());
        std::thread::spawn(move || {
            while watching.load(std::sync::atomic::Ordering::Relaxed) {
                if loaded("dragonfly") || loaded("nekobi") {
                    sighted.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
        })
    };
    let fx = crate::clap_host::new_effect(1, &room, 44100.0).unwrap().plugin.unwrap();
    let inst = crate::clap_host::new_instrument(&nekobi, 44100.0).unwrap();
    let vst = crate::clap_host::new_effect(2, &vst_room, 44100.0).unwrap().plugin.unwrap();
    watching.store(false, std::sync::atomic::Ordering::Relaxed);
    watcher.join().unwrap();
    unsafe { std::env::remove_var("RUSTBEAT_ISOLATE") };
    assert!(!sighted.load(std::sync::atomic::Ordering::Relaxed), "el proceso principal no debe cargar el plugin");

    // dentro del proceso (referencia); el mismo vigilante debe ver el plugin si se carga aquí
    let watching = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let sighted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watcher = {
        let (watching, sighted) = (watching.clone(), sighted.clone());
        std::thread::spawn(move || {
            while watching.load(std::sync::atomic::Ordering::Relaxed) {
                if loaded("dragonfly") {
                    sighted.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
        })
    };
    let local_fx = crate::clap_host::new_effect(1, &room, 44100.0).unwrap().plugin.unwrap();
    let local_inst = crate::clap_host::new_instrument(&nekobi, 44100.0).unwrap();
    let local_vst = crate::clap_host::new_effect(2, &vst_room, 44100.0).unwrap().plugin.unwrap();
    watching.store(false, std::sync::atomic::Ordering::Relaxed);
    watcher.join().unwrap();
    assert!(sighted.load(std::sync::atomic::Ordering::Relaxed), "el vigilante debe ver el plugin cuando sí se carga aquí");
    assert!(!fx.params.is_empty() && !inst.params.is_empty() && !vst.params.is_empty());
    assert_eq!(fx.params, local_fx.params);
    assert_eq!(inst.params, local_inst.params);
    assert_eq!(vst.params, local_vst.params);
}

/// Un proyecto de Rustbeat exportado como .flp nuevo se vuelve a leer con el mismo contenido.
#[test]
fn new_projects_export_to_flp_and_read_back() {
    let mut p = ProjectState::new_empty();
    p.bpm = 128.0;
    p.name = "Prueba export".into();
    p.channels.clear();
    p.playlist_clips.clear();
    p.patterns.clear();
    let kick = p.add_channel_sampler("kick".into(), Arc::new(tone(0.5, 80.0)));
    let lead = p.add_channel_sampler("lead".into(), Arc::new(tone(1.0, 440.0)));
    let pattern = p.add_pattern();
    {
        let pat = p.patterns.iter_mut().find(|x| x.id == pattern).unwrap();
        pat.length_steps = 32;
        let data = pat.channels.get_mut(&kick).unwrap();
        data.ensure_len(32);
        data.steps[0].active = true;
        data.steps[8].active = true;
        let data = pat.channels.get_mut(&lead).unwrap();
        data.notes.push(NoteEvent { id: 900, pitch: 64, start_step: 4.0, duration_steps: 2.5, velocity: 0.8, pan: 0.0, slide: false });
        data.notes.push(NoteEvent { id: 901, pitch: 67, start_step: 12.0, duration_steps: 1.0, velocity: 0.5, pan: -0.5, slide: false });
    }
    p.channels.iter_mut().find(|c| c.id == lead).unwrap().mixer_track = 3;
    p.mixer_tracks[1].effects.push(crate::model::MixerEffect::new(1, EffectType::Reverb));
    p.samples.insert("voz".into(), Arc::new(tone(2.0, 300.0)));
    assert!(p.add_audio_clip("voz", 32.0, 1));
    let mut clip = p.playlist_clips[0].clone();
    (clip.id, clip.pattern_id, clip.kind) = (9999, pattern.clone(), ClipKind::Pattern);
    (clip.start_step, clip.length_steps, clip.track_index) = (16.0, 16.0, 2);
    p.playlist_clips.push(clip);

    let dir = tmp("flp_export_dir");
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("cancion.flp");
    let loss = crate::flp_export::export(&p, &path).unwrap();
    assert_eq!(loss.effects, 1);
    assert!(loss.silent_channels.is_empty());

    let bytes = std::fs::read(&path).unwrap();
    // el archivo es un FLP bien formado: la cabecera y todos los eventos se leen
    let (ppq, version, events) = crate::flp::parse(&bytes).unwrap();
    assert_eq!((ppq, version), (96, (25, 2)));
    assert!(events.iter().any(|e| e.id == 233) && events.iter().any(|e| e.id == 224));

    let back = crate::flp::import(&bytes, &dir, None, "cancion").unwrap();
    assert_eq!(back.missing_samples, 0, "los audios deben encontrarse en la carpeta _muestras");
    let q = back.project;
    assert_eq!(q.bpm, 128.0);
    // dos canales + el audio de la Playlist
    assert_eq!(q.channels.len(), 3);
    assert_eq!(q.channels[0].name, p.channels[0].name);
    assert_eq!(q.channels[1].mixer_track, 3);
    let pat = &q.patterns[0];
    let kick_back = &pat.channels[&q.channels[0].id];
    let mut kick_starts: Vec<f32> = kick_back.notes.iter().map(|n| n.start_step).collect();
    kick_starts.sort_by(f32::total_cmp);
    assert_eq!(kick_starts, vec![0.0, 8.0]);
    let lead_back = &pat.channels[&q.channels[1].id];
    let mut notes: Vec<_> = lead_back.notes.iter().map(|n| (n.pitch, n.start_step, n.duration_steps)).collect();
    notes.sort_by(|a, b| a.1.total_cmp(&b.1));
    assert_eq!(notes, vec![(64, 4.0, 2.5), (67, 12.0, 1.0)]);
    assert!((lead_back.notes.iter().find(|n| n.pitch == 67).unwrap().pan + 0.5).abs() < 0.02);
    let pattern_clip = q.playlist_clips.iter().find(|c| matches!(c.kind, ClipKind::Pattern)).unwrap();
    assert_eq!((pattern_clip.start_step, pattern_clip.track_index), (16.0, 2));
    let audio_clip = q.playlist_clips.iter().find(|c| matches!(c.kind, ClipKind::Audio { .. })).unwrap();
    assert_eq!((audio_clip.start_step, audio_clip.track_index), (32.0, 0));
    // para revisarlo con otros lectores de .flp: RUSTBEAT_KEEP_FLP=<carpeta> conserva el resultado
    if let Some(keep) = std::env::var_os("RUSTBEAT_KEEP_FLP") {
        let keep = std::path::PathBuf::from(keep);
        let _ = std::fs::create_dir_all(&keep);
        std::fs::copy(&path, keep.join("cancion.flp")).unwrap();
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// WAV de 32 bits flotante con máscara de canales (WAVE_FORMAT_EXTENSIBLE); un fotograma por entrada
fn multichannel_wav(path: &std::path::Path, channels: u16, mask: u32, frames: &[Vec<f32>]) {
    let data: Vec<u8> = frames.iter().flatten().flat_map(|s| s.to_le_bytes()).collect();
    let mut f = b"RIFF".to_vec();
    f.extend((4 + 8 + 40 + 8 + data.len() as u32).to_le_bytes());
    f.extend(b"WAVEfmt ");
    f.extend(40u32.to_le_bytes());
    f.extend(0xFFFEu16.to_le_bytes());
    f.extend(channels.to_le_bytes());
    f.extend(48000u32.to_le_bytes());
    f.extend((48000 * 4 * channels as u32).to_le_bytes());
    f.extend((4 * channels).to_le_bytes());
    f.extend(32u16.to_le_bytes());
    f.extend(22u16.to_le_bytes());
    f.extend(32u16.to_le_bytes());
    f.extend(mask.to_le_bytes());
    // GUID de coma flotante IEEE
    f.extend([3, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);
    f.extend(b"data");
    f.extend((data.len() as u32).to_le_bytes());
    f.extend(data);
    std::fs::write(path, f).unwrap();
}

#[test]
fn surround_files_are_mixed_down_instead_of_keeping_only_the_front_pair() {
    // 5.1: FL FR FC LFE BL BR
    let path = tmp("cinco_uno.wav");
    let k = std::f32::consts::FRAC_1_SQRT_2;
    let total = 1.0 + k + k;
    let one = |index: usize| {
        let mut f = vec![0.0; 6];
        f[index] = 1.0;
        f
    };
    let frames: Vec<Vec<f32>> = (0..6).map(one).collect();
    multichannel_wav(&path, 6, 0x3F, &frames);
    let b = load_audio(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(b.left.len(), 6);
    let at = |i: usize| (b.left[i], b.right[i]);
    let near = |a: (f32, f32), e: (f32, f32)| (a.0 - e.0).abs() < 1e-5 && (a.1 - e.1).abs() < 1e-5;
    assert!(near(at(0), (1.0 / total, 0.0)), "frontal izquierdo {:?}", at(0));
    assert!(near(at(1), (0.0, 1.0 / total)));
    assert!(near(at(2), (k / total, k / total)), "el centro va a los dos lados");
    assert!(near(at(3), (0.0, 0.0)), "el LFE se descarta");
    assert!(near(at(4), (k / total, 0.0)));
    assert!(near(at(5), (0.0, k / total)));
}

#[test]
fn flp_saves_a_new_pattern_with_notes_and_a_clip_that_uses_it() {
    let original = tiny_flp("25.2.5.5319", 80);
    let mut report = crate::flp::import(&original, &std::env::temp_dir(), None, "nuevo").unwrap();
    let channel_id = report.project.channels[0].id.clone();
    let note = report.project.patterns[0].channels[&channel_id].notes[0].clone();
    report.project.add_pattern();
    let fresh = report.project.patterns.last().unwrap().id.clone();
    {
        let pattern = report.project.patterns.last_mut().unwrap();
        pattern.name = "Estribillo".into();
        pattern.channels.get_mut(&channel_id).unwrap().notes =
            vec![NoteEvent { id: 77_001, pitch: 72, start_step: 4.0, ..note.clone() }];
    }
    let mut clip = report.project.playlist_clips[0].clone();
    clip.id = 77_002;
    clip.pattern_id = fresh;
    clip.start_step = 48.0;
    report.project.playlist_clips.push(clip);
    let path = tmp("patron_nuevo.flp");
    crate::flp::save(&report.project, &path).unwrap();
    let again = crate::flp::import(&std::fs::read(&path).unwrap(), &std::env::temp_dir(), None, "x").unwrap();
    let p = &again.project;
    assert_eq!(p.patterns.len(), 2, "{}", again.summary);
    let new = p.patterns.iter().find(|x| x.name == "Estribillo").expect("el patrón nuevo conserva su nombre");
    let notes = &new.channels.values().next().unwrap().notes;
    assert_eq!((notes.len(), notes[0].pitch, notes[0].start_step), (1, 72, 4.0));
    let original_pattern = p.patterns.iter().find(|x| x.name == "Intro").unwrap();
    assert_eq!(original_pattern.channels.values().next().unwrap().notes.len(), 1, "el patrón original no cambia");
    let clip = p.playlist_clips.iter().find(|c| c.start_step == 48.0).expect("el clip nuevo se guarda");
    assert_eq!(clip.pattern_id, new.id, "el clip apunta al patrón nuevo");
    // un patrón con pasos activos no se puede guardar sin perderlos
    let mut with_steps = report.project.clone();
    let channel = with_steps.channels[0].id.clone();
    with_steps.patterns.last_mut().unwrap().channels.get_mut(&channel).unwrap().steps[0].active = true;
    assert!(crate::flp::save(&with_steps, &tmp("pasos.flp")).is_err());
}

#[test]
fn flp_saves_a_new_sample_channel_with_notes_and_refuses_internal_instruments() {
    let dir = std::env::temp_dir().join(format!("flrs_canal_nuevo_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut report = crate::flp::import(&tiny_flp("25.2.5.5319", 80), &dir, None, "canal").unwrap();
    let mut buffer = tone(0.5, 330.0);
    buffer.name = "Voz nueva".into();
    let id = report.project.add_channel_sampler("voz_nueva".into(), Arc::new(buffer));
    {
        let channel = report.project.channels.iter_mut().find(|c| c.id == id).unwrap();
        channel.name = "Voz nueva".into();
        channel.mixer_track = 3;
    }
    let note = report.project.patterns[0].channels.values().flat_map(|d| d.notes.iter()).next().unwrap().clone();
    report.project.patterns[0].channels.get_mut(&id).unwrap().notes =
        vec![NoteEvent { id: 88_001, pitch: 65, start_step: 8.0, ..note }];
    let path = dir.join("canal.flp");
    crate::flp::save(&report.project, &path).unwrap();
    let again = crate::flp::import(&std::fs::read(&path).unwrap(), &dir, None, "x").unwrap();
    assert_eq!(again.project.channels.len(), 2, "{}", again.summary);
    let channel = again.project.channels.iter().find(|c| c.name == "Voz nueva").expect("el canal nuevo conserva su nombre");
    assert_eq!(channel.mixer_track, 3);
    assert!(matches!(channel.instrument, ChannelInstrument::Sampler(_)), "su muestra se vuelve a encontrar: {}", again.summary);
    let notes = &again.project.patterns[0].channels[&channel.id].notes;
    assert_eq!((notes.len(), notes[0].pitch, notes[0].start_step), (1, 65, 8.0));
    assert_eq!(again.project.patterns[0].channels.values().map(|d| d.notes.len()).sum::<usize>(), 2);
    assert!(dir.join("canal_muestras").join("Voz nueva.wav").exists());
    assert_eq!(u16::from_le_bytes([std::fs::read(&path).unwrap()[10], std::fs::read(&path).unwrap()[11]]), 2, "la cabecera cuenta el canal");
    // un instrumento interno no se puede representar
    let mut internal = crate::flp::import(&tiny_flp("25.2.5.5319", 80), &dir, None, "i").unwrap().project;
    internal.add_channel_synth("3xOsc Sub");
    let error = crate::flp::save(&internal, &dir.join("interno.flp")).unwrap_err();
    assert!(error.contains("solo se añaden canales de muestras"), "{error}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn flp_saves_the_first_note_of_a_pattern_that_had_none() {
    let mut report = crate::flp::import(&tiny_flp("25.2.5.5319", 80), &std::env::temp_dir(), None, "a").unwrap();
    let channel_id = report.project.channels[0].id.clone();
    let note = report.project.patterns[0].channels[&channel_id].notes[0].clone();
    report.project.add_pattern();
    report.project.patterns.last_mut().unwrap().name = "Vacío".into();
    let first = tmp("sin_notas.flp");
    crate::flp::save(&report.project, &first).unwrap();
    // el patrón vacío vuelve a importarse sin notas; ahora se le pone la primera
    let mut report = crate::flp::import(&std::fs::read(&first).unwrap(), &std::env::temp_dir(), None, "b").unwrap();
    let empty = report.project.patterns.iter_mut().find(|p| p.name == "Vacío").expect("patrón vacío");
    let channel = empty.channels.keys().next().unwrap().clone();
    empty.channels.get_mut(&channel).unwrap().notes.push(NoteEvent { id: 88_001, pitch: 70, start_step: 2.0, ..note });
    let second = tmp("con_nota.flp");
    crate::flp::save(&report.project, &second).unwrap();
    let again = crate::flp::import(&std::fs::read(&second).unwrap(), &std::env::temp_dir(), None, "c").unwrap();
    let filled = again.project.patterns.iter().find(|p| p.name == "Vacío").unwrap();
    let notes = &filled.channels.values().next().unwrap().notes;
    assert_eq!((notes.len(), notes[0].pitch, notes[0].start_step), (1, 70, 2.0), "{}", again.summary);
    let intro = again.project.patterns.iter().find(|p| p.name == "Intro").unwrap();
    assert_eq!(intro.channels.values().next().unwrap().notes.len(), 1);
}

#[test]
fn a_new_pattern_starts_empty_and_patterns_can_be_deleted_by_id() {
    let mut p = ProjectState::new_empty();
    let channel = p.channels[0].id.clone();
    let first = p.active_pattern_id.clone();
    {
        let data = p.active_pattern_mut().unwrap().channels.get_mut(&channel).unwrap();
        data.steps[0].active = true;
        data.notes.push(NoteEvent { id: 1, pitch: 60, start_step: 0.0, duration_steps: 1.0, velocity: 1.0, pan: 0.0, slide: false });
    }
    let second = p.add_pattern();
    let data = &p.patterns.iter().find(|x| x.id == second).unwrap().channels[&channel];
    assert!(data.notes.is_empty() && data.steps.iter().all(|s| !s.active), "el patrón nuevo sale vacío");
    let kept = &p.patterns.iter().find(|x| x.id == first).unwrap().channels[&channel];
    assert_eq!(kept.notes.len(), 1, "el anterior se conserva");
    let third = p.add_pattern();
    assert!(p.delete_pattern(&second));
    p.active_pattern_id = third.clone();
    let fourth = p.add_pattern();
    let names: Vec<_> = p.patterns.iter().map(|x| x.name.clone()).collect();
    let mut unique = names.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "nombres repetidos: {names:?}");
    p.clear_pattern(&first);
    assert!(p.patterns.iter().find(|x| x.id == first).unwrap().channels[&channel].notes.is_empty());
    assert!(p.delete_pattern(&fourth) && p.delete_pattern(&third));
    assert!(!p.delete_pattern(&first), "el último patrón no se borra");
}

#[test]
fn the_pattern_keeps_sounding_while_recording_with_an_empty_playlist() {
    let play = |recording: bool| {
        let mut p = ProjectState::new_trap_demo();
        p.playlist_clips.clear();
        p.loop_mode = LoopMode::Song;
        let mut core = AudioCore::new(44100.0, p);
        core.handle_command(AudioCommand::SetRecording(recording));
        core.handle_command(AudioCommand::Play);
        energy(&render(&mut core, 44100 * 3))
    };
    assert!(play(true) > 0.01, "al grabar debe sonar el patrón");
    assert!(play(false) < 1e-6, "sin grabar, la Playlist vacía sigue en silencio");
}

#[test]
fn export_can_take_only_the_chosen_inserts() {
    let mut p = ProjectState::new_trap_demo();
    route_channels_to_inserts(&mut p);
    let run = |only: u128| {
        let out = tmp(&format!("solo{only}.wav"));
        let files = crate::export::export(
            &p,
            &out,
            crate::export::Options { mode: LoopMode::Pattern, format: crate::export::Format::Wav16, sample_rate: 44100, stems: true, multichannel: false, only, resampling_quality: Default::default(), master: false, playlist_split: None, mp3_bitrate_kbps: 192, ogg_bitrate_kbps: 192, flac_compression: 5, mono: false },
        )
        .unwrap();
        let level = energy(&load_audio(&out).unwrap().left);
        let _ = std::fs::remove_file(&out);
        (files, level)
    };
    let all = run(0);
    let one = run(1 << 1);
    assert!(one.0 < all.0, "con una sola inserción salen menos archivos: {one:?} frente a {all:?}");
    assert!(one.1 > 0.0001 && one.1 < all.1, "la mezcla solo lleva esa inserción: {one:?} frente a {all:?}");
}

#[test]
fn a_playlist_track_can_be_sent_to_another_insert() {
    let level = |dest: Option<usize>| {
        let mut p = clip_project();
        let track = match &p.playlist_clips[0] {
            c => c.track_index,
        };
        p.playlist_tracks[track].mixer_track = dest;
        let mut core = AudioCore::new(44100.0, p);
        core.handle_command(AudioCommand::Play);
        render(&mut core, 8192);
        (core.peaks_l[1], core.peaks_l[3])
    };
    let (own1, own3) = level(None);
    assert!(own1 > 0.01 && own3 < 1e-6, "sin destino va a la inserción del clip: {own1} {own3}");
    let (sent1, sent3) = level(Some(3));
    assert!(sent3 > 0.01 && sent1 < 1e-6, "con destino va a la inserción 3: {sent1} {sent3}");
}

#[test]
fn new_channels_leave_the_inserts_free_and_sending_something_names_the_insert() {
    let mut p = ProjectState::new_empty();
    let id = p.add_channel_synth("3xOsc Sub");
    let idx = p.channels.iter().position(|c| c.id == id).unwrap();
    assert_eq!(p.channels[idx].mixer_track, 0, "un canal nuevo va al Maestro");
    assert!((1..8).all(|i| p.mixer_tracks[i].name == format!("Inserción {i}")), "las inserciones siguen libres");
    p.route_channel(idx, 5);
    assert_eq!(p.mixer_tracks[5].name, "3xOsc Sub");
    // una inserción con nombre propio no se renombra
    p.mixer_tracks[6].name = "Voz".into();
    p.route_channel(idx, 6);
    assert_eq!(p.mixer_tracks[6].name, "Voz");
    // lo mismo con una pista de la Playlist: la inserción toma el nombre de la pista
    p.name_free_insert(9, "Pista 2");
    assert_eq!(p.mixer_tracks[9].name, "Pista 2");
}

#[test]
fn renaming_what_you_sent_renames_its_insert_unless_the_insert_has_its_own_name() {
    let mut p = ProjectState::new_empty();
    p.name_free_insert(3, "Pista 1");
    p.follow_rename(Some(3), "Pista 1", "Guitarra");
    assert_eq!(p.mixer_tracks[3].name, "Guitarra");
    // cada letra que se escribe sigue a la anterior
    p.follow_rename(Some(3), "Guitarra", "Guitarra 2");
    assert_eq!(p.mixer_tracks[3].name, "Guitarra 2");
    // una inserción con otro nombre no se toca, ni el Maestro, ni un nombre vacío
    p.mixer_tracks[4].name = "Voz".into();
    p.follow_rename(Some(4), "Pista 2", "Otra");
    assert_eq!(p.mixer_tracks[4].name, "Voz");
    p.follow_rename(Some(0), "Maestro", "Nada");
    // borrar todo el nombre y escribir otro: sin dejar letras sueltas y sin perder el enlace
    for (old, new) in [("Guitarra 2", "Guitarra "), ("Guitarra ", "G"), ("G", ""), ("", "B"), ("B", "Bajo")] {
        p.follow_rename(Some(3), old, new);
        if new.is_empty() {
            assert_eq!(p.mixer_tracks[3].name, "Inserción 3", "vacío: vuelve al nombre de fábrica");
        }
    }
    assert_eq!(p.mixer_tracks[3].name, "Bajo");
}

/// El foco real de X11 (ver `crate::focus`) solo se había comprobado por tipos: aquí se ejecuta
/// de verdad sobre un Xvfb propio, escribiendo `_NET_ACTIVE_WINDOW` en la raíz a mano (no hace
/// falta un gestor de ventanas real para eso, cualquier cliente puede poner esa propiedad).
#[cfg(target_os = "linux")]
#[test]
fn real_x11_foreground_tells_our_pid_from_not_ours_from_unknown() {
    own_process!(&[]);
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, PropMode};
    use x11rb::wrapper::ConnectionExt as _;

    // Sin que nadie haya puesto la propiedad en la raíz todavía: no hay base para decir nada.
    assert_eq!(crate::focus::foreground(), crate::focus::Foreground::Unknown);

    let (_window_conn, window, _delete) =
        crate::clap_gui::create_window("prueba de foco", 200, 150).expect("crear ventana de prueba");
    let (write_conn, screen) = x11rb::connect(None).expect("conectar a Xvfb");
    let root = write_conn.setup().roots[screen].root;
    let active_window = write_conn
        .intern_atom(false, b"_NET_ACTIVE_WINDOW")
        .unwrap()
        .reply()
        .unwrap()
        .atom;

    write_conn
        .change_property32(PropMode::REPLACE, root, active_window, AtomEnum::WINDOW, &[window])
        .unwrap();
    write_conn.sync().unwrap();
    assert_eq!(
        crate::focus::foreground(),
        crate::focus::Foreground::Pid(std::process::id()),
        "la ventana activa es nuestra y publica _NET_WM_PID (ver clap_gui::create_window)"
    );

    write_conn
        .change_property32(PropMode::REPLACE, root, active_window, AtomEnum::WINDOW, &[0])
        .unwrap();
    write_conn.sync().unwrap();
    assert_eq!(
        crate::focus::foreground(),
        crate::focus::Foreground::NotOurs,
        "0 (\"None\") es la señal EWMH de que ninguna ventana X11 tiene el foco"
    );
}

/// Comprueba la secuencia de `Rack` de la que depende recuperar el audio tras «cierre automático»
/// (ver `main.rs::restart_audio`) con un editor de plugin remoto abierto: `AudioEngineHandle::stop()`
/// mata al hijo (soltar su lado de audio es EOF para él → `exit(0)`, ver `src/remote.rs`) justo
/// cuando su editor sigue "abierto" aquí. No ejercita `update()` ni la puerta
/// `!audio_released_for_focus` que evita que el `tick()` de cada fotograma note ese control muerto
/// antes de tiempo y suelte un "se cerró inesperadamente" falso (eso haría falta una pasada real
/// de la app, ver `handle_auto_close`); esto solo fija que, una vez a salvo de esa puerta, el resto
/// de la secuencia es sólida: el estado capturado antes de matar al hijo sigue intacto después (no
/// lo pisa un segundo intento de captura contra un control muerto), y reiniciar y reabrir el mismo
/// editor no deja ni bloqueos ni avisos de por medio.
#[cfg(unix)]
#[test]
fn surviving_a_dead_remote_editor_keeps_its_state_and_reopens_without_a_false_notice() {
    own_process!(&["Nekobi.clap"]);
    // SAFETY: el test se ejecuta solo en su propio proceso (own_process!) y nadie más lee esto a la vez
    unsafe { std::env::set_var("RUSTBEAT_ISOLATE", "1") };
    let info = crate::clap_host::scan().into_iter().find(|p| p.name.contains("Nekobi")).expect("falta Nekobi");
    let plugin = crate::clap_host::new_instrument(&info, 44100.0).unwrap();
    let mut p = ProjectState::new_empty();
    let id = p.add_channel_clap(plugin.clone());
    let state_of = |p: &ProjectState| match &p.channels.iter().find(|c| c.id == id).unwrap().instrument {
        ChannelInstrument::Clap(plugin) => plugin.state.clone(),
        _ => unreachable!(),
    };
    let mut rack = crate::clap_host::Rack::default();
    // El lado de audio (`list`, lo que `AudioCore` tendría metido en el hilo de audio real) hay
    // que mantenerlo vivo hasta soltarlo a propósito: si se suelta antes, el hijo ya lo nota como
    // un EOF en su lado de audio y sale solo (ver `src/remote.rs`), y entonces lo que falla es
    // `open_window` de más abajo, no lo que este test quiere comprobar.
    let (list, errors) = rack.missing_instruments(&p.channels, 44100.0);
    assert!(errors.is_empty(), "{errors:?}");
    let target = crate::clap_host::Target::Instrument(id.clone(), plugin.id.clone());
    rack.open_window(target.clone(), "prueba").unwrap();
    assert_eq!(rack.window_open(), Some(&target), "el editor debe quedar abierto");

    rack.capture_states(&mut p);
    let state_before = state_of(&p);
    assert!(state_before.as_ref().is_some_and(|s| !s.is_empty()), "{state_before:?}");

    // Simula lo que `audio.stop()` provoca de verdad: soltar el lado de audio mata al hijo entero
    // (EOF → `exit(0)`, ver `src/remote.rs`), control incluido. Da tiempo a que el hijo lo note.
    let since_killed = std::time::Instant::now();
    drop(list);
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(rack.window_open(), Some(&target), "soltar el audio no cierra la ventana por sí solo");

    // `restart_audio` vuelve a capturar antes de `reset()`: contra un control ya muerto no debe
    // perder lo que ya se había capturado mientras vivía.
    rack.capture_states(&mut p);
    assert_eq!(state_of(&p), state_before, "no debe perderse el estado capturado al morir el hijo");

    // Reiniciar y reabrir el mismo editor, como hace `restart_audio` al recuperar el foco.
    rack.reset();
    let (list2, errors2) = rack.missing_instruments(&p.channels, 44100.0);
    assert!(errors2.is_empty(), "{errors2:?}"); // también delataría un "plugin bloqueado" de sobra
    rack.open_window(target.clone(), "prueba").unwrap();
    assert_eq!(rack.window_open(), Some(&target), "el editor debe poder reabrirse");
    assert!(!rack.tick(&mut p), "no hay cambio de parámetros que reportar");
    assert!(rack.window_open().is_some(), "un tick tras reabrir no debe volver a cerrarla");
    assert!(rack.take_notices().is_empty(), "nada de esto debe soltar un aviso de \"se cerró\"");
    assert!(
        since_killed.elapsed() < std::time::Duration::from_secs(8),
        "toda la secuencia debe ir muy por debajo del plazo de control de 8 s"
    );
    drop(list2);

    unsafe { std::env::remove_var("RUSTBEAT_ISOLATE") };
}

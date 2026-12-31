use crate::audio::{AudioCommand, AudioCore};
use crate::input::{MidiMessage, parse_message};
use crate::model::ProjectState;

fn send(core: &mut AudioCore, bytes: &[u8]) {
    core.handle_command(AudioCommand::MidiInput(parse_message(bytes).unwrap()));
}
fn render(core: &mut AudioCore, frames: usize) -> f32 {
    let mut l = vec![0.0; frames];
    let mut r = l.clone();
    core.render_block(&mut l, &mut r);
    (l.iter().map(|v| v * v).sum::<f32>() / frames as f32).sqrt()
}
fn synth() -> (AudioCore, String) {
    let mut p = ProjectState::new_empty();
    p.metronome_enabled = false;
    let id = p.add_channel_synth("3xOsc Sub");
    p.selected_channel_id = id.clone();
    (AudioCore::new(44100.0, p), id)
}

#[test]
fn midi_parser_validates_lengths_channels_and_data() {
    assert_eq!(
        parse_message(&[0xc5, 17]),
        Some(MidiMessage {
            status: 0xc5,
            data1: 17,
            data2: 0
        })
    );
    for invalid in [
        &[][..],
        &[0x90],
        &[0x90, 60],
        &[0x90, 128, 64],
        &[0x90, 60, 255],
        &[0xf8],
        &[60, 100],
    ] {
        assert_eq!(parse_message(invalid), None, "{invalid:?}");
    }
}

#[test]
fn sustain_holds_released_notes_and_releases_when_pedal_lifts() {
    let (mut core, _) = synth();
    send(&mut core, &[0x90, 60, 100]);
    assert!(render(&mut core, 4096) > 0.01);
    send(&mut core, &[0xb0, 64, 127]);
    send(&mut core, &[0x80, 60, 0]);
    assert!(
        render(&mut core, 44100) > 0.01,
        "el pedal debe mantener la nota"
    );
    send(&mut core, &[0xb0, 64, 0]);
    render(&mut core, 44100);
    assert!(
        render(&mut core, 4096) < 1e-6,
        "soltar el pedal debe terminar la nota"
    );
}

#[test]
fn pedal_controls_note_off_can_be_turned_off_so_the_pedal_cc_is_not_intercepted() {
    use crate::audio_settings::LiveMidiBehavior;
    let (mut core, _) = synth();
    core.handle_command(AudioCommand::SetMidiBehavior(LiveMidiBehavior {
        pedal_controls_note_off: false,
        ..Default::default()
    }));
    send(&mut core, &[0x90, 60, 100]);
    assert!(render(&mut core, 4096) > 0.01);
    send(&mut core, &[0xb0, 64, 127]);
    send(&mut core, &[0x80, 60, 0]);
    render(&mut core, 44100);
    assert!(
        render(&mut core, 4096) < 1e-6,
        "con la opción desactivada, soltar la nota la corta aunque el pedal siga pisado"
    );
}

#[test]
fn turning_off_pedal_controls_note_off_releases_notes_already_deferred_by_a_held_pedal() {
    use crate::audio_settings::LiveMidiBehavior;
    let (mut core, _) = synth();
    send(&mut core, &[0xb0, 64, 127]); // pedal pisado (ajuste activo por defecto)
    send(&mut core, &[0x90, 60, 100]);
    send(&mut core, &[0x80, 60, 0]); // soltar la tecla: queda diferida porque el pedal sigue pisado
    assert!(render(&mut core, 4096) > 0.01, "debe seguir sonando mientras el pedal está pisado");
    core.handle_command(AudioCommand::SetMidiBehavior(LiveMidiBehavior {
        pedal_controls_note_off: false,
        ..Default::default()
    }));
    render(&mut core, 44100);
    assert!(
        render(&mut core, 4096) < 1e-6,
        "apagar el ajuste con el pedal pisado no debe dejar la nota sonando para siempre"
    );
}

#[test]
fn omni_preview_channel_plays_each_rack_channel_by_note_index_instead_of_the_selected_one() {
    use crate::audio_settings::LiveMidiBehavior;
    let (mut core, _first) = synth();
    let second = core.project.add_channel_synth("3xOsc Sub");
    // La seleccionada (B) está a volumen 0: si algo suena es porque de verdad sonó la otra (A),
    // no la seleccionada, sin tener que mirar los índices internos del motor de audio. `muted` no
    // sirve aquí: solo afecta a la reproducción del patrón, no a la previsualización en vivo.
    core.project.channels.iter_mut().find(|c| c.id == second).unwrap().volume = 0.0;
    core.project.selected_channel_id = second.clone();
    core.handle_command(AudioCommand::SetMidiBehavior(LiveMidiBehavior {
        omni_preview_channel: 2, // canal humano 2 = canal MIDI crudo 1
        ..Default::default()
    }));
    // Canal crudo 0 (no es el de Omni Preview): sigue tocando la seleccionada (B, silenciada).
    send(&mut core, &[0x90, 60, 100]);
    assert!(
        render(&mut core, 4096) < 1e-6,
        "fuera del canal de Omni Preview, debe seguir sonando (o no) el canal seleccionado"
    );
    // Canal crudo 1 (el de Omni Preview), Do4 = nota 60 = índice 0 = canal A (sin silenciar).
    send(&mut core, &[0x91, 60, 100]);
    assert!(
        render(&mut core, 4096) > 0.01,
        "en el canal de Omni Preview, la nota debe tocar el canal del Rack de su mismo índice"
    );
    // Un canal con un índice no nulo: la tecla solo elige QUÉ canal suena, no a qué tono — si no,
    // cada pad sonaría transportado según su índice en vez de en su tono natural (Do4).
    let third = core.project.add_channel_synth("3xOsc Sub");
    let index = core.project.channels.len() - 1;
    let key = 60 + index as i32;
    send(&mut core, &[0x91, key as u8, 100]);
    let voice = core
        .synth_voices
        .iter()
        .find(|v| v.channel_id == third)
        .expect("la tecla de su índice debe disparar el nuevo canal del Rack");
    assert_eq!(
        voice.source_note, 60,
        "Omni Preview no debe transportar el tono según la tecla pulsada"
    );
    // Soltar esa misma tecla física debe soltar la voz, aunque suene en un tono distinto (60) del
    // de la tecla (`release_midi_key` debe usar el tono guardado en la ruta, no la tecla).
    send(&mut core, &[0x81, key as u8, 0]);
    render(&mut core, 4096 * 20);
    assert!(
        !core.synth_voices.iter().any(|v| v.channel_id == third),
        "soltar la tecla debe liberar y acabar extinguiendo la voz del canal que disparó"
    );
}

#[test]
fn generator_mute_channel_toggles_the_channel_at_note_index_from_c4() {
    use crate::audio_settings::LiveMidiBehavior;
    let (mut core, _) = synth();
    core.handle_command(AudioCommand::SetMidiBehavior(LiveMidiBehavior {
        generator_mute_channel: 10, // canal humano 10 = canal MIDI crudo 9
        ..Default::default()
    }));
    assert!(!core.project.channels[0].muted);
    send(&mut core, &[0x99, 60, 100]); // Do4 = nota 60 = canal 0 del Rack
    assert!(core.project.channels[0].muted, "la nota debe silenciar el canal");
    send(&mut core, &[0x89, 60, 0]);
    assert!(
        core.project.channels[0].muted,
        "sin «Toggle on Release», soltar la nota no debe revertirlo"
    );
    send(&mut core, &[0x99, 60, 100]);
    assert!(!core.project.channels[0].muted, "una segunda pulsación lo revierte");

    core.handle_command(AudioCommand::SetMidiBehavior(LiveMidiBehavior {
        generator_mute_channel: 10,
        toggle_on_release: true,
        ..Default::default()
    }));
    send(&mut core, &[0x99, 60, 100]);
    assert!(core.project.channels[0].muted);
    send(&mut core, &[0x89, 60, 0]);
    assert!(
        !core.project.channels[0].muted,
        "con «Toggle on Release», soltar la nota revierte el silenciado"
    );
}

#[test]
fn marker_jump_channel_seeks_to_the_marker_at_note_index_from_c4() {
    use crate::audio_settings::LiveMidiBehavior;
    let (mut core, _) = synth();
    core.project.markers.push((0.0, "A".into()));
    core.project.markers.push((32.0, "B".into()));
    core.handle_command(AudioCommand::SetMidiBehavior(LiveMidiBehavior {
        marker_jump_channel: 10, // canal humano 10 = canal MIDI crudo 9
        ..Default::default()
    }));
    core.playhead_step = 999.0;
    send(&mut core, &[0x99, 61, 100]); // Do#4 = nota 61 = segundo marcador ("B")
    assert_eq!(core.playhead_step, 32.0);
    send(&mut core, &[0x99, 60, 100]); // Do4 = nota 60 = primer marcador ("A")
    assert_eq!(core.playhead_step, 0.0);
    send(&mut core, &[0x99, 70, 100]); // sin marcador en ese índice: no hace nada
    assert_eq!(core.playhead_step, 0.0);
}

#[test]
fn releasing_a_note_targets_its_original_channel_after_selection_changes() {
    let (mut core, first) = synth();
    send(&mut core, &[0x90, 60, 100]);
    let second = core.project.add_channel_synth("3xOsc Sub");
    core.project.selected_channel_id = second.clone();
    send(&mut core, &[0x91, 60, 100]);
    send(&mut core, &[0x80, 60, 0]);
    render(&mut core, 44100);
    assert!(!core.synth_voices.iter().any(|v| v.channel_id == first));
    assert!(core.synth_voices.iter().any(|v| v.channel_id == second));
    send(&mut core, &[0x81, 60, 0]);
    render(&mut core, 44100);
    assert!(core.synth_voices.is_empty());
}

#[test]
fn master_transposition_does_not_leave_live_notes_hanging() {
    let (mut core, _) = synth();
    core.project.master_pitch = 12.0;
    send(&mut core, &[0x90, 60, 100]);
    assert_eq!(core.synth_voices[0].note, 72);
    core.project.master_pitch = -12.0;
    send(&mut core, &[0x80, 60, 0]);
    render(&mut core, 44100);
    assert!(core.synth_voices.is_empty());
}

#[test]
fn pitch_bend_is_centered_and_retained_for_new_notes() {
    let (mut core, _) = synth();
    send(&mut core, &[0xe0, 127, 127]);
    send(&mut core, &[0x90, 60, 100]);
    assert_eq!(core.synth_voices[0].midi_bend, 2.0);
    send(&mut core, &[0xe0, 0, 0]);
    assert_eq!(core.synth_voices[0].midi_bend, -2.0);
    send(&mut core, &[0xe0, 0, 64]);
    assert_eq!(core.synth_voices[0].midi_bend, 0.0);
}

#[test]
fn stop_clears_sustain_and_releases_audio() {
    let (mut core, _) = synth();
    send(&mut core, &[0x90, 60, 100]);
    send(&mut core, &[0xb0, 64, 127]);
    send(&mut core, &[0x80, 60, 0]);
    core.handle_command(AudioCommand::Stop);
    render(&mut core, 44100);
    assert!(render(&mut core, 4096) < 1e-6);
    send(&mut core, &[0x90, 60, 100]);
    send(&mut core, &[0x80, 60, 0]);
    render(&mut core, 44100);
    assert!(
        core.synth_voices.is_empty(),
        "el pedal no debe seguir activo tras detener"
    );
}

#[test]
fn multitrack_recording_keeps_physical_inputs_separate_and_in_sync() {
    use crate::input::{RecordingRoute, split_recording};
    let interleaved = [1.0, 10.0, 100.0, 1000.0, 2.0, 20.0, 200.0, 2000.0];
    let routes = [
        RecordingRoute {
            mixer_track: 7,
            left: 0,
            right: None,
        },
        RecordingRoute {
            mixer_track: 2,
            left: 2,
            right: Some(3),
        },
    ];
    let tracks = split_recording(&interleaved, 4, 48000, "Toma", &routes).unwrap();
    assert_eq!(tracks[0].0, 7);
    assert_eq!(tracks[1].0, 2);
    assert_eq!(tracks[0].1.left, vec![1.0, 2.0]);
    assert_eq!(tracks[0].1.right, vec![1.0, 2.0]);
    assert_eq!(tracks[1].1.left, vec![100.0, 200.0]);
    assert_eq!(tracks[1].1.right, vec![1000.0, 2000.0]);
    assert_eq!(tracks[0].1.sample_rate, 48000);
    assert!(split_recording(&interleaved, 3, 48000, "Toma", &routes).is_err());
    assert!(split_recording(&interleaved, 0, 48000, "Toma", &routes).is_err());
}

#[test]
fn recording_offset_in_milliseconds_respects_tempo_automation() {
    use crate::model::{AutoTarget, ClipKind};
    let mut p = ProjectState::new_empty();
    p.bpm = 120.0;
    assert!((p.shift_step_seconds(16.0, -0.5) - 12.0).abs() < 0.001);
    p.add_automation_clip(AutoTarget::Tempo, 0.0);
    if let ClipKind::Automation { points, .. } = &mut p.playlist_clips.last_mut().unwrap().kind {
        *points = vec![(0.0, 0.2), (32.0, 0.8)];
    }
    let advanced = p.shift_step_seconds(8.0, 0.5);
    assert!(advanced > 8.0);
    assert!((p.shift_step_seconds(advanced, -0.5) - 8.0).abs() < 0.005);
}

#[test]
fn a_linked_channel_fader_changes_a_sustained_voice_without_retriggering() {
    use crate::model::AutoTarget;
    let (mut core, id) = synth();
    core.project.bind_midi(0, 7, AutoTarget::ChannelVolume(id));
    send(&mut core, &[0x90, 60, 100]);
    assert!(render(&mut core, 4096) > 0.01);
    send(&mut core, &[0xb0, 7, 0]);
    assert!(render(&mut core, 512) < 1e-6);
    assert_eq!(core.synth_voices.len(), 1);
    send(&mut core, &[0xb0, 7, 127]);
    assert!(render(&mut core, 4096) > 0.01);
}

#[test]
fn input_monitoring_uses_selected_physical_channels_and_the_insert_effects() {
    use crate::model::{EffectType, MixerEffect};
    use crate::monitor::{InputFrame, bridge};
    let p = ProjectState::new_empty();
    let mut p = p;
    p.metronome_enabled = false;
    p.mixer_tracks[4].input_monitor = true;
    p.mixer_tracks[4].record_input = Some(1);
    p.mixer_tracks[4].record_stereo = true;
    let run = |project: ProjectState| {
        let (feed, reader) = bridge();
        let mut frame = InputFrame {
            samples: [0.0; 64],
            channels: 3,
            sample_rate: 44100,
        };
        frame.samples[1] = 0.1;
        frame.samples[2] = -0.2;
        for _ in 0..1024 {
            feed.send(frame);
        }
        let mut core = AudioCore::new(44100.0, project);
        core.handle_command(AudioCommand::SetMonitor(Some(Box::new(reader))));
        // El monitorizado en directo solo suena durante una toma real.
        core.handle_command(AudioCommand::SetRecording(true));
        core.handle_command(AudioCommand::MarkRecording(1));
        let mut l = vec![0.0; 512];
        let mut r = l.clone();
        core.render_block(&mut l, &mut r);
        assert!(l.iter().all(|v| *v > 0.0));
        assert!(r.iter().all(|v| *v < 0.0));
        core.handle_command(AudioCommand::SetMonitor(None));
        render(&mut core, 4096);
        assert!(render(&mut core, 512) < 1e-6);
        l
    };
    let dry = run(p.clone());
    let mut fx = MixerEffect::new(770, EffectType::Overdrive);
    fx.p1 = 0.95;
    p.mixer_tracks[4].effects.push(fx);
    let wet = run(p);
    assert!(dry.iter().zip(wet).any(|(a, b)| (a - b).abs() > 0.01));
}

/// `recording_marker` se consume tras la primera marca de alineación de la toma (ver el callback
/// real de cpal en `start_stream`): la puerta de la monitorización en directo no puede depender de
/// él o se queda muda a partir del segundo bloque, aunque la grabación siga en marcha.
#[test]
fn input_monitoring_keeps_sounding_after_the_recording_marker_is_consumed() {
    use crate::monitor::{InputFrame, bridge};
    let mut p = ProjectState::new_empty();
    p.metronome_enabled = false;
    p.mixer_tracks[4].input_monitor = true;
    p.mixer_tracks[4].record_input = Some(1);
    p.mixer_tracks[4].record_stereo = true;
    let (feed, reader) = bridge();
    let mut frame = InputFrame { samples: [0.0; 64], channels: 3, sample_rate: 44100 };
    frame.samples[1] = 0.1;
    frame.samples[2] = -0.2;
    for _ in 0..4096 {
        feed.send(frame);
    }
    let mut core = AudioCore::new(44100.0, p);
    core.handle_command(AudioCommand::SetMonitor(Some(Box::new(reader))));
    core.handle_command(AudioCommand::SetRecording(true));
    core.handle_command(AudioCommand::MarkRecording(1));
    let mut l = vec![0.0; 512];
    let mut r = l.clone();
    core.render_block(&mut l, &mut r);
    assert!(l.iter().all(|v| *v > 0.0), "primer bloque: debería sonar");
    // El callback real de cpal consume `recording_marker` tras la primera marca de alineación;
    // lo simulamos aquí para no depender de ese callback.
    core.recording_marker = None;
    // Como un dispositivo real, la entrada sigue entregando bloques mientras pasa el tiempo
    // (si no, `prepare()` ya habría recortado la cola al margen sano en el primer bloque).
    for _ in 0..4096 {
        feed.send(frame);
    }
    core.render_block(&mut l, &mut r);
    assert!(l.iter().all(|v| *v > 0.0), "segundo bloque: no debería quedarse muda");
}

/// Solo se ejecuta con el dispositivo virtual configurado por scripts/test-virtual-audio.sh.
#[test]
#[ignore]
fn virtual_input_stream_monitors_without_recording_or_opening_a_second_device() {
    assert_eq!(std::env::var("FLRS_VIRTUAL_INPUT").as_deref(), Ok("1"));
    let (feed, reader) = crate::monitor::bridge();
    let input = crate::input::Recorder::start_with_monitor(Some(feed), false).unwrap();
    let mut p = ProjectState::new_empty();
    p.metronome_enabled = false;
    p.mixer_tracks[1].input_monitor = true;
    p.mixer_tracks[1].record_input = Some(0);
    let mut core = AudioCore::new(44100.0, p);
    core.handle_command(AudioCommand::SetMonitor(Some(Box::new(reader))));
    let mut l = [0.0; 512];
    let mut r = l;
    let mut total = 0.0;
    let mut count = 0;
    let period = std::time::Duration::from_secs_f64(512.0 / 44100.0);
    let mut deadline = std::time::Instant::now();
    for _ in 0..150 {
        core.render_block(&mut l, &mut r);
        total += l.iter().map(|x| x * x).sum::<f32>();
        count += l.len();
        deadline += period;
        std::thread::sleep(deadline.saturating_duration_since(std::time::Instant::now()));
    }
    let rms = (total / count as f32).sqrt();
    println!("Monitor virtual RMS: {rms}");
    assert!(rms > 0.02);
    assert!(
        input.finish("Solo_monitor".into()).is_err(),
        "Escuchar no debe acumular una toma"
    );
    core.handle_command(AudioCommand::SetMonitor(None));
    assert!(render(&mut core, 512) < 1e-6);
}

/// Solo se ejecuta con el dispositivo virtual configurado por scripts/test-virtual-audio.sh.
/// Comprueba el problema 1 (src/input.rs ignoraba `buffer_frames` en la entrada) contra un
/// dispositivo real, no solo con las condiciones sintéticas de `audio_settings::tests`.
#[test]
#[ignore]
fn virtual_input_stream_honors_the_configured_buffer_size() {
    assert_eq!(std::env::var("FLRS_VIRTUAL_INPUT").as_deref(), Ok("1"));
    let mut settings = crate::audio_settings::Settings::load();
    settings.buffer_frames = Some(128);
    settings.save().unwrap();
    let (feed, _reader) = crate::monitor::bridge();
    let input = crate::input::Recorder::start_with_monitor(Some(feed.clone()), false).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    println!("aviso de búfer no admitido: {:?}", input.buffer_warning);
    println!("último bloque de entrada real: {}", feed.last_input_block());
    assert!(
        input.buffer_warning.is_none(),
        "el dispositivo virtual debería admitir 128 muestras"
    );
    // No se compara el bloque real con 128: el "monitor" de un sink nulo de PulseAudio/PipeWire
    // no garantiza el período exacto pedido (es un servidor de audio por software, no el hardware).
    // Lo que importa aquí es que `start_with_monitor` haya aplicado `Fixed(128)` sin fallar (si no
    // lo hubiera admitido, `buffer_warning` no sería `None`) y que `note_input_block` refleje el
    // tamaño que de verdad entrega el dispositivo, sea cual sea.
    assert!(feed.last_input_block() > 0);
}

#[test]
fn native_filter_midi_and_fine_master_tuning_update_the_playing_instrument() {
    use crate::model::{AutoTarget, ChannelInstrument};
    use crate::native_params::Parameter;
    let (mut core, id) = synth();
    core.project.bind_midi(
        0,
        74,
        AutoTarget::NativeParam {
            channel_id: id.clone(),
            parameter: Parameter::SynthCutoff,
        },
    );
    send(&mut core, &[0x90, 60, 100]);
    render(&mut core, 512);
    send(&mut core, &[0xb0, 74, 127]);
    core.project.master_pitch = 0.25;
    render(&mut core, 64);
    assert_eq!(core.synth_voices.len(), 1);
    assert_eq!(core.synth_voices[0].params.filter_cutoff, 16000.0);
    assert_eq!(
        core.synth_voices[0].note as f32 + core.synth_voices[0].master_fine,
        60.25
    );
    let ChannelInstrument::Synth(params) = &core
        .project
        .channels
        .iter()
        .find(|c| c.id == id)
        .unwrap()
        .instrument
    else {
        panic!()
    };
    assert_eq!(params.filter_cutoff, 16000.0);
}

#[test]
fn equalizer_bands_and_send_levels_can_be_automated_and_linked() {
    use crate::eq::EqParameter;
    use crate::model::{AutoTarget, EffectType, MixerEffect};
    let mut p = ProjectState::new_empty();
    p.mixer_tracks[1]
        .effects
        .push(MixerEffect::new(880, EffectType::ParamEq));
    let target = AutoTarget::EqBand {
        track: 1,
        fx_id: 880,
        band: 3,
        parameter: EqParameter::Gain,
    };
    p.bind_midi(3, 10, target.clone());
    p.apply_midi_cc(3, 10, 127);
    assert_eq!(p.mixer_tracks[1].effects[0].bands[3].gain_db, 18.0);
    p.add_automation_clip(target, 0.0);
    p.mixer_tracks[7].sends.push((1, 0.5));
    p.automation_write(&AutoTarget::SendLevel { from: 7, to: 1 }, 0.25);
    assert_eq!(p.mixer_tracks[7].sends[0].1, 0.25);
    let copy: ProjectState = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(copy.midi_bindings, p.midi_bindings);
}

#[test]
#[ignore]
#[cfg(unix)]
fn virtual_midi_link_reaches_the_audio_engine_and_controller_event_queue() {
    use crate::model::AutoTarget;
    use midir::os::unix::VirtualOutput;
    let mut output = midir::MidiOutput::new("FLRS isolated MIDI test")
        .unwrap()
        .create_virtual("FLRS test source")
        .unwrap();
    let (tx, rx) = crossbeam_channel::unbounded();
    let hub = crate::input::MidiHub::new(tx);
    let expected = crate::input::MidiMessage {
        status: 0xbd,
        data1: 119,
        data2: 101,
    };
    output
        .send(&[expected.status, expected.data1, expected.data2])
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let mut received = false;
    while std::time::Instant::now() < deadline {
        if hub
            .controls
            .recv_timeout(std::time::Duration::from_millis(100))
            == Ok(expected)
        {
            received = true;
            break;
        }
    }
    assert!(received, "el evento MIDI debe llegar a la interfaz");
    let mut p = ProjectState::new_empty();
    p.bind_midi(13, 119, AutoTarget::MasterVolume);
    let mut core = AudioCore::new(44100.0, p);
    let message = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
    core.handle_command(message);
    assert!((core.project.master_volume - 101.0 / 127.0 * 1.25).abs() < 1e-6);
}

#[test]
#[ignore]
fn virtual_app_monitor_record_transition_preserves_takes_and_releases_the_input() {
    assert_eq!(std::env::var("FLRS_VIRTUAL_INPUT").as_deref(), Ok("1"));
    let settings = crate::audio_settings::Settings::load();
    assert_eq!(
        settings.input_device.as_deref(),
        Some("FLRS virtual capture test")
    );
    assert_eq!(
        settings.output_device.as_deref(),
        Some("FLRS virtual playback test")
    );
    assert!(settings.recording_directory.is_some());
    let mut app = crate::FlRustStudioApp::start_session();
    let mut p = ProjectState::new_empty();
    p.metronome_enabled = false;
    p.mixer_tracks[1].input_monitor = true;
    p.mixer_tracks[1].record_input = Some(0);
    app.replace_project(p, None);
    app.sync_audio();
    app.sync_monitor();
    assert!(app.monitor_input.is_some());
    assert!(app.recorder.is_none());
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert!(
        app.audio.telemetry.peak(1).0 <= 0.01,
        "armado pero sin grabar: el monitorizado no debe sonar, solo medir nivel"
    );
    app.start_audio_take();
    assert!(app.monitor_input.is_none());
    assert!(app.recorder.is_some());
    std::thread::sleep(std::time::Duration::from_millis(450));
    let take = app.recorder.as_ref().unwrap();
    assert!(
        take.recorder.as_ref().unwrap().first_capture_time().is_some(),
        "el controlador debe comunicar el instante de captura"
    );
    let marker = *app.audio.telemetry.recording_marker.lock();
    assert!(
        marker.is_some_and(|m| Some(m.token) == take.alignment_token),
        "la salida debe marcar el inicio de esta toma"
    );
    assert!(
        app.audio.telemetry.peak(1).0 > 0.01,
        "grabando de verdad: el monitorizado sí debe oírse en el inserto"
    );
    app.finish_audio_take();
    assert!(app.recorder.is_none());
    assert_eq!(app.project.samples.len(), 1);
    let sample = app.project.samples.values().next().unwrap();
    assert!(sample.left.len() > sample.sample_rate as usize / 4);
    assert!(sample.left.iter().any(|v| v.abs() > 0.02));
    assert_eq!(
        std::fs::read_dir(settings.recording_directory.unwrap())
            .unwrap()
            .count(),
        1
    );
    app.sync_monitor();
    assert!(app.monitor_input.is_some());
    app.project.mixer_tracks[1].input_monitor = false;
    app.sync_monitor();
    assert!(app.monitor_input.is_none());
    assert!(app.monitor_feed.is_none());
}

fn voice_bend(core: &AudioCore, note: i32) -> f32 {
    core.synth_voices.iter().find(|v| v.source_note == note).unwrap().midi_bend
}
fn rpn(core: &mut AudioCore, channel: u8, number: u8, msb: u8, lsb: u8) {
    let status = 0xb0 | channel;
    send(core, &[status, 101, 0]);
    send(core, &[status, 100, number]);
    send(core, &[status, 6, msb]);
    send(core, &[status, 38, lsb]);
}

#[test]
fn rpn_sets_the_pitch_bend_range_in_semitones_and_cents() {
    let (mut core, _) = synth();
    rpn(&mut core, 0, 0, 12, 50);
    send(&mut core, &[0x90, 60, 100]);
    send(&mut core, &[0xe0, 127, 127]);
    assert!((voice_bend(&core, 60) - 12.5).abs() < 1e-4);
    send(&mut core, &[0xe0, 0, 0]);
    assert!((voice_bend(&core, 60) + 12.5).abs() < 1e-4);
}

#[test]
fn mpe_bends_each_note_on_its_own_channel_and_the_manager_bends_all() {
    let (mut core, _) = synth();
    rpn(&mut core, 0, 6, 3, 0); // zona inferior con 3 canales miembro
    send(&mut core, &[0x91, 60, 100]);
    send(&mut core, &[0x92, 64, 100]);
    send(&mut core, &[0xe1, 127, 127]); // el miembro 2 sube su nota al máximo (±48)
    assert!((voice_bend(&core, 60) - 48.0).abs() < 1e-3);
    assert_eq!(voice_bend(&core, 64), 0.0, "la otra nota no se mueve");
    send(&mut core, &[0xe0, 127, 127]); // el maestro (±2) suma a todas
    assert!((voice_bend(&core, 60) - 50.0).abs() < 1e-3);
    assert!((voice_bend(&core, 64) - 2.0).abs() < 1e-3);
    // un canal fuera de la zona sigue siendo normal: su bend mueve todo su instrumento
    send(&mut core, &[0xe5, 0, 0]);
    // apagar la zona devuelve el rango normal
    rpn(&mut core, 0, 6, 0, 0);
    send(&mut core, &[0x93, 67, 100]);
    send(&mut core, &[0xe3, 127, 127]);
    assert!((voice_bend(&core, 67) - 2.0).abs() < 1e-3);
}

#[test]
fn mpe_sustain_on_the_manager_holds_member_notes() {
    let (mut core, _) = synth();
    rpn(&mut core, 0, 6, 2, 0);
    send(&mut core, &[0x91, 60, 100]);
    assert!(render(&mut core, 4096) > 0.01);
    send(&mut core, &[0xb0, 64, 127]);
    send(&mut core, &[0x81, 60, 0]);
    assert!(render(&mut core, 44100) > 0.01, "el pedal del maestro mantiene la nota del miembro");
    send(&mut core, &[0xb0, 64, 0]);
    render(&mut core, 44100);
    assert!(render(&mut core, 4096) < 1e-6);
}

#[test]
fn a_track_can_go_straight_to_a_device_pair_and_export_still_mixes_it_into_the_master() {
    let make = || {
        let mut p = ProjectState::new_empty();
        p.metronome_enabled = false;
        let id = p.add_channel_synth("3xOsc Sub");
        p.selected_channel_id = id.clone();
        p.channels.iter_mut().find(|c| c.id == id).unwrap().mixer_track = 3;
        p.mixer_tracks[3].output_pair = Some(2);
        AudioCore::new(44100.0, p)
    };
    let energy = |v: &[f32]| (v.iter().map(|s| s * s).sum::<f32>() / v.len() as f32).sqrt();
    // tocando por el dispositivo: el sonido sale por el par 5-6 y no por el Maestro
    let mut live = make();
    live.enable_direct_outputs(2048, 8);
    send(&mut live, &[0x90, 60, 100]);
    let (mut l, mut r) = (vec![0.0; 2048], vec![0.0; 2048]);
    let mut direct = 0.0;
    for _ in 0..8 {
        live.render_block(&mut l, &mut r);
    }
    live.render_block(&mut l, &mut r);
    assert!(energy(&l) < 1e-6, "el Maestro no debe oír la pista con salida directa");
    assert!(live.direct_used[2]);
    direct += energy(&live.direct_out[2][0]);
    assert!(direct > 0.01, "la salida directa lleva el sonido");
    assert!(!live.direct_used[0] && !live.direct_used[1]);
    // en un dispositivo sin ese par la pista vuelve al Maestro
    let mut small = make();
    small.enable_direct_outputs(2048, 4);
    send(&mut small, &[0x90, 60, 100]);
    for _ in 0..8 {
        small.render_block(&mut l, &mut r);
    }
    assert!(energy(&l) > 0.01 && !small.direct_used[2]);
    // exportando (sin salidas directas) la pista suena en el Maestro
    let mut offline = make();
    send(&mut offline, &[0x90, 60, 100]);
    for _ in 0..8 {
        offline.render_block(&mut l, &mut r);
    }
    assert!(energy(&l) > 0.01);
}

#[test]
fn mpe_bends_while_playing_are_reported_for_recording() {
    let (mut core, _) = synth();
    rpn(&mut core, 0, 6, 3, 0);
    send(&mut core, &[0xe1, 0, 0]); // bend previo a la nota: no hay nota viva, no se informa
    core.handle_command(AudioCommand::Play);
    send(&mut core, &[0x91, 60, 100]);
    send(&mut core, &[0xe1, 127, 127]);
    let events = std::mem::take(&mut core.pending_expression);
    assert!(events.iter().any(|e| e.0 == 60 && e.1 == 0 && (e.2 - 48.0).abs() < 1e-3), "{events:?}");
}

#[test]
fn a_recorded_bend_curve_moves_the_note_when_the_pattern_plays() {
    let mut p = ProjectState::new_empty();
    p.metronome_enabled = false;
    p.bpm = 120.0;
    let id = p.add_channel_synth("3xOsc Sub");
    let data = p.active_pattern_mut().unwrap().channels.get_mut(&id).unwrap();
    data.notes.push(crate::model::NoteEvent {
        id: 77,
        pitch: 60,
        start_step: 0.0,
        duration_steps: 8.0,
        velocity: 1.0,
        pan: 0.0,
        slide: false,
    });
    data.bend.insert(77, vec![(0.0, 0.0), (2.0, 12.0)]);
    let mut core = AudioCore::new(44100.0, p);
    core.handle_command(AudioCommand::Play);
    render(&mut core, 64);
    assert!(core.synth_voices.iter().any(|v| v.note_id == Some(77)));
    for _ in 0..90 {
        render(&mut core, 64); // ~1 paso (5512 muestras a 120 bpm)
    }
    let mid = core.synth_voices.iter().find(|v| v.note_id == Some(77)).unwrap().midi_bend;
    assert!(mid > 3.0 && mid < 9.0, "a mitad de curva: {mid}");
}

#[test]
fn bend_curves_interpolate_and_thin_dense_points() {
    use crate::audio::bend_at;
    let c = [(0.0, 0.0), (2.0, 4.0)];
    assert_eq!(bend_at(&c, -1.0), 0.0);
    assert!((bend_at(&c, 1.0) - 2.0).abs() < 1e-6);
    assert_eq!(bend_at(&c, 9.0), 4.0);
    assert_eq!(bend_at(&[], 1.0), 0.0);
    // 100 puntos en un paso se reducen; el último valor se conserva; empieza en 0 si el primero llega tarde
    let dense: Vec<(f32, f32)> = (0..100).map(|i| (4.0 + i as f32 * 0.01, i as f32)).collect();
    let curve = crate::ui::toolbar::bend_curve(&dense, 3.0, 16.0);
    assert_eq!(curve[0], (0.0, 0.0));
    assert!(curve.len() < 20);
    assert_eq!(curve.last().unwrap().1, 99.0);
    // pasar de la vuelta del patrón
    let wrapped = crate::ui::toolbar::bend_curve(&[(1.0, 5.0)], 15.0, 16.0);
    assert!((wrapped.last().unwrap().0 - 2.0).abs() < 1e-6);
}

#[test]
fn mpe_pressure_and_slide_while_playing_are_reported_for_recording() {
    let (mut core, _) = synth();
    rpn(&mut core, 0, 6, 3, 0);
    core.handle_command(AudioCommand::Play);
    send(&mut core, &[0x91, 60, 100]);
    send(&mut core, &[0xd1, 127]); // presión de canal del miembro
    send(&mut core, &[0xb1, 74, 64]); // slide
    let events = std::mem::take(&mut core.pending_expression);
    assert!(events.iter().any(|e| e.0 == 60 && e.1 == crate::instrument::EXPR_PRESSURE && e.2 > 0.99), "{events:?}");
    assert!(events.iter().any(|e| e.0 == 60 && e.1 == crate::instrument::EXPR_BRIGHTNESS && (e.2 - 0.504).abs() < 0.01), "{events:?}");
}

#[test]
fn the_built_in_insert_eq_boosts_and_cuts_the_sound_of_its_insert() {
    let energy_with = |low_db: f32| {
        let mut p = ProjectState::new_empty();
        p.metronome_enabled = false;
        let id = p.add_channel_synth("3xOsc Sub");
        p.selected_channel_id = id.clone();
        let track = p.channels.iter().find(|c| c.id == id).unwrap().mixer_track;
        p.mixer_tracks[track].eq_bands[0].gain_db = low_db; // graves
        let mut core = AudioCore::new(44100.0, p);
        send(&mut core, &[0x90, 36, 100]); // nota grave
        render(&mut core, 8192);
        render(&mut core, 8192)
    };
    let flat = energy_with(0.0);
    assert!(energy_with(12.0) > flat * 1.5, "subir los graves sube el nivel");
    assert!(energy_with(-12.0) < flat * 0.7, "bajarlos lo baja");
}

/// Bug: un bend/presión/slide que llega mientras una nota de "Omni Preview" sigue sonando se
/// etiqueta con el tono que suena de verdad (Do4/60 siempre, ver `AudioCore::preview_note_on`),
/// no con la tecla física que la disparó. `record_midi_notes` buscaba antes esa expresión por la
/// tecla física en `held_bend`, así que en Omni Preview nunca la encontraba y se perdía.
#[test]
fn omni_preview_expression_reaches_the_held_note_by_its_sounding_pitch_not_the_physical_key() {
    // `start_session` abre un dispositivo de audio y puertos MIDI reales: en proceso aparte, como
    // los tests de plugins (ver `tests_features::run_in_own_process`), para no competir con ellos
    // ni dejar sonando nada real mientras corre el resto de la batería de pruebas.
    fn f() {}
    let full = std::any::type_name_of_val(&f);
    let name = full.trim_end_matches("::f").split_once("::").unwrap().1;
    if crate::tests_features::run_in_own_process(name, &[]) {
        return;
    }
    let mut app = crate::FlRustStudioApp::start_session();
    app.audio.stop(); // nada más debe tocar la telemetría mientras la manipula el test
    let mut p = ProjectState::new_empty(); // ya trae 4 canales de batería por defecto
    let third = p.add_channel_synth("3xOsc Sub");
    let index = p.channels.len() - 1;
    let key = 60 + index as i32; // tecla que en "Omni Preview" dispara este canal por su índice
    app.replace_project(p, None);
    app.live_midi.omni_preview_channel = 2; // canal humano 2 = canal MIDI crudo 1
    app.recording = true;
    app.audio.telemetry.is_playing.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut sync_needed = false;

    // La tecla de su índice en el canal de Omni Preview dispara `third`, pero siempre suena en
    // Do4/60 (la tecla solo elige canal, no tono; ver `AudioCore::preview_note_on`).
    app.midi.push_note_for_test(crate::input::MidiNote { note: key, velocity: 0.8, channel: 1 });
    app.record_midi_notes(&mut sync_needed);

    // El bend llega etiquetado con el tono que suena de verdad (60), no con la tecla física.
    app.audio.telemetry.expression.lock().push((60, 0, 0.5, 2.0));
    app.record_midi_notes(&mut sync_needed);

    app.midi.push_note_for_test(crate::input::MidiNote { note: key, velocity: 0.0, channel: 1 });
    app.record_midi_notes(&mut sync_needed);

    let pattern = app.project.active_pattern().expect("proyecto nuevo con patrón por defecto");
    let data = pattern.channels.get(&third).expect("el canal disparado debe tener datos de patrón");
    assert!(
        data.bend.values().any(|curve| curve.iter().any(|&(_, v)| v != 0.0)),
        "el bend etiquetado con el tono que suena debe grabarse en el canal que de verdad sonó"
    );
}

/// Bug: cambiar de un dispositivo de sincronización externa a otro (no solo apagarla del todo)
/// no limpiaba el tempo detectado, el transporte diferido pendiente ni los tiques ya en cola del
/// dispositivo anterior — `external_midi_sync_events` solo reseteaba ese estado al pasar a
/// `None`. Mezclar los tiques de un dispositivo con la media de tempo del otro, o reproducir un
/// transporte que ya no viene a cuento, es el resultado.
#[test]
fn switching_the_external_sync_device_clears_stale_state_and_queued_ticks() {
    // Mismo motivo que en la prueba de Omni Preview de arriba: `start_session` abre audio/MIDI
    // reales, así que en proceso aparte.
    fn f() {}
    let full = std::any::type_name_of_val(&f);
    let name = full.trim_end_matches("::f").split_once("::").unwrap().1;
    if crate::tests_features::run_in_own_process(name, &[]) {
        return;
    }
    let mut app = crate::FlRustStudioApp::start_session();
    app.audio.stop();
    app.live_midi.external_sync_device = Some("Dispositivo A".into());
    let mut sync_needed = false;
    app.external_midi_sync_events(&mut sync_needed); // fija "A" como la fuente vista hasta ahora

    // Estado acumulado mientras sonaba "A": un tempo detectado, un transporte diferido pendiente,
    // y un tick ya en la cola de reloj que todavía no se ha procesado.
    app.external_sync_last_tick = Some(std::time::Instant::now());
    app.external_sync_interval_ema = Some(0.02); // ~125 BPM
    app.external_sync_pending.push((
        std::time::Instant::now() + std::time::Duration::from_secs(10),
        crate::ExternalSyncAction::Start,
    ));
    app.midi.push_clock_for_test(crate::input::ClockEvent::Tick);

    // Cambia a otro dispositivo (no se apaga del todo): nada de lo anterior debe sobrevivir.
    app.live_midi.external_sync_device = Some("Dispositivo B".into());
    app.external_midi_sync_events(&mut sync_needed);

    assert!(app.external_sync_last_tick.is_none(), "no debe arrastrar el tempo del dispositivo anterior");
    assert!(app.external_sync_interval_ema.is_none(), "no debe arrastrar la media de tempo del dispositivo anterior");
    assert!(app.external_sync_pending.is_empty(), "no debe reproducir luego un transporte que ya no viene a cuento");
    assert!(
        app.midi.clock.try_recv().is_err(),
        "el tick en cola del dispositivo anterior debe descartarse, no atribuirse al nuevo"
    );
}

use crate::audio::{AudioCommand, AudioEngineHandle};
use crate::model::{
    ChannelInstrument, DrumType, FilterType, LfoTarget, OscWaveform, ProjectState, SynthParams,
    midi_note_name,
};
use crate::ui::theme::{
    BG_HEADER, BG_PANEL_DARK, BG_WELL, BORDER_DARK, FL_GREEN, FL_ORANGE, TEXT_DIM, TEXT_MAIN,
    fl_knob, rgb,
};
use crate::ui::toolbar::WindowVisibility;
use crate::ui::winbar::WinBarExt;
use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Vec2};

pub fn draw_plugin_window(
    ctx: &egui::Context,
    project: &mut ProjectState,
    audio: &AudioEngineHandle,
    windows: &mut WindowVisibility,
    hint: &mut String,
    sync_needed: &mut bool,
    avail_rect: Rect,
) {
    let Some(ch_idx) = project
        .channels
        .iter()
        .position(|c| c.id == project.selected_channel_id)
    else {
        return;
    };

    let ch_title = format!("Ajustes del Canal — {}", project.channels[ch_idx].name);
    let default_pos = Pos2::new(avail_rect.center().x - 245.0, avail_rect.top() + 48.0);

    let mut wb_close = false;
    egui::Window::new(RichText::new(ch_title.clone()).strong().size(12.0))
        .id(egui::Id::new("fl_win_plugin"))
        .open(&mut windows.plugin_editor)
        .resizable(true)
        .collapsible(true)
        .default_pos(default_pos)
        .default_size(Vec2::new(495.0, 400.0))
        .fl_bar(ctx, "fl_win_plugin").show(ctx, |ui| {
        let wb = crate::ui::winbar::bar_ex(ui, "fl_win_plugin", &ch_title, true);
        if wb.close { wb_close = true; }
        if wb.minimized { return; }
            let ch_id = project.channels[ch_idx].id.clone();
            let ch_col = rgb(project.channels[ch_idx].color);
            let native=|ui:&egui::Ui,parameter:crate::native_params::Parameter|crate::ui::theme::automatable(ui,crate::model::AutoTarget::NativeParam{channel_id:ch_id.clone(),parameter});

            // Cabecera del canal
            egui::Frame::new()
                .fill(BG_HEADER)
                .corner_radius(3)
                .inner_margin(egui::Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.colored_label(ch_col, "■");
                        let old_name = project.channels[ch_idx].name.clone();
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut project.channels[ch_idx].name)
                                    .desired_width(130.0),
                            )
                            .changed()
                        {
                            // la inserción a la que va este canal cambia de nombre con él
                            let (dest, new_name) = (project.channels[ch_idx].mixer_track, project.channels[ch_idx].name.clone());
                            project.follow_rename(Some(dest), &old_name, &new_name);
                            *sync_needed = true;
                        }

                        ui.separator();
                        ui.label(RichText::new("Pista Mixer:").size(10.5).color(TEXT_DIM));
                        let mut mx = project.channels[ch_idx].mixer_track as i32;
                        if ui
                            .add(egui::DragValue::new(&mut mx).range(0..=crate::model::MAX_INSERT).speed(0.15))
                            .changed()
                        {
                            project.route_channel(ch_idx, mx.clamp(0, crate::model::MAX_INSERT as i32) as usize);
                            *sync_needed = true;
                        }

                        ui.separator();
                        crate::ui::theme::automatable(ui,crate::model::AutoTarget::ChannelPan(ch_id.clone()));
                        if fl_knob(
                            ui,
                            &mut project.channels[ch_idx].pan,
                            -1.0..=1.0,
                            0.0,
                            22.0,
                            true,
                            FL_ORANGE,
                            hint,
                            "Panoramización del Canal",
                        ) {
                            *sync_needed = true;
                        }
                        crate::ui::theme::automatable(ui,crate::model::AutoTarget::ChannelVolume(ch_id.clone()));
                        if fl_knob(
                            ui,
                            &mut project.channels[ch_idx].volume,
                            0.0..=1.2,
                            0.85,
                            22.0,
                            false,
                            FL_ORANGE,
                            hint,
                            "Volumen del Canal",
                        ) {
                            *sync_needed = true;
                        }
                    });
                });

            ui.add_space(6.0);

            let samples_ref = project.samples.clone();
            let mut slices_to_roll: Option<(u32, Vec<f32>)> = None;
            let mut edit_request: Option<(String, crate::formats::AudioEdit)> = None;
            let mut stretch_to_bars: Option<(String, u32)> = None;
            match &mut project.channels[ch_idx].instrument {
                ChannelInstrument::Synth(sp) => {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Preajuste 3xOsc:")
                                .size(11.0)
                                .color(FL_ORANGE),
                        );
                        egui::ComboBox::from_id_salt("plugin_3xosc_preset")
                            .selected_text(&sp.preset_name)
                            .width(150.0)
                            .show_ui(ui, |ui| {
                                for p in SynthParams::PRESETS {
                                    if ui.selectable_label(sp.preset_name == p, p).clicked() {
                                        *sp = SynthParams::preset(p);
                                        *sync_needed = true;
                                    }
                                }
                            });
                    });

                    ui.add_space(4.0);

                    let draw_osc = |ui: &mut egui::Ui,
                                    label: &str,
                                    wave: &mut OscWaveform,
                                    level: &mut f32,
                                    coarse: &mut i32,
                                    detune: &mut f32,
                                    hint: &mut String,
                                    sync: &mut bool| {
                        egui::Frame::new()
                            .fill(BG_PANEL_DARK)
                            .stroke(Stroke::new(1.0_f32, BORDER_DARK))
                            .corner_radius(3)
                            .inner_margin(egui::Margin::symmetric(8, 4))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(label).strong().size(11.0).color(FL_ORANGE),
                                    );
                                    for w in OscWaveform::ALL {
                                        if ui.selectable_label(*wave == w, w.label()).clicked() {
                                            *wave = w;
                                            *sync = true;
                                        }
                                    }
                                    ui.separator();
                                    ui.label(RichText::new("Tono:").size(10.0).color(TEXT_DIM));
                                    if ui
                                        .add(
                                            egui::DragValue::new(coarse)
                                                .range(-24..=24)
                                                .suffix(" st"),
                                        )
                                        .changed()
                                    {
                                        *sync = true;
                                    }
                                    ui.label(RichText::new("Desaf.:").size(10.0).color(TEXT_DIM));
                                    if ui
                                        .add(
                                            egui::DragValue::new(detune)
                                                .range(-100.0..=100.0)
                                                .speed(0.5)
                                                .suffix(" ct"),
                                        )
                                        .changed()
                                    {
                                        *sync = true;
                                    }
                                    native(ui,crate::native_params::Parameter::OscLevel(match label {"OSC 1"=>0,"OSC 2"=>1,_=>2}));
                                    if fl_knob(
                                        ui,
                                        level,
                                        0.0..=1.0,
                                        0.7,
                                        22.0,
                                        false,
                                        FL_GREEN,
                                        hint,
                                        &format!("Mezcla {label}"),
                                    ) {
                                        *sync = true;
                                    }
                                });
                            });
                    };

                    draw_osc(
                        ui,
                        "OSC 1",
                        &mut sp.osc1_wave,
                        &mut sp.osc1_level,
                        &mut sp.osc1_coarse,
                        &mut sp.osc1_detune,
                        hint,
                        sync_needed,
                    );
                    draw_osc(
                        ui,
                        "OSC 2",
                        &mut sp.osc2_wave,
                        &mut sp.osc2_level,
                        &mut sp.osc2_coarse,
                        &mut sp.osc2_detune,
                        hint,
                        sync_needed,
                    );
                    draw_osc(
                        ui,
                        "OSC 3",
                        &mut sp.osc3_wave,
                        &mut sp.osc3_level,
                        &mut sp.osc3_coarse,
                        &mut sp.osc3_detune,
                        hint,
                        sync_needed,
                    );

                    ui.add_space(4.0);

                    ui.horizontal(|ui| {
                        // ADSR
                        egui::Frame::new()
                            .fill(BG_PANEL_DARK)
                            .stroke(Stroke::new(1.0_f32, BORDER_DARK))
                            .corner_radius(3)
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new("ENVOLVENTE (ADSR)")
                                            .size(10.0)
                                            .strong()
                                            .color(FL_ORANGE),
                                    );
                                    ui.horizontal(|ui| {
                                        for (parameter,lbl, val, range, def) in [
                                            (crate::native_params::Parameter::SynthAttack,"ATQ", &mut sp.attack, 0.001..=1.2, 0.01),
                                            (crate::native_params::Parameter::SynthDecay,"DEC", &mut sp.decay, 0.01..=1.5, 0.25),
                                            (crate::native_params::Parameter::SynthSustain,"SOS", &mut sp.sustain, 0.0..=1.0, 0.75),
                                            (crate::native_params::Parameter::SynthRelease,"REL", &mut sp.release, 0.01..=2.0, 0.2),
                                        ] {
                                            ui.allocate_ui_with_layout(egui::vec2(72.0, 52.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                                                native(ui,parameter);
if fl_knob(
                                                    ui,
                                                    val,
                                                    range,
                                                    def,
                                                    24.0,
                                                    false,
                                                    FL_ORANGE,
                                                    hint,
                                                    lbl,
                                                ) {
                                                    *sync_needed = true;
                                                }
                                                ui.label(
                                                    RichText::new(lbl).size(9.0).color(TEXT_DIM),
                                                );
                                            });
                                        }
                                    });
                                });
                            });

                        // Filtro
                        egui::Frame::new()
                            .fill(BG_PANEL_DARK)
                            .stroke(Stroke::new(1.0_f32, BORDER_DARK))
                            .corner_radius(3)
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("FILTRO")
                                                .size(10.0)
                                                .strong()
                                                .color(FL_ORANGE),
                                        );
                                        for ft in FilterType::ALL {
                                            if ui
                                                .selectable_label(
                                                    sp.filter_type == ft,
                                                    ft.label(),
                                                )
                                                .clicked()
                                            {
                                                sp.filter_type = ft;
                                                *sync_needed = true;
                                            }
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        ui.allocate_ui_with_layout(egui::vec2(72.0, 52.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                                            native(ui,crate::native_params::Parameter::SynthCutoff);
                                            if fl_knob(
                                                ui,
                                                &mut sp.filter_cutoff,
                                                80.0..=16000.0,
                                                3200.0,
                                                24.0,
                                                false,
                                                FL_GREEN,
                                                hint,
                                                "Frecuencia de corte (Hz)",
                                            ) {
                                                *sync_needed = true;
                                            }
                                            ui.label(
                                                RichText::new("CORTE").size(9.0).color(TEXT_DIM),
                                            );
                                        });
                                        ui.allocate_ui_with_layout(egui::vec2(72.0, 52.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                                            native(ui,crate::native_params::Parameter::SynthResonance);
                                            if fl_knob(
                                                ui,
                                                &mut sp.filter_resonance,
                                                0.05..=0.92,
                                                0.2,
                                                24.0,
                                                false,
                                                FL_GREEN,
                                                hint,
                                                "Resonancia del filtro",
                                            ) {
                                                *sync_needed = true;
                                            }
                                            ui.label(
                                                RichText::new("RES").size(9.0).color(TEXT_DIM),
                                            );
                                        });
                                        ui.allocate_ui_with_layout(egui::vec2(72.0, 52.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                                            native(ui,crate::native_params::Parameter::SynthFilterEnv);
                                            if fl_knob(
                                                ui,
                                                &mut sp.filter_env_amount,
                                                -4000.0..=7000.0,
                                                1500.0,
                                                24.0,
                                                true,
                                                FL_GREEN,
                                                hint,
                                                "Cantidad de envolvente en filtro",
                                            ) {
                                                *sync_needed = true;
                                            }
                                            ui.label(
                                                RichText::new("ENV").size(9.0).color(TEXT_DIM),
                                            );
                                        });
                                    });
                                });
                            });

                        // LFO
                        egui::Frame::new()
                            .fill(BG_PANEL_DARK)
                            .stroke(Stroke::new(1.0_f32, BORDER_DARK))
                            .corner_radius(3)
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("LFO")
                                                .size(10.0)
                                                .strong()
                                                .color(FL_ORANGE),
                                        );
                                        for lt in LfoTarget::ALL {
                                            if ui
                                                .selectable_label(sp.lfo_target == lt, lt.label())
                                                .clicked()
                                            {
                                                sp.lfo_target = lt;
                                                *sync_needed = true;
                                            }
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        ui.allocate_ui_with_layout(egui::vec2(72.0, 52.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                                            native(ui,crate::native_params::Parameter::SynthLfoRate);
                                            if fl_knob(
                                                ui,
                                                &mut sp.lfo_rate,
                                                0.1..=16.0,
                                                3.0,
                                                24.0,
                                                false,
                                                FL_ORANGE,
                                                hint,
                                                "Velocidad LFO (Hz)",
                                            ) {
                                                *sync_needed = true;
                                            }
                                            ui.label(
                                                RichText::new("VEL").size(9.0).color(TEXT_DIM),
                                            );
                                        });
                                        ui.allocate_ui_with_layout(egui::vec2(72.0, 52.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                                            native(ui,crate::native_params::Parameter::SynthLfoAmount);
                                            if fl_knob(
                                                ui,
                                                &mut sp.lfo_amount,
                                                0.0..=1.0,
                                                0.1,
                                                24.0,
                                                false,
                                                FL_ORANGE,
                                                hint,
                                                "Intensidad LFO",
                                            ) {
                                                *sync_needed = true;
                                            }
                                            ui.label(
                                                RichText::new("CANT").size(9.0).color(TEXT_DIM),
                                            );
                                        });
                                    });
                                });
                            });
                    });
                }

                ChannelInstrument::Fm(params) => draw_fm(ui, params, hint, sync_needed, &ch_id),
                ChannelInstrument::Clap(plugin) => {
                    ui.label(RichText::new(format!("Instrumento externo: {}", plugin.name)).strong().color(FL_ORANGE));
                    let target = crate::clap_host::Target::Instrument(ch_id.clone(), plugin.id.clone());
                    if crate::ui::plugins::params(ui, plugin, 240.0, target, None) {
                        *sync_needed = true;
                    }
                }
                ChannelInstrument::Drum(dp) => {
                    egui::Frame::new()
                        .fill(BG_PANEL_DARK)
                        .stroke(Stroke::new(1.0_f32, BORDER_DARK))
                        .corner_radius(3)
                        .inner_margin(egui::Margin::same(8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Motor de Batería:")
                                        .size(11.0)
                                        .color(FL_ORANGE),
                                );
                                egui::ComboBox::from_id_salt("drum_type_sel")
                                    .selected_text(dp.drum_type.label())
                                    .width(145.0)
                                    .show_ui(ui, |ui| {
                                        for dt in DrumType::ALL {
                                            if ui
                                                .selectable_label(dp.drum_type == dt, dt.label())
                                                .clicked()
                                            {
                                                dp.drum_type = dt;
                                                *sync_needed = true;
                                            }
                                        }
                                    });
                                if ui.button("🔊 Disparar golpe").clicked() {
                                    audio.send(AudioCommand::PreviewDrum(dp.drum_type));
                                }
                            });
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                for (parameter,lbl, val, range, def, bip) in [
                                    (crate::native_params::Parameter::DrumPitch,"Tono (st)", &mut dp.pitch, -12.0..=12.0, 0.0, true),
                                    (crate::native_params::Parameter::DrumDecay,"Decaimiento", &mut dp.decay, 0.2..=2.5, 1.0, false),
                                    (crate::native_params::Parameter::DrumTone,"Brillo", &mut dp.tone, 0.05..=1.0, 0.72, false),
                                    (crate::native_params::Parameter::DrumPunch,"Pegada / Drive", &mut dp.punch, 0.0..=1.0, 0.65, false),
                                ] {
                                    ui.allocate_ui_with_layout(egui::vec2(72.0, 52.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                                        native(ui,parameter);
if fl_knob(
                                            ui,
                                            val,
                                            range,
                                            def,
                                            34.0,
                                            bip,
                                            FL_ORANGE,
                                            hint,
                                            lbl,
                                        ) {
                                            *sync_needed = true;
                                        }
                                        ui.label(RichText::new(lbl).size(10.0).color(TEXT_DIM));
                                    });
                                    ui.add_space(10.0);
                                }
                            });
                        });
                }

                ChannelInstrument::Sampler(samp) => {
                    egui::Frame::new()
                        .fill(BG_PANEL_DARK)
                        .stroke(Stroke::new(1.0_f32, BORDER_DARK))
                        .corner_radius(3)
                        .inner_margin(egui::Margin::same(8))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!("Muestreador WAV: {}", samp.sample_name))
                                    .strong()
                                    .color(FL_ORANGE),
                            );
                            let (wf_r, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 66.0),
                                Sense::hover(),
                            );
                            let p = ui.painter();
                            p.rect_filled(wf_r, CornerRadius::same(2), BG_WELL);
                            p.rect_stroke(
                                wf_r,
                                CornerRadius::same(2),
                                Stroke::new(1.0_f32, BORDER_DARK),
                                egui::StrokeKind::Inside,
                            );
                            if let Some(buf) = samples_ref.get(&samp.sample_id) {
                                let len = buf.left.len().max(1);
                                let cols = wf_r.width() as usize;
                                for x in 0..cols {
                                    let idx = (x * len) / cols.max(1);
                                    let amp =
                                        buf.left.get(idx).copied().unwrap_or(0.0).abs().min(1.0);
                                    let h = amp * wf_r.height() * 0.45;
                                    let px = wf_r.left() + x as f32;
                                    p.line_segment(
                                        [
                                            Pos2::new(px, wf_r.center().y - h),
                                            Pos2::new(px, wf_r.center().y + h),
                                        ],
                                        Stroke::new(1.0_f32, FL_ORANGE),
                                    );
                                }
                            }
                            if let Some(buf) = samples_ref.get(&samp.sample_id) {
                                for &point in &samp.slice_points {
                                    let x = wf_r.left() + wf_r.width() * point as f32 / buf.left.len().max(1) as f32;
                                    p.line_segment([Pos2::new(x, wf_r.top()), Pos2::new(x, wf_r.bottom())], Stroke::new(1.0_f32, Color32::WHITE));
                                }
                            }
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                for (parameter,lbl, val, range, def, bip) in [
                                    (crate::native_params::Parameter::SamplePitch,"Tono (st)", &mut samp.pitch, -24.0..=24.0, 0.0, true),
                                    (crate::native_params::Parameter::SampleAttack,"Ataque", &mut samp.attack, 0.001..=0.5, 0.002, false),
                                    (crate::native_params::Parameter::SampleRelease,"Relajación", &mut samp.release, 0.01..=1.5, 0.08, false),
                                    (crate::native_params::Parameter::SampleCutoff,"Filtro Corte", &mut samp.filter_cutoff, 200.0..=18000.0, 18000.0, false),
                                ] {
                                    ui.allocate_ui_with_layout(egui::vec2(72.0, 52.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                                        native(ui,parameter);
if fl_knob(
                                            ui,
                                            val,
                                            range,
                                            def,
                                            30.0,
                                            bip,
                                            FL_ORANGE,
                                            hint,
                                            lbl,
                                        ) {
                                            *sync_needed = true;
                                        }
                                        ui.label(RichText::new(lbl).size(10.0).color(TEXT_DIM));
                                    });
                                    ui.add_space(8.0);
                                }
                            });
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("TROCEAR").size(10.0).strong().color(TEXT_DIM));
                                for (n, label) in [(0u32, "No"), (4, "4"), (8, "8"), (16, "16"), (32, "32")] {
                                    if ui.selectable_label(samp.slices == n, label).clicked() {
                                        samp.slices = n;
                                        samp.slice_points.clear();
                                        *sync_needed = true;
                                    }
                                }
                                if ui
                                    .button("Por golpes")
                                    .on_hover_text("Corta donde empieza cada golpe")
                                    .clicked()
                                {
                                    if let Some(buf) = samples_ref.get(&samp.sample_id) {
                                        samp.slice_points = crate::formats::detect_transients(buf, 0.6);
                                        samp.slices = samp.slice_points.len() as u32;
                                        *hint = format!("{} trozos detectados", samp.slices);
                                        *sync_needed = true;
                                    }
                                }
                                if samp.slices > 1
                                    && ui
                                        .button("Enviar al Piano Roll")
                                        .on_hover_text("Escribe los trozos en orden en el patrón activo (sustituye las notas del canal)")
                                        .clicked()
                                {
                                    let total = samples_ref.get(&samp.sample_id).map_or(1, |b| b.left.len().max(1)) as f32;
                                    slices_to_roll = Some((samp.slices, samp.slice_points.iter().map(|&p| p as f32 / total).collect()));
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("EDITAR").size(10.0).strong().color(TEXT_DIM));
                                use crate::formats::AudioEdit;
                                for (label, edit) in [
                                    ("Invertir", AudioEdit::Reverse),
                                    ("Normalizar", AudioEdit::Normalize),
                                    ("Recortar silencio", AudioEdit::TrimSilence),
                                    ("Fundido entrada", AudioEdit::FadeIn),
                                    ("Fundido salida", AudioEdit::FadeOut),
                                ] {
                                    if ui.button(label).clicked() {
                                        edit_request = Some((samp.sample_id.clone(), edit));
                                    }
                                }
                            });
                            ui.horizontal(|ui| {
                                use crate::model::ScaleType;
                                ui.label(RichText::new("AFINAR").size(10.0).strong().color(TEXT_DIM));
                                let id = egui::Id::new("tune_scale");
                                let (mut scale, mut root) = ui.ctx().data(|d| d.get_temp::<(ScaleType, i32)>(id)).unwrap_or((ScaleType::None, 0));
                                egui::ComboBox::from_id_salt("tune_scale_box")
                                    .selected_text(if scale == ScaleType::None { "Cromática" } else { scale.label() })
                                    .width(110.0)
                                    .show_ui(ui, |ui| {
                                        for option in ScaleType::ALL {
                                            let label = if option == ScaleType::None { "Cromática" } else { option.label() };
                                            ui.selectable_value(&mut scale, option, label);
                                        }
                                    });
                                const ROOTS: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
                                egui::ComboBox::from_id_salt("tune_root_box")
                                    .selected_text(ROOTS[root.rem_euclid(12) as usize])
                                    .width(44.0)
                                    .show_ui(ui, |ui| {
                                        for (i, name) in ROOTS.iter().enumerate() {
                                            ui.selectable_value(&mut root, i as i32, *name);
                                        }
                                    });
                                ui.ctx().data_mut(|d| d.insert_temp(id, (scale, root)));
                                if ui.button("Afinar").on_hover_text("Para voz o instrumento de una sola nota a la vez").clicked() {
                                    edit_request = Some((samp.sample_id.clone(), crate::formats::AudioEdit::Tune(scale, root)));
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("AJUSTAR AL TEMPO").size(10.0).strong().color(TEXT_DIM));
                                for bars in [1u32, 2, 4, 8] {
                                    if ui
                                        .button(format!("{bars} comp."))
                                        .on_hover_text("Estira la muestra a esa duración sin cambiar el tono")
                                        .clicked()
                                    {
                                        stretch_to_bars = Some((samp.sample_id.clone(), bars));
                                    }
                                }
                            });
                        });
                }
            }

            if let Some((old_id, edit)) = edit_request {
                if let Some(buf) = project.samples.get(&old_id) {
                    let edited = crate::formats::edit_audio(buf, edit);
                    replace_sample(project, &ch_id, edited);
                    *hint = "Audio editado (el original se conserva; Ctrl+Z deshace)".into();
                    *sync_needed = true;
                }
            }
            if let Some((n, points)) = slices_to_roll {
                send_slices_to_roll(project, &ch_id, n, &points);
                *hint = format!("{n} trozos escritos en el Piano Roll (desde C4)");
                *sync_needed = true;
            }
            if let Some((old_id, bars)) = stretch_to_bars {
                if let Some(buf) = project.samples.get(&old_id).cloned() {
                    let seconds = bars as f32 * project.beats_per_bar as f32 * 60.0 / project.bpm.max(30.0);
                    let frames = (seconds * buf.sample_rate as f32) as usize;
                    let stretched = crate::formats::time_stretch(&buf, frames);
                    // muestra nueva: el original sigue disponible y se puede deshacer
                    replace_sample(project, &ch_id, stretched);
                    *hint = format!("Muestra ajustada a {bars} compás(es) a {:.0} BPM", project.bpm);
                    *sync_needed = true;
                }
            }

            ui.add_space(6.0);

            // Teclado inferior de prueba (C4 - C5)
            ui.label(
                RichText::new("Teclado de Prueba (C4 - C5)")
                    .size(10.0)
                    .color(TEXT_DIM),
            );
            let (kb_r, kb_resp) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::click());
            if ui.is_rect_visible(kb_r) {
                let p = ui.painter();
                let notes_count = 13;
                let kw = kb_r.width() / notes_count as f32;
                for i in 0..notes_count {
                    let midi = 60 + i as i32;
                    let kr = Rect::from_min_max(
                        Pos2::new(kb_r.left() + i as f32 * kw, kb_r.top()),
                        Pos2::new(kb_r.left() + (i + 1) as f32 * kw - 1.0, kb_r.bottom()),
                    );
                    let black = matches!(midi % 12, 1 | 3 | 6 | 8 | 10);
                    let col = if black {
                        Color32::from_rgb(36, 40, 48)
                    } else {
                        Color32::from_rgb(218, 224, 232)
                    };
                    p.rect_filled(kr, CornerRadius::same(2), col);
                    p.rect_stroke(
                        kr,
                        CornerRadius::same(2),
                        Stroke::new(1.0_f32, BORDER_DARK),
                        egui::StrokeKind::Inside,
                    );
                    p.text(
                        Pos2::new(kr.center().x, kr.bottom() - 8.0),
                        egui::Align2::CENTER_CENTER,
                        midi_note_name(midi),
                        egui::FontId::proportional(9.0),
                        if black { TEXT_MAIN } else { Color32::BLACK },
                    );
                }
            }
            if kb_resp.clicked() {
                if let Some(pos) = kb_resp.interact_pointer_pos() {
                    let idx = (((pos.x - kb_r.left()) / kb_r.width()) * 13.0).floor() as i32;
                    let midi = 60 + idx.clamp(0, 12);
                    audio.send(AudioCommand::PreviewChannelNoteOn {
                        channel_id: ch_id,
                        note: midi,
                        velocity: 0.85,
                    });
                    let tx = audio.tx.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(260));
                        let _ = tx.send(AudioCommand::PreviewNoteOff { note: midi });
                    });
                }
            }
        });
    if wb_close { windows.plugin_editor = false; }
}

/// Reparte los trozos a lo largo del patrón activo, uno tras otro desde C4.
/// `points`: posición de cada trozo (0..1); vacío = trozos iguales
fn send_slices_to_roll(
    project: &mut crate::model::ProjectState,
    channel_id: &str,
    slices: u32,
    points: &[f32],
) {
    let first_id = project.next_id;
    project.next_id += slices as u64;
    let Some(pattern) = project.active_pattern_mut() else {
        return;
    };
    let step = pattern.length_steps as f32 / slices as f32;
    if let Some(data) = pattern.channels.get_mut(channel_id) {
        let at = |i: u32| match points.get(i as usize) {
            Some(p) => p * pattern.length_steps as f32,
            None if points.is_empty() => i as f32 * step,
            None => pattern.length_steps as f32,
        };
        data.notes = (0..slices)
            .map(|i| crate::model::NoteEvent {
                id: first_id + i as u64,
                pitch: 60 + i as i32,
                start_step: at(i),
                duration_steps: (at(i + 1) - at(i)).max(0.25),
                velocity: 0.82,
                pan: 0.0,
                slide: false,
            })
            .collect();
    }
}

/// El canal pasa a usar una muestra nueva; la anterior sigue en el proyecto
fn replace_sample(
    project: &mut crate::model::ProjectState,
    channel_id: &str,
    buffer: crate::model::SampleBuffer,
) {
    let new_id = format!("smp_{}", project.alloc_id());
    project
        .samples
        .insert(new_id.clone(), std::sync::Arc::new(buffer));
    if let Some(ch) = project.channels.iter_mut().find(|c| c.id == channel_id) {
        if let ChannelInstrument::Sampler(s) = &mut ch.instrument {
            s.sample_id = new_id;
            if !s.slice_points.is_empty() {
                s.slice_points.clear();
                s.slices = 0;
            }
        }
    }
}

fn draw_fm(
    ui: &mut egui::Ui,
    params: &mut crate::fm::FmParams,
    hint: &mut String,
    sync_needed: &mut bool,
    channel_id: &str,
) {
    use crate::fm::{ALGORITHMS, FmParams};
    let native = |ui: &egui::Ui, parameter: crate::native_params::Parameter| {
        crate::ui::theme::automatable(
            ui,
            crate::model::AutoTarget::NativeParam {
                channel_id: channel_id.into(),
                parameter,
            },
        )
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new("Preajuste FM:").size(11.0).color(FL_ORANGE));
        egui::ComboBox::from_id_salt("fm_preset")
            .selected_text(&params.preset_name)
            .width(140.0)
            .show_ui(ui, |ui| {
                for name in FmParams::PRESETS {
                    if ui
                        .selectable_label(params.preset_name == name, name)
                        .clicked()
                    {
                        *params = FmParams::preset(name);
                        *sync_needed = true;
                    }
                }
            });
        ui.label(RichText::new("Algoritmo:").size(11.0).color(TEXT_DIM));
        egui::ComboBox::from_id_salt("fm_algorithm")
            .selected_text(ALGORITHMS[params.algorithm.min(3)].0)
            .width(160.0)
            .show_ui(ui, |ui| {
                for (i, algorithm) in ALGORITHMS.iter().enumerate() {
                    if ui
                        .selectable_value(&mut params.algorithm, i, algorithm.0)
                        .changed()
                    {
                        *sync_needed = true;
                    }
                }
            });
        native(ui, crate::native_params::Parameter::FmFeedback);
        if fl_knob(
            ui,
            &mut params.feedback,
            0.0..=1.0,
            0.0,
            24.0,
            false,
            FL_ORANGE,
            hint,
            "Realimentación del operador 4",
        ) {
            *sync_needed = true;
        }
    });
    let carriers = ALGORITHMS[params.algorithm.min(3)].2;
    egui::Grid::new("fm_operators")
        .spacing(Vec2::new(14.0, 6.0))
        .show(ui, |ui| {
            for title in [
                "",
                "Proporción",
                "Nivel",
                "Ataque",
                "Caída",
                "Sostén",
                "Relaj.",
            ] {
                ui.label(RichText::new(title).size(10.0).color(TEXT_DIM));
            }
            ui.end_row();
            for (i, o) in params.operators.iter_mut().enumerate() {
                let role = if carriers & (1 << i) != 0 {
                    "portadora"
                } else {
                    "modula"
                };
                ui.label(
                    RichText::new(format!("OP {} ({role})", i + 1))
                        .size(10.5)
                        .color(FL_ORANGE),
                );
                if ui
                    .add(
                        egui::DragValue::new(&mut o.ratio)
                            .range(0.25..=24.0)
                            .speed(0.05)
                            .max_decimals(2),
                    )
                    .changed()
                {
                    *sync_needed = true;
                }
                for (parameter, value, range, default, label) in [
                    (
                        crate::native_params::Parameter::FmLevel(i as u8),
                        &mut o.level,
                        0.0..=1.0,
                        0.5,
                        "Nivel",
                    ),
                    (
                        crate::native_params::Parameter::FmAttack(i as u8),
                        &mut o.attack,
                        0.001..=2.0,
                        0.003,
                        "Ataque (s)",
                    ),
                    (
                        crate::native_params::Parameter::FmDecay(i as u8),
                        &mut o.decay,
                        0.005..=4.0,
                        0.8,
                        "Caída (s)",
                    ),
                    (
                        crate::native_params::Parameter::FmSustain(i as u8),
                        &mut o.sustain,
                        0.0..=1.0,
                        0.2,
                        "Sostén",
                    ),
                    (
                        crate::native_params::Parameter::FmRelease(i as u8),
                        &mut o.release,
                        0.005..=4.0,
                        0.3,
                        "Relajación (s)",
                    ),
                ] {
                    native(ui, parameter);
                    if fl_knob(
                        ui, value, range, default, 24.0, false, FL_GREEN, hint, label,
                    ) {
                        *sync_needed = true;
                    }
                }
                ui.end_row();
            }
        });
}

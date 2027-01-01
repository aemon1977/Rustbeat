use crate::audio::{AudioCommand, AudioEngineHandle};
use crate::export;
use crate::model::{LoopMode, NoteEvent, ProjectState};
use crate::ui::theme::{
    BG_HEADER, BG_PANEL_DARK, BG_TOOLBAR, BG_WELL, BORDER_DARK, BORDER_LIGHT, FL_GREEN, FL_ORANGE,
    FL_RED, TEXT_DIM, TEXT_MAIN, fl_knob,
};
use egui::{Color32, CornerRadius, Pos2, RichText, Sense, Stroke, Ui, Vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToolbarAction {
    None,
    NewProject,
    OpenProject,
    SaveProject,
    ExportAudio(export::Format),
    ExportMaster(export::Format),
    ExportPlaylistTracks(export::Format),
    ExportPlaylistGroups(export::Format),
    ExportProjectStructure,
    ExportProjectData,
    ExportLoopPackage,
    LoadPreset(&'static str),
    ResetWindowLayout,
    Undo,
    Redo,
    ImportMidi,
    ExportMidi,
    ExportFlp,
    RescanMidi,
    ReloadPlugins,
    MidiLinks,
    AudioSettings,
    SaveProjectAs,
    SaveNewVersion,
    ProjectInfo,
    Guide,
    About,
    License,
    OpenRecent(usize),
    RecoverAutosave(usize),
    OpenDropped,
    ImportFlp,
}

pub struct WindowVisibility {
    pub browser: bool,
    pub channel_rack: bool,
    pub piano_roll: bool,
    pub playlist: bool,
    pub mixer: bool,
    pub plugin_editor: bool,
    pub pads: bool,
    pub plugin_picker: bool,
}

impl WindowVisibility {
    pub fn hide_all(&mut self) {
        self.browser = false;
        self.channel_rack = false;
        self.piano_roll = false;
        self.playlist = false;
        self.mixer = false;
        self.plugin_editor = false;
        self.pads = false;
        self.plugin_picker = false;
    }
}

impl Default for WindowVisibility {
    fn default() -> Self {
        Self {
            browser: true,
            channel_rack: true,
            piano_roll: false,
            playlist: true,
            mixer: true,
            plugin_editor: false,
            pads: false,
            plugin_picker: false,
        }
    }
}

pub fn draw_toolbar(
    ctx: &egui::Context,
    project: &mut ProjectState,
    audio: &AudioEngineHandle,
    windows: &mut WindowVisibility,
    typing_piano: &mut bool,
    recording: &mut bool,
    can_undo: bool,
    can_redo: bool,
    hint: &mut String,
    tap_times: &mut Vec<std::time::Instant>,
    sync_needed: &mut bool,
    midi_ports: &[String],
    audio_recording: bool,
    recent: &[std::path::PathBuf],
    autosaves: &[(std::path::PathBuf, std::time::SystemTime)],
    recent_export_formats: &[export::Format],
) -> ToolbarAction {
    let mut action = ToolbarAction::None;
    let is_playing = audio
        .telemetry
        .is_playing
        .load(std::sync::atomic::Ordering::Relaxed);
    let step = audio.telemetry.playhead_step();

    egui::TopBottomPanel::top("fl_toolbar")
        .frame(
            egui::Frame::new()
                .fill(BG_TOOLBAR)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .stroke(Stroke::new(1.0_f32, BORDER_DARK)),
        )
        .show(ctx, |ui| {
            // Fila 1: Menús + Deshacer/Rehacer + Barra de Pistas (Hint) + Audio/CPU
            ui.horizontal(|ui| {
                flat_menu(ui, "ARCHIVO", |ui| {
                    if ui.button("Nuevo proyecto vacío   Ctrl+Alt+N").clicked() {
                        action = ToolbarAction::NewProject;
                        ui.close();
                    }
                    ui.menu_button("Nuevo desde plantilla", |ui| {
                        for preset in ["Grabar voz", "Trap Demo 140", "Synthwave 118", "House 126", "Vacío"] {
                            if ui.button(preset).clicked() {
                                action = ToolbarAction::LoadPreset(preset);
                                ui.close();
                            }
                        }
                    });
                    if ui.button("Abrir proyecto (.flp / .flrs)...   Ctrl+O").clicked() {
                        action = ToolbarAction::OpenProject;
                        ui.close();
                    }
                    if ui.button("Guardar nueva versión   Ctrl+N").clicked() {action=ToolbarAction::SaveNewVersion;ui.close();}
                    if ui.button("Información del proyecto   F11").clicked() {action=ToolbarAction::ProjectInfo;ui.close();}
                    if ui.button("Guardar como...   Ctrl+Mayús+S").clicked() {
                        action = ToolbarAction::SaveProjectAs;
                        ui.close();
                    }
                    if ui.button("Guardar   Ctrl+S").clicked() {
                        action = ToolbarAction::SaveProject;
                        ui.close();
                    }
                    ui.menu_button("Proyectos recientes", |ui| {
                        if recent.is_empty() {
                            ui.label("Todavía no hay ninguno");
                        }
                        for (i, path) in recent.iter().enumerate() {
                            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("proyecto");
                            if ui.button(name).on_hover_text(path.display().to_string()).clicked() {
                                action = ToolbarAction::OpenRecent(i);
                                ui.close();
                            }
                        }
                    });
                    ui.menu_button("Recuperar autoguardado", |ui| {
                        if autosaves.is_empty() {
                            ui.label("Todavía no hay copias");
                        }
                        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                            for (i, (path, when)) in autosaves.iter().enumerate() {
                                if ui
                                    .button(age_label(when.elapsed().unwrap_or_default().as_secs()))
                                    .on_hover_text(path.display().to_string())
                                    .clicked()
                                {
                                    action = ToolbarAction::RecoverAutosave(i);
                                    ui.close();
                                }
                            }
                        });
                    });
                    ui.separator();
                    if ui.button("Abrir FL Studio (.flp) con preservación...").clicked() {
                        action = ToolbarAction::ImportFlp;
                        ui.close();
                    }
                    if ui.button("Importar MIDI al canal seleccionado...").clicked() {
                        action = ToolbarAction::ImportMidi;
                        ui.close();
                    }
                    if ui.button("Exportar proyecto a .flp (FL Studio)...").clicked() {
                        action = ToolbarAction::ExportFlp;
                        ui.close();
                    }
                    ui.separator();
                    // Mismo orden y mismas entradas que Archivo > Exportar en FL Studio; lo que
                    // Rustbeat no hace todavía (vídeo, grupos sin pistas agrupadas) se queda como
                    // placeholder deshabilitado en vez de no aparecer. «Subir...» no aparece: es
                    // subir a la nube de Image-Line, que Rustbeat no usa.
                    ui.menu_button("Exportar", |ui| {
                        if ui.button("Archivo de onda...   (W)   Ctrl+R").clicked() {
                            action = ToolbarAction::ExportAudio(export::Format::Wav16);
                            ui.close();
                        }
                        if ui.button("Archivo MP3...   (3)   Shift+Ctrl+R").clicked() {
                            action = ToolbarAction::ExportAudio(export::Format::Mp3);
                            ui.close();
                        }
                        if ui.button("Archivo OGG...   (O)").clicked() {
                            action = ToolbarAction::ExportAudio(export::Format::Ogg);
                            ui.close();
                        }
                        if ui.button("Archivo FLAC...   (F)").clicked() {
                            action = ToolbarAction::ExportAudio(export::Format::Flac);
                            ui.close();
                        }
                        if ui.button("Archivo MIDI...   (M)   Shift+Ctrl+M").clicked() {
                            action = ToolbarAction::ExportMidi;
                            ui.close();
                        }
                        if ui.button("Archivo M4A...   (M)").clicked() {
                            action = ToolbarAction::ExportAudio(export::Format::M4a);
                            ui.close();
                        }
                        ui.menu_button("Último formatos exportados...", |ui| {
                            if recent_export_formats.is_empty() {
                                ui.label("Todavía no se ha exportado nada");
                            }
                            for format in recent_export_formats {
                                if ui.button(format.label()).clicked() {
                                    action = ToolbarAction::ExportAudio(*format);
                                    ui.close();
                                }
                            }
                        });
                        ui.separator();
                        // «Masterizar»: limitador de techo + ajuste de volumen sobre la mezcla
                        // final, nada de nube (ver `export::master_buffer`).
                        ui.menu_button("Maestro... (masterizar)   Ctrl+Alt+M", |ui| {
                            for format in export::Format::ALL {
                                if ui.button(format.label()).clicked() {
                                    action = ToolbarAction::ExportMaster(format);
                                    ui.close();
                                }
                            }
                        });
                        ui.separator();
                        ui.menu_button("Todas las pistas de la playlist   (A)", |ui| {
                            for format in export::Format::ALL {
                                if ui.button(format.label()).clicked() {
                                    action = ToolbarAction::ExportPlaylistTracks(format);
                                    ui.close();
                                }
                            }
                        });
                        ui.menu_button("Todos los grupos de pistas de la playlist   (G)", |ui| {
                            for format in export::Format::ALL {
                                if ui.button(format.label()).clicked() {
                                    action = ToolbarAction::ExportPlaylistGroups(format);
                                    ui.close();
                                }
                            }
                        });
                        ui.separator();
                        ui.label(egui::RichText::new("Video").weak());
                        ui.add_enabled(false, egui::Button::new("Archivo de vídeo..."))
                            .on_disabled_hover_text("No implementado todavía en Rustbeat.");
                        ui.separator();
                        ui.label(egui::RichText::new("Proyecto").weak());
                        if ui.button("Paquete de loop comprimido   (Z)").clicked() {
                            action = ToolbarAction::ExportLoopPackage;
                            ui.close();
                        }
                        if ui.button("Estructura del proyecto   (B)").clicked() {
                            action = ToolbarAction::ExportProjectStructure;
                            ui.close();
                        }
                        if ui.button("Archivo de datos del proyecto   (D)").clicked() {
                            action = ToolbarAction::ExportProjectData;
                            ui.close();
                        }
                    });
                });

                flat_menu(ui, "EDITAR", |ui| {
                    if ui.add_enabled(can_undo, egui::Button::new("Deshacer   Ctrl+Z")).clicked() {
                        action = ToolbarAction::Undo;
                        ui.close();
                    }
                    if ui.add_enabled(can_redo, egui::Button::new("Rehacer   Ctrl+Y")).clicked() {
                        action = ToolbarAction::Redo;
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Pánico: cortar todas las notas   Ctrl+H").clicked() {
                        audio.send(AudioCommand::Panic);
                        *hint = "Pánico: todas las voces silenciadas".into();
                        ui.close();
                    }
                });

                flat_menu(ui, "AÑADIR", |ui| {
                    ui.label(RichText::new("Batería").size(10.0).color(TEXT_DIM));
                    for d in crate::model::DrumType::ALL {
                        if ui.button(d.label()).clicked() {
                            project.add_channel_drum(d);
                            *sync_needed = true;
                            ui.close();
                        }
                    }
                    ui.separator();
                    ui.label(RichText::new("Sintetizadores 3xOsc").size(10.0).color(TEXT_DIM));
                    for p in crate::model::SynthParams::PRESETS {
                        if ui.button(p).clicked() {
                            project.add_channel_synth(p);
                            *sync_needed = true;
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui.button("Patrón nuevo").clicked() {
                        project.add_pattern();
                        *sync_needed = true;
                        ui.close();
                    }
                });

                flat_menu(ui, "PATRONES", |ui| {
                    if ui.button("Nuevo patrón (+)").clicked() {
                        project.add_pattern();
                        *sync_needed = true;
                        ui.close();
                    }
                    if ui.button("Clonar patrón actual").clicked() {
                        project.clone_active_pattern();
                        *sync_needed = true;
                        ui.close();
                    }
                    if project.patterns.len() > 1 && ui.button("Eliminar patrón actual").clicked() {
                        project.delete_active_pattern();
                        *sync_needed = true;
                        ui.close();
                    }
                });

                flat_menu(ui, "VER", |ui| {
                    ui.checkbox(&mut windows.browser, "Explorador / Browser (Alt+F8)");
                    ui.checkbox(&mut windows.plugin_picker,"Selector de plugins (F8)");
                    ui.checkbox(&mut windows.channel_rack, "Channel Rack (F6)");
                    ui.checkbox(&mut windows.piano_roll, "Piano Roll (F7)");
                    ui.checkbox(&mut windows.playlist, "Playlist / Arreglo (F5)");
                    ui.checkbox(&mut windows.mixer, "Mezclador / Mixer (F9)");
                    ui.checkbox(&mut windows.pads, "Pads de batería");
                    ui.checkbox(&mut windows.plugin_editor, "Ajustes del Canal / Sintetizador");
                    ui.separator();
                    if ui.button("Organizar / Restablecer ventanas").clicked() {
                        action = ToolbarAction::ResetWindowLayout;
                        ui.close();
                    }
                });

                flat_menu(ui, "OPCIONES", |ui| {
                    if ui.button("Configuración de audio...").clicked() {
                        action = ToolbarAction::AudioSettings;
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Controladores MIDI…").clicked() {action=ToolbarAction::MidiLinks;ui.close();}
                    ui.label(RichText::new("Entradas MIDI").size(10.5).color(TEXT_DIM));
                    if midi_ports.is_empty() {
                        ui.label("Ninguna detectada");
                    }
                    for port in midi_ports {
                        ui.label(RichText::new(format!("● {port}")).color(FL_GREEN));
                    }
                    if ui.button("Volver a buscar dispositivos MIDI").clicked() {
                        action = ToolbarAction::RescanMidi;
                        ui.close();
                    }
                });

                flat_menu(ui, "HERRAMIENTAS", |ui| {
                    ui.checkbox(&mut windows.plugin_picker, "Selector de plugins (F8)");
                    ui.checkbox(&mut windows.pads, "Pads de batería");
                    ui.separator();
                    if ui.button("Controladores MIDI…").clicked() {
                        action = ToolbarAction::MidiLinks;
                        ui.close();
                    }
                    if ui.button("Recargar plugins caídos").clicked() {
                        action = ToolbarAction::ReloadPlugins;
                        ui.close();
                    }
                    let blocked = crate::guard::blocked();
                    if !blocked.is_empty() {
                        ui.separator();
                        ui.label(RichText::new(format!("{} plugin(s) bloqueado(s) por cierres inesperados", blocked.len())).size(10.5));
                        if ui.button("Desbloquear plugins").clicked() {
                            crate::guard::unblock_all();
                            ui.close();
                        }
                    }
                });

                flat_menu(ui, "AYUDA", |ui| {
                    if ui.button("Guía rápida").clicked() {
                        action = ToolbarAction::Guide;
                        ui.close();
                    }
                    if ui.button("Acerca de Rustbeat").clicked() {
                        action = ToolbarAction::About;
                        ui.close();
                    }
                    if ui.button("Activar licencia").clicked() {
                        action = ToolbarAction::License;
                        ui.close();
                    }
                });

                
                
                
                
                ui.separator();

                // Volumen Maestro y Tono Maestro (Master Volume + Master Pitch)
                crate::ui::theme::automatable(ui, crate::model::AutoTarget::MasterVolume);
                if fl_knob(
                    ui,
                    &mut project.master_volume,
                    0.0..=1.25,
                    0.9,
                    26.0,
                    false,
                    FL_ORANGE,
                    hint,
                    "Volumen Maestro",
                ) {
                    *sync_needed = true;
                }
                crate::ui::theme::automatable(ui,crate::model::AutoTarget::MasterPitch);
                if fl_knob(
                    ui,
                    &mut project.master_pitch,
                    -12.0..=12.0,
                    0.0,
                    26.0,
                    true,
                    FL_GREEN,
                    hint,
                    "Tono Maestro (semitonos)",
                ) {
                    *sync_needed = true;
                }

                ui.add_space(2.0);

                // Selector PAT / CANCIÓN apilado
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let pat_active = project.loop_mode == LoopMode::Pattern;
                    let pat_btn = ui.add_sized(
                        [54.0, 14.0],
                        egui::Button::new(
                            RichText::new("PATRÓN")
                                .size(8.8)
                                .strong()
                                .color(if pat_active { Color32::BLACK } else { TEXT_DIM }),
                        )
                        .fill(if pat_active { FL_ORANGE } else { BG_WELL }),
                    );
                    if pat_btn.clicked() {
                        project.loop_mode = LoopMode::Pattern;
                        audio.send(AudioCommand::SeekStep(0.0));
                        *sync_needed = true;
                    }
                    if pat_btn.hovered() {
                        *hint = "Modo Patrón: reproduce en bucle el patrón activo".into();
                    }

                    let song_active = project.loop_mode == LoopMode::Song;
                    let song_btn = ui.add_sized(
                        [54.0, 14.0],
                        egui::Button::new(
                            RichText::new("CANCIÓN")
                                .size(8.8)
                                .strong()
                                .color(if song_active { Color32::BLACK } else { TEXT_DIM }),
                        )
                        .fill(if song_active { FL_GREEN } else { BG_WELL }),
                    );
                    if song_btn.clicked() {
                        project.loop_mode = LoopMode::Song;
                        audio.send(AudioCommand::SeekStep(0.0));
                        *sync_needed = true;
                    }
                    if song_btn.hovered() {
                        *hint = "Modo Canción: reproduce el arreglo completo del Playlist".into();
                    }
                });

                // Reproducir / Pausar, Detener, Grabar (REC)
                let play_btn = ui.add_sized(
                    [32.0, 30.0],
                    egui::Button::new(
                        RichText::new(if is_playing { "II" } else { "▶" })
                            .size(14.0)
                            .strong()
                            .color(if is_playing { Color32::BLACK } else { FL_GREEN }),
                    )
                    .fill(if is_playing { FL_ORANGE } else { BG_PANEL_DARK }),
                );
                if play_btn.clicked() {
                    if is_playing {
                        audio.send(AudioCommand::Pause);
                    } else {
                        audio.send(AudioCommand::Play);
                    }
                }
                if play_btn.hovered() {
                    *hint = "Reproducir / Pausar (Ctrl+Espacio). Espacio: reproducir / detener".into();
                }

                let stop_btn = ui.add_sized(
                    [28.0, 30.0],
                    egui::Button::new(RichText::new("■").size(13.0).color(FL_RED))
                        .fill(BG_PANEL_DARK),
                );
                if stop_btn.clicked() {
                    *recording = false;
                    audio.send(AudioCommand::Stop);
                }
                if stop_btn.hovered() {
                    *hint = "Detener y volver a 001:01:01".into();
                }

                // Botón de grabar: un círculo rojo (más vivo y con aro al grabar)
                let rec_on = *recording || audio_recording;
                let (rec_rect, rec_btn) = ui.allocate_exact_size(egui::vec2(28.0, 30.0), egui::Sense::click());
                {
                    let c = rec_rect.center();
                    let p = ui.painter();
                    let red = if rec_on { Color32::from_rgb(255, 40, 40) } else if rec_btn.hovered() { Color32::from_rgb(235, 55, 55) } else { Color32::from_rgb(200, 35, 35) };
                    if rec_on {
                        p.circle_stroke(c, 11.0, Stroke::new(1.5_f32, Color32::from_rgb(255, 120, 120)));
                    }
                    p.circle_filled(c, 8.5, red);
                    p.circle_stroke(c, 8.5, Stroke::new(1.0_f32, Color32::from_rgb(90, 10, 10)));
                }
                if rec_btn.clicked() {
                    *recording = !*recording;
                }
                rec_btn.context_menu(|ui| {
                    ui.label(RichText::new("Entrada de grabación").strong());
                    let settings = crate::audio_settings::Settings::load();
                    let current = settings.input_device.clone();
                    let names = crate::audio_settings::device_labels(true, &settings);
                    let mut pick = None;
                    if ui.selectable_label(current.is_none(), "Predeterminada del sistema").clicked() {
                        pick = Some(None);
                    }
                    for name in names {
                        if ui.selectable_label(current.as_deref() == Some(name.as_str()), &name).clicked() {
                            pick = Some(Some(name));
                        }
                    }
                    if let Some(p) = pick {
                        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("input_device_request"), p));
                        ui.close();
                    }
                    ui.separator();
                    {
                        let sel = project.selected_mixer_track.min(project.mixer_tracks.len() - 1);
                        let name = project.mixer_tracks[sel].name.clone();
                        if ui
                            .checkbox(&mut project.mixer_tracks[sel].input_monitor, "Escuchar la entrada (usa auriculares)")
                            .on_hover_text(format!(
                                "Oyes el micro en directo por la inserción «{name}», con sus efectos. Sin auriculares el altavoz se cuela en el micro"
                            ))
                            .changed()
                        {
                            *sync_needed = true;
                        }
                    }
                    ui.label(RichText::new("Al grabar").strong());
                    let mut settings = crate::audio_settings::Settings::load();
                    let before = settings.clone();
                    let mut count_in = !settings.count_in_disabled;
                    ui.checkbox(&mut count_in, "Cuenta atrás antes de grabar");
                    settings.count_in_disabled = !count_in;
                    ui.add_enabled_ui(count_in, |ui| {
                        ui.checkbox(&mut settings.count_in_two_bars, "Dos compases (si no, uno)");
                    });
                    let mut click = settings.record_click;
                    ui.checkbox(&mut click, "Metrónomo mientras se graba");
                    settings.record_click = click;
                    if settings != before {
                        let _ = settings.save();
                    }
                    ui.separator();
                    if ui.button("Más ajustes de audio...").clicked() {
                        action = ToolbarAction::AudioSettings;
                        ui.close();
                    }
                });
                if let Some(level) = ui.ctx().data(|d| d.get_temp::<f32>(egui::Id::new("input_level"))) {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(8.0, 30.0), Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(rect, CornerRadius::same(2), BG_WELL);
                    let h = rect.height() * level.clamp(0.0, 1.0).sqrt();
                    let color = if level > 0.9 { FL_RED } else { FL_GREEN };
                    p.rect_filled(
                        egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - h), rect.max),
                        CornerRadius::same(2),
                        color,
                    );
                    ui.ctx().request_repaint();
                }
                if rec_btn.hovered() {
                    *hint = "Grabar (R): graba el audio de la entrada elegida y las notas que toques. Clic derecho: elegir entrada".into();
                }

                ui.add_space(2.0);

                // BPM + TAP
                egui::Frame::new()
                    .fill(BG_WELL)
                    .stroke(Stroke::new(1.0_f32, BORDER_DARK))
                    .corner_radius(3)
                    .inner_margin(egui::Margin::symmetric(6, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let bpm_drag = ui.add(
                                egui::DragValue::new(&mut project.bpm)
                                    .range(40.0..=240.0)
                                    .speed(0.35)
                                    .fixed_decimals(1)
                                    .suffix(" BPM"),
                            );
                            bpm_drag.context_menu(|ui| {
                                if ui.button("Crear clip de automatización de tempo").clicked() {
                                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("auto_request"), crate::model::AutoTarget::Tempo));
                                    ui.close();
                                }
                            });
                            if ui
                                .add(egui::DragValue::new(&mut project.beats_per_bar).range(1..=16).speed(0.1).suffix("/4"))
                                .on_hover_text("Compás: pulsos por compás (4/4, 3/4, 6/4...)")
                                .changed()
                            {
                                *sync_needed = true;
                            }
                            if bpm_drag.changed() {
                                *sync_needed = true;
                            }
                            if bpm_drag.hovered() {
                                *hint = format!(
                                    "Tempo: {:.1} BPM (Arrastra o haz doble clic)",
                                    project.bpm
                                );
                            }

                            if ui
                                .add_sized(
                                    [30.0, 20.0],
                                    egui::Button::new(RichText::new("TAP").size(9.5).strong())
                                        .fill(BG_HEADER),
                                )
                                .on_hover_text("Marcar tempo manualmente (Tap Tempo)")
                                .clicked()
                            {
                                let now = std::time::Instant::now();
                                if let Some(&last) = tap_times.last() {
                                    if now.duration_since(last).as_secs_f32() > 2.0 {
                                        tap_times.clear();
                                    }
                                }
                                tap_times.push(now);
                                if tap_times.len() > 5 {
                                    tap_times.remove(0);
                                }
                                if tap_times.len() >= 2 {
                                    let avg: f32 = tap_times
                                        .windows(2)
                                        .map(|w| w[1].duration_since(w[0]).as_secs_f32())
                                        .sum::<f32>()
                                        / (tap_times.len() - 1) as f32;
                                    if avg > 0.2 {
                                        project.bpm = (60.0 / avg).clamp(40.0, 240.0).round();
                                        *sync_needed = true;
                                    }
                                }
                            }
                        });
                    });

                // Metrónomo + Teclado a Piano
                let met_btn = ui
                    .add_sized(
                        [34.0, 28.0],
                        egui::Button::new(
                            RichText::new("MET")
                                .size(10.0)
                                .strong()
                                .color(if project.metronome_enabled {
                                    Color32::BLACK
                                } else {
                                    TEXT_DIM
                                }),
                        )
                        .fill(if project.metronome_enabled {
                            FL_ORANGE
                        } else {
                            BG_PANEL_DARK
                        }),
                    )
                    .on_hover_text("Activar / desactivar metrónomo");
                if met_btn.clicked() {
                    project.metronome_enabled = !project.metronome_enabled;
                    *sync_needed = true;
                }

                // Cuenta atrás antes de grabar: mismo ajuste que el menú contextual del botón
                // Grabar (clic derecho), pero visible aquí para no tener que buscarlo.
                let mut count_in_settings = crate::audio_settings::Settings::load();
                let count_in_on = !count_in_settings.count_in_disabled;
                let cnt_btn = ui
                    .add_sized(
                        [34.0, 28.0],
                        egui::Button::new(
                            RichText::new("CNT")
                                .size(10.0)
                                .strong()
                                .color(if count_in_on { Color32::BLACK } else { TEXT_DIM }),
                        )
                        .fill(if count_in_on { FL_ORANGE } else { BG_PANEL_DARK }),
                    )
                    .on_hover_text("Cuenta atrás antes de grabar: activar / desactivar");
                if cnt_btn.clicked() {
                    count_in_settings.count_in_disabled = !count_in_settings.count_in_disabled;
                    let _ = count_in_settings.save();
                }

                let kb_btn = ui
                    .add_sized(
                        [38.0, 28.0],
                        egui::Button::new(
                            RichText::new("TECL")
                                .size(9.5)
                                .strong()
                                .color(if *typing_piano {
                                    Color32::BLACK
                                } else {
                                    TEXT_DIM
                                }),
                        )
                        .fill(if *typing_piano {
                            FL_ORANGE
                        } else {
                            BG_PANEL_DARK
                        }),
                    )
                    .on_hover_text("Teclado del ordenador como piano (Z-M / Q-T)");
                if kb_btn.clicked() {
                    *typing_piano = !*typing_piano;
                }

                // Display LCD Compás:Tiempo:Paso
                let total_steps = step.floor() as usize;
                let per_bar = project.steps_per_bar() as usize;
                let bar = total_steps / per_bar + 1;
                let beat = (total_steps % per_bar) / 4 + 1;
                let sub = total_steps % 4 + 1;
                egui::Frame::new()
                    .fill(BG_WELL)
                    .stroke(Stroke::new(1.0_f32, BORDER_DARK))
                    .corner_radius(3)
                    .inner_margin(egui::Margin::symmetric(8, 3))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("{:03}:{:02}:{:02}", bar, beat, sub))
                                .monospace()
                                .size(15.0)
                                .strong()
                                .color(FL_ORANGE),
                        );
                    });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let cpu = audio.telemetry.cpu_pct();
                    let voices = audio
                        .telemetry
                        .active_voices
                        .load(std::sync::atomic::Ordering::Relaxed);
                    let dev = audio.telemetry.audio_device_name.lock().clone();
                    let frames = audio.telemetry.buffer_frames.load(std::sync::atomic::Ordering::Relaxed);
                    let xruns = audio.telemetry.xruns.load(std::sync::atomic::Ordering::Relaxed);
                    let errors = audio.telemetry.stream_errors.load(std::sync::atomic::Ordering::Relaxed);
                    ui.label(
                        RichText::new(format!("CPU {:>4.1}% | Voces: {}", cpu, voices))
                            .size(10.5)
                            .color(TEXT_DIM),
                    ).on_hover_text(format!("Dispositivo: {dev}\nBúfer observado: {frames} muestras ({:.2} ms)\nCortes detectados: {xruns} | Otros avisos del dispositivo: {errors}", frames as f32 * 1000.0 / audio.sample_rate) + &format!("\nCompensación de plugins: {} muestras{}", audio.telemetry.compensation_frames.load(std::sync::atomic::Ordering::Relaxed), if audio.telemetry.compensation_limited.load(std::sync::atomic::Ordering::Relaxed) {" (desactivada: retardo excesivo)"} else {""}));
                });
            });

            ui.add_space(4.0);

            // Fila 2: aviso, deshacer, patrón, osciloscopio y ventanas
            ui.horizontal(|ui| {
                // Barra de Pistas (Hint Bar estilo FL Studio)
                let hint_rect = egui::Frame::new()
                    .fill(BG_WELL)
                    .stroke(Stroke::new(1.0_f32, BORDER_DARK))
                    .corner_radius(3)
                    .inner_margin(egui::Margin::symmetric(8, 2));
                hint_rect.show(ui, |ui| {
                    ui.set_min_width(240.0);
                    let display = if hint.is_empty() {
                        format!(
                            "Rustbeat — {}  |  Espacio: Reproducir  F5..F9: Ventanas",
                            project.name
                        )
                    } else {
                        hint.clone()
                    };
                    ui.label(RichText::new(display).size(11.0).color(FL_ORANGE));
                });

                ui.separator();

                if ui
                    .add_enabled(can_undo, egui::Button::new(RichText::new("↶").size(12.0)))
                    .on_hover_text("Deshacer (Ctrl+Z)")
                    .clicked()
                {
                    action = ToolbarAction::Undo;
                }
                if ui
                    .add_enabled(can_redo, egui::Button::new(RichText::new("↷").size(12.0)))
                    .on_hover_text("Rehacer (Ctrl+Y)")
                    .clicked()
                {
                    action = ToolbarAction::Redo;
                }
                if ui
                    .small_button("Silenciar")
                    .on_hover_text("Pánico: cortar todas las notas activas (Ctrl+H)")
                    .clicked()
                {
                    audio.send(AudioCommand::Panic);
                    *hint = "Pánico: todas las voces silenciadas".into();
                }

                ui.separator();

                // Selector de Patrón con edición rápida de nombre + clonar + nuevo
                egui::Frame::new()
                    .fill(BG_WELL)
                    .stroke(Stroke::new(1.0_f32, BORDER_DARK))
                    .corner_radius(3)
                    .inner_margin(egui::Margin::symmetric(6, 2))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let active_idx = project
                                .patterns
                                .iter()
                                .position(|p| p.id == project.active_pattern_id)
                                .unwrap_or(0);
                            if ui.small_button("◀").clicked() && active_idx > 0 {
                                project.active_pattern_id =
                                    project.patterns[active_idx - 1].id.clone();
                                *sync_needed = true;
                            }
                            let cur_name = project
                                .active_pattern()
                                .map(|p| p.name.clone())
                                .unwrap_or_else(|| "Patrón".into());
                            egui::ComboBox::from_id_salt("toolbar_pat_sel")
                                .selected_text(RichText::new(cur_name).size(11.5).color(TEXT_MAIN))
                                .width(108.0)
                                .show_ui(ui, |ui| {
                                    let ids: Vec<(String, String)> = project
                                        .patterns
                                        .iter()
                                        .map(|p| (p.id.clone(), p.name.clone()))
                                        .collect();
                                    for (id, name) in ids {
                                        let item = ui.selectable_label(
                                            project.active_pattern_id == id,
                                            name,
                                        );
                                        if item.clicked() {
                                            project.active_pattern_id = id.clone();
                                            *sync_needed = true;
                                        }
                                        item.context_menu(|ui| pattern_menu(ui, project, &id, sync_needed));
                                    }
                                });
                            if ui.small_button("▶").clicked()
                                && active_idx + 1 < project.patterns.len()
                            {
                                project.active_pattern_id =
                                    project.patterns[active_idx + 1].id.clone();
                                *sync_needed = true;
                            }
                            if ui
                                .small_button("+")
                                .on_hover_text("Crear nuevo patrón")
                                .clicked()
                            {
                                project.add_pattern();
                                *sync_needed = true;
                            }
                        });
                    });

                // Osciloscopio maestro en vivo
                draw_oscilloscope(ui, audio);

                // Botones de Ventanas FL Studio (alineados a la derecha)
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_sized(
                            [56.0, 26.0],
                            egui::Button::new(RichText::new("Ordenar").size(10.0)),
                        )
                        .on_hover_text("Reorganizar y restaurar todas las ventanas")
                        .clicked()
                    {
                        action = ToolbarAction::ResetWindowLayout;
                    }

                    use crate::ui::icons::{icon_button, Icon};
                    let mut win_btn = |icon: Icon, open: &mut bool, tip: &str| {
                        let b = icon_button(ui, icon, *open, FL_ORANGE, BG_HEADER, TEXT_MAIN);
                        if b.clicked() {
                            *open = !*open;
                        }
                        if b.hovered() {
                            *hint = tip.into();
                        }
                    };

                    win_btn(Icon::Channel, &mut windows.plugin_editor, "Ajustes del Canal / Sintetizador");
                    win_btn(Icon::Mixer, &mut windows.mixer, "Mezclador y Rack de Efectos (F9)");
                    win_btn(Icon::PianoRoll, &mut windows.piano_roll, "Piano Roll (F7)");
                    win_btn(Icon::ChannelRack, &mut windows.channel_rack, "Channel Rack / Secuenciador (F6)");
                    win_btn(Icon::Playlist, &mut windows.playlist, "Playlist / Arreglo (F5)");
                    win_btn(Icon::Browser, &mut windows.browser, "Explorador lateral (Alt+F8)");
                });
            });
        });

    action
}

fn draw_oscilloscope(ui: &mut Ui, audio: &AudioEngineHandle) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(76.0, 28.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(3), BG_WELL);
    p.rect_stroke(
        rect,
        CornerRadius::same(3),
        Stroke::new(1.0_f32, BORDER_LIGHT),
        egui::StrokeKind::Inside,
    );

    let samples = audio.telemetry.scope.lock().clone();
    let mid_y = rect.center().y;
    let half_h = rect.height() * 0.42;
    let n = samples.len().max(2);
    let pts: Vec<Pos2> = samples
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let x = rect.left() + 2.0 + (i as f32 / (n - 1) as f32) * (rect.width() - 4.0);
            let y = mid_y - s.clamp(-1.0, 1.0) * half_h;
            Pos2::new(x, y)
        })
        .collect();
    p.add(egui::Shape::line(pts, Stroke::new(1.3_f32, FL_ORANGE)));
}

#[allow(clippy::too_many_arguments)]
pub fn handle_global_shortcuts(
    ctx: &egui::Context,
    project: &mut ProjectState,
    audio: &AudioEngineHandle,
    windows: &mut WindowVisibility,
    typing_piano: &mut bool,
    recording: &mut bool,
    held_piano_keys: &mut std::collections::HashMap<i32, f32>,
    snap_steps: f32,
    sync_needed: &mut bool,
) {
    if ctx.wants_keyboard_input() {
        return;
    }

    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::T)) {
        *typing_piano = !*typing_piano;
    }
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("typing_piano_enabled"), *typing_piano));
    let typing_piano = *typing_piano;
    let is_playing = audio
        .telemetry
        .is_playing
        .load(std::sync::atomic::Ordering::Relaxed);
    let play_step = audio.telemetry.playhead_step();

    let mut rename_pattern = false;
    ctx.input(|input| {
        if input.modifiers.ctrl && input.key_pressed(egui::Key::H) {
            audio.send(AudioCommand::Panic);
            return;
        }

        if input.key_pressed(egui::Key::Space) {
            if is_playing {
                if !input.modifiers.command {
                    *recording = false;
                }
                audio.send(if input.modifiers.command {
                    AudioCommand::Pause
                } else {
                    AudioCommand::Stop
                });
            } else {
                audio.send(AudioCommand::Play);
            }
        }
        if input.key_pressed(egui::Key::R) && !input.modifiers.ctrl && !typing_piano {
            *recording = !*recording;
        }
        if input.modifiers.command && input.key_pressed(egui::Key::M) {
            project.metronome_enabled = !project.metronome_enabled;
            *sync_needed = true;
        }
        if !typing_piano
            && !input.modifiers.command
            && !input.modifiers.alt
            && input.key_pressed(egui::Key::L)
        {
            project.loop_mode = if project.loop_mode == LoopMode::Pattern {
                LoopMode::Song
            } else {
                LoopMode::Pattern
            };
            *sync_needed = true;
        }
        if input.key_pressed(egui::Key::F4) {
            project.add_pattern();
            *sync_needed = true;
            if !input.modifiers.command {
                windows.channel_rack = true;
                rename_pattern = true;
            }
        }
        if input.key_pressed(egui::Key::F2) {
            windows.channel_rack = true;
            rename_pattern = true;
        }
        if input.key_pressed(egui::Key::F12) {
            windows.hide_all();
        }
        if input.key_pressed(egui::Key::F5) {
            windows.playlist = !windows.playlist;
        }
        if input.key_pressed(egui::Key::F6) {
            windows.channel_rack = !windows.channel_rack;
        }
        if input.key_pressed(egui::Key::F7) {
            windows.piano_roll = !windows.piano_roll;
        }
        if input.key_pressed(egui::Key::F8) {
            if input.modifiers.alt {
                windows.browser = !windows.browser;
            } else {
                windows.plugin_picker = !windows.plugin_picker;
            }
        }
        if input.key_pressed(egui::Key::F9) {
            windows.mixer = !windows.mixer;
        }

        if typing_piano {
            const KEY_MAP: [(egui::Key, i32); 19] = [
                (egui::Key::Z, 60), // C4
                (egui::Key::S, 61),
                (egui::Key::X, 62), // D4
                (egui::Key::D, 63),
                (egui::Key::C, 64), // E4
                (egui::Key::V, 65), // F4
                (egui::Key::G, 66),
                (egui::Key::B, 67), // G4
                (egui::Key::H, 68),
                (egui::Key::N, 69), // A4
                (egui::Key::J, 70),
                (egui::Key::M, 71), // B4
                (egui::Key::Q, 72), // C5
                (egui::Key::Num2, 73),
                (egui::Key::W, 74), // D5
                (egui::Key::Num3, 75),
                (egui::Key::E, 76), // E5
                (egui::Key::R, 77), // F5
                (egui::Key::T, 79), // G5
            ];
            let ch_id = project.selected_channel_id.clone();
            let pat_len = project
                .active_pattern()
                .map(|p| p.length_steps as f32)
                .unwrap_or(16.0);

            for &(key, midi) in &KEY_MAP {
                if piano_press_allowed(
                    input.modifiers.ctrl || input.modifiers.command,
                    input.modifiers.alt,
                ) && input.key_pressed(key)
                    && !held_piano_keys.contains_key(&midi)
                {
                    let start_step = quantized_start(play_step, snap_steps, pat_len);
                    held_piano_keys.insert(midi, start_step);
                    audio.send(AudioCommand::PreviewChannelNoteOn {
                        channel_id: ch_id.clone(),
                        note: midi,
                        velocity: 0.85,
                    });
                }
                if input.key_released(key) {
                    if let Some(start_s) = held_piano_keys.remove(&midi) {
                        audio.send(AudioCommand::PreviewNoteOff { note: midi });
                        if *recording
                            && is_playing
                            && record_note(
                                project, &ch_id, midi, start_s, play_step, snap_steps, 0.85,
                            )
                            .is_some()
                        {
                            *sync_needed = true;
                        }
                    }
                }
            }
        }
    });
    if rename_pattern {
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("rename_pattern"), true));
    }
}

/// Menú de clic derecho de un patrón: nombre, color, clonar, vaciar y borrar (el último que queda no se borra)
pub fn pattern_menu(ui: &mut egui::Ui, project: &mut ProjectState, id: &str, sync_needed: &mut bool) {
    let Some(index) = project.patterns.iter().position(|p| p.id == id) else {
        return;
    };
    ui.label(RichText::new("Nombre").size(10.0).color(TEXT_DIM));
    if ui.text_edit_singleline(&mut project.patterns[index].name).changed() {
        *sync_needed = true;
    }
    ui.horizontal(|ui| {
        for color in [[255, 140, 40], [78, 168, 222], [110, 210, 140], [185, 125, 230], [235, 165, 65], [225, 95, 145], [75, 200, 195], [160, 195, 90]] {
            let swatch = egui::Button::new("  ").fill(Color32::from_rgb(color[0], color[1], color[2])).min_size(Vec2::new(16.0, 16.0));
            if ui.add(swatch).clicked() {
                project.patterns[index].color = color;
                *sync_needed = true;
            }
        }
    });
    ui.separator();
    if ui.button("Clonar").clicked() {
        project.clone_pattern(id);
        *sync_needed = true;
        ui.close();
    }
    if ui.button("Vaciar (quitar notas y pasos)").clicked() {
        project.clear_pattern(id);
        *sync_needed = true;
        ui.close();
    }
    if ui
        .add_enabled(project.patterns.len() > 1, egui::Button::new("Borrar patrón"))
        .on_disabled_hover_text("Tiene que quedar al menos un patrón")
        .on_hover_text("También quita de la Playlist los clips que lo usan")
        .clicked()
    {
        project.delete_pattern(id);
        *sync_needed = true;
        ui.close();
    }
}

pub fn quantized_start(play_step: f32, snap_steps: f32, pat_len: f32) -> f32 {
    ((play_step / snap_steps).round() * snap_steps) % pat_len
}

/// Curva de bend de una nota grabada: puntos (paso del cabezal, semitonos) → (pasos desde `origin`, semitonos),
/// dando la vuelta al patrón y quitando puntos casi seguidos (conserva siempre el último)
pub fn bend_curve(points: &[(f32, f32)], origin: f32, pat_len: f32) -> Vec<(f32, f32)> {
    let mut curve: Vec<(f32, f32)> = Vec::new();
    for &(step, value) in points {
        let t = if step >= origin { step - origin } else { step + pat_len - origin };
        match curve.last() {
            Some(&(last, _)) if t - last < 0.1 => {
                *curve.last_mut().unwrap() = (last, value);
            }
            _ => curve.push((t, value)),
        }
    }
    if curve.first().is_some_and(|p| p.0 > 0.05) {
        curve.insert(0, (0.0, 0.0));
    }
    curve
}

/// Añade al patrón activo una nota tocada en directo (teclado del ordenador o MIDI).
pub fn record_note(
    project: &mut ProjectState,
    channel_id: &str,
    pitch: i32,
    start: f32,
    play_step: f32,
    snap_steps: f32,
    velocity: f32,
) -> Option<u64> {
    let pat_len = project
        .active_pattern()
        .map(|p| p.length_steps as f32)
        .unwrap_or(16.0);
    let now = play_step % pat_len;
    let raw = if now >= start {
        now - start
    } else {
        pat_len - start + now
    };
    let duration = ((raw / snap_steps).round() * snap_steps)
        .max(snap_steps)
        .min(pat_len - start)
        .max(0.5);
    let id = project.alloc_id();
    let Some(data) = project
        .active_pattern_mut()
        .and_then(|p| p.channels.get_mut(channel_id))
    else {
        return None;
    };
    data.notes.push(NoteEvent {
        id,
        pitch,
        start_step: start,
        duration_steps: duration,
        velocity,
        pan: 0.0,
        slide: false,
    });
    Some(id)
}

/// Los atajos (Ctrl/Alt + letra) no deben tocar notas en el teclado-piano
pub fn piano_press_allowed(ctrl: bool, alt: bool) -> bool {
    !ctrl && !alt
}

fn age_label(seconds: u64) -> String {
    match seconds {
        0..=59 => "Hace menos de 1 minuto".into(),
        60..=3599 => format!("Hace {} min", seconds / 60),
        3600..=86399 => format!("Hace {} h {} min", seconds / 3600, seconds % 3600 / 60),
        _ => format!("Hace {} días", seconds / 86400),
    }
}


/// Menú de la barra superior: texto plano sin marco; solo se resalta al pasar el ratón o al abrirlo
fn flat_menu(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    ui.scope(|ui| {
        let hover = Color32::from_rgb(66, 78, 92);
        let widgets = &mut ui.style_mut().visuals.widgets;
        for w in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
            w.bg_stroke = Stroke::NONE;
            w.weak_bg_fill = Color32::TRANSPARENT;
            w.bg_fill = Color32::TRANSPARENT;
        }
        for w in [&mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
            w.weak_bg_fill = hover;
            w.bg_fill = hover;
        }
        ui.style_mut().spacing.button_padding = Vec2::new(7.0, 3.0);
        let button = ui.menu_button(RichText::new(title).size(11.5), add_contents).response;
        // Como en cualquier barra de menús: con uno abierto, basta pasar el ratón por otro para abrirlo
        let ctx = ui.ctx().clone();
        let me = egui::Popup::default_response_id(&button);
        let key = egui::Id::new("menu_bar_open");
        if egui::Popup::is_id_open(&ctx, me) {
            ctx.data_mut(|d| d.insert_temp(key, me));
        } else if button.hovered() {
            let open: Option<egui::Id> = ctx.data(|d| d.get_temp(key));
            if let Some(other) = open.filter(|o| *o != me && egui::Popup::is_id_open(&ctx, *o)) {
                egui::Popup::close_id(&ctx, other);
                egui::Popup::open_id(&ctx, me);
                ctx.data_mut(|d| d.insert_temp(key, me));
            }
        }
    });
}

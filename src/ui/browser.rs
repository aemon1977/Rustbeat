use crate::audio::{AudioCommand, AudioEngineHandle};
use crate::model::{DrumType, EffectType, MixerEffect, ProjectState, SynthParams};
use crate::ui::theme::{
    BG_PANEL, BG_PANEL_DARK, BG_WELL, BORDER_DARK, FL_ORANGE, TEXT_DIM, TEXT_MAIN, rgb,
};
use crate::ui::icons::{BIcon, add_button, flat_icon_button, inline_icon, paint_icon};
use egui::{Color32, RichText, Stroke};
use std::sync::Arc;

pub fn draw_browser(
    ctx: &egui::Context,
    project: &mut ProjectState,
    audio: &AudioEngineHandle,
    search: &mut String,
    hint: &mut String,
    sync_needed: &mut bool,
    folders: &mut Vec<std::path::PathBuf>,
) {
    let default_width = (ctx.content_rect().width() * 0.075).clamp(220.0, 300.0);
    egui::SidePanel::left("fl_browser")
        .resizable(true)
        .default_width(default_width)
        .min_width(180.0)
        .max_width(340.0)
        .frame(
            egui::Frame::new()
                .fill(BG_PANEL_DARK)
                .inner_margin(egui::Margin::same(6))
                .stroke(Stroke::new(1.0_f32, BORDER_DARK)),
        )
        .show(ctx, |ui| {
            // Barra superior del Explorador, con sus iconos: atrás / adelante entre pestañas y recargar
            let tab_id = egui::Id::new("browser_tab");
            let mut tab: u8 = ui.ctx().data(|d| d.get_temp(tab_id)).unwrap_or(0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if flat_icon_button(ui, BIcon::Back, 22.0, TEXT_DIM, Color32::WHITE).on_hover_text("Pestaña anterior").clicked() {
                    tab = (tab + 4) % 5;
                }
                if flat_icon_button(ui, BIcon::Forward, 22.0, TEXT_DIM, Color32::WHITE).on_hover_text("Pestaña siguiente").clicked() {
                    tab = (tab + 1) % 5;
                }
                if flat_icon_button(ui, BIcon::Refresh, 22.0, TEXT_DIM, Color32::WHITE).on_hover_text("Volver a leer las carpetas y los plugins").clicked() {
                    crate::ui::plugins::rescan(ui.ctx());
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("browser_refresh"), std::time::Instant::now()));
                }
                ui.add_space(6.0);
                ui.label(RichText::new("Explorador").size(11.0).color(TEXT_DIM));
            });
            ui.add_space(4.0);
            // Pestañas como en FL: TODO · PROYECTO · PLUGINS · SONIDOS
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (n, name) in ["TODO", "PROYECTO", "PLUGINS", "SONIDOS", ""].into_iter().enumerate() {
                    let active = tab == n as u8;
                    let ink = if active { FL_ORANGE } else { TEXT_DIM };
                    let r = if name.is_empty() {
                        // última pestaña: favoritos, con una estrella dibujada
                        let (rect, r) = ui.allocate_exact_size(egui::vec2(24.0, 20.0), egui::Sense::click());
                        paint_icon(ui.painter(), rect.center(), BIcon::Star(active), ink);
                        r
                    } else {
                        ui.add(egui::Button::new(RichText::new(name).size(10.5).strong().color(ink)).frame(false))
                    };
                    if active {
                        ui.painter().rect_stroke(r.rect.expand2(egui::vec2(2.0, 1.0)), 3, Stroke::new(1.2_f32, FL_ORANGE), egui::StrokeKind::Inside);
                    }
                    if r.clicked() {
                        tab = n as u8;
                    }
                }
            });
            ui.ctx().data_mut(|d| d.insert_temp(tab_id, tab));
            ui.add_space(4.0);
            let field = ui.add(
                egui::TextEdit::singleline(search)
                    .hint_text("Buscar sonidos, sintes, FX...")
                    .margin(egui::Margin { left: 24, right: 6, top: 4, bottom: 4 })
                    .desired_width(f32::INFINITY),
            );
            paint_icon(ui.painter(), field.rect.left_center() + egui::vec2(13.0, 0.0), BIcon::Search, TEXT_DIM);
            ui.add_space(4.0);

            let q = search.trim().to_lowercase();

            // barra fija a un lado: la flotante tapaba los botones «+»
            ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
            egui::ScrollArea::vertical()
                .max_height((ui.available_height() - 140.0).max(100.0))
                .show(ui, |ui| {
                if tab == 0 || tab == 3 {
                section(ui, "sec_carpetas", BIcon::Folder, "Mis carpetas de sonidos", true, |ui| {
                        if ui.button("+ Añadir carpeta...").clicked() {
                            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                if !folders.contains(&folder) {
                                    folders.push(folder);
                                    crate::files::save_folders(&crate::files::config_dir(), folders);
                                }
                            }
                        }
                        let mut remove = None;
                        for (i, folder) in folders.iter().enumerate() {
                            let response = folder_tree(ui, folder, &q, project, audio, hint, sync_needed);
                            response.context_menu(|ui| {
                                if ui.button("Quitar del Explorador").clicked() {
                                    remove = Some(i);
                                    ui.close();
                                }
                            });
                        }
                        if let Some(i) = remove {
                            folders.remove(i);
                            crate::files::save_folders(&crate::files::config_dir(), folders);
                        }
                    });
                }

                if tab == 4 {
                    let favs = favorites(ui.ctx());
                    if favs.is_empty() {
                        ui.label(RichText::new("Pulsa la estrella junto a un sonido para guardarlo aquí.").size(10.0).color(TEXT_DIM));
                    }
                    for path in favs.iter().filter(|p| {
                        q.is_empty() || p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains(&q))
                    }) {
                        let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        sound_row(ui, path, &file, project, audio, hint, sync_needed);
                    }
                }

                // BATERÍA Y PERCUSIÓN
                if tab == 0 || tab == 3 {
                section(ui, "sec_bateria", BIcon::Drum, "Batería y Percusión", true, |ui| {
                    for drum in DrumType::ALL {
                        let label = drum.label();
                        if !q.is_empty() && !label.to_lowercase().contains(&q) {
                            continue;
                        }
                        ui.horizontal(|ui| {
                            let dot_col = rgb(drum.default_color());
                            inline_icon(ui, BIcon::Drum, dot_col);
                            let item =
                                ui.selectable_label(false, RichText::new(label).size(11.5));
                            if item.clicked() {
                                audio.send(AudioCommand::PreviewDrum(drum));
                                *hint = format!("Preescucha: {label} (Pulsa + para añadir)");
                            }
                            if item.double_clicked() {
                                project.add_channel_drum(drum);
                                *sync_needed = true;
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if add_button(ui)
                                        .on_hover_text("Añadir al Channel Rack")
                                        .clicked()
                                    {
                                        project.add_channel_drum(drum);
                                        *sync_needed = true;
                                    }
                                },
                            );
                        });
                    }
                });
                }

                // SINTETIZADORES 3xOSC
                if tab == 0 || tab == 2 {
                section(ui, "sec_sintes", BIcon::Keys, "Sintetizadores 3xOsc", true, |ui| {
                    for preset in SynthParams::PRESETS {
                        if !q.is_empty() && !preset.to_lowercase().contains(&q) {
                            continue;
                        }
                        ui.horizontal(|ui| {
                            inline_icon(ui, BIcon::Keys, Color32::from_rgb(185, 125, 230));
                            let item =
                                ui.selectable_label(false, RichText::new(preset).size(11.5));
                            if item.clicked() {
                                let sp = SynthParams::preset(preset);
                                audio.send(AudioCommand::PreviewSynthNoteOn {
                                    params: sp,
                                    note: 60,
                                    velocity: 0.85,
                                });
                                *hint = format!("Preescucha Sinte: {preset} (Pulsa + para añadir)");
                            }
                            if item.double_clicked() {
                                project.add_channel_synth(preset);
                                *sync_needed = true;
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if add_button(ui)
                                        .on_hover_text("Añadir sintetizador al Channel Rack")
                                        .clicked()
                                    {
                                        project.add_channel_synth(preset);
                                        *sync_needed = true;
                                    }
                                },
                            );
                        });
                    }
                });
                }

                if tab == 0 || tab == 2 {
                section(ui, "sec_fm", BIcon::Wave, "Sinte FM (4 operadores)", false, |ui| {
                        for preset in crate::fm::FmParams::PRESETS {
                            if !q.is_empty() && !preset.to_lowercase().contains(&q) {
                                continue;
                            }
                            ui.horizontal(|ui| {
                                inline_icon(ui, BIcon::Wave, Color32::from_rgb(96, 204, 182));
                                ui.label(RichText::new(preset).size(11.5));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if add_button(ui)
                                        .on_hover_text("Añadir al Channel Rack").clicked() {
                                        project.add_channel_fm(preset);
                                        *sync_needed = true;
                                    }
                                });
                            });
                        }
                    });
                }

                if tab == 0 || tab == 2 {
                section(ui, "sec_clap", BIcon::Plug, "Instrumentos CLAP / VST3", false, |ui| {
                        let list = crate::ui::plugins::installed(ui.ctx());
                        if ui.small_button("Volver a buscar").clicked() {
                            crate::ui::plugins::rescan(ui.ctx());
                        }
                        if !list.iter().any(|p| p.instrument) {
                            ui.label(RichText::new("No hay instrumentos CLAP / VST3 instalados").size(10.0).color(TEXT_DIM));
                        }
                        for info in list.iter().filter(|p| p.instrument && (q.is_empty() || p.name.to_lowercase().contains(&q))) {
                            ui.horizontal(|ui| {
                                inline_icon(ui, BIcon::Plug, Color32::from_rgb(104, 156, 230));
                                ui.label(RichText::new(&info.name).size(11.5));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if add_button(ui)
                                        .on_hover_text("Añadir al Channel Rack").clicked() {
                                        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("plugin_request"), info.clone()));
                                    }
                                });
                            });
                        }
                    });
                }

                // MUESTRAS WAV
                if tab == 0 || tab == 1 {
                section(ui, "sec_muestras", BIcon::Sample, "Muestras de Audio", true, |ui| {
                    if ui
                        .add_sized(
                            [ui.available_width(), 22.0],
                            egui::Button::new(
                                RichText::new("+ Importar audio...").size(11.0),
                            )
                            .fill(BG_PANEL),
                        )
                        .clicked()
                    {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Audio", &crate::formats::AUDIO_EXTENSIONS)
                            .pick_file()
                        {
                            match crate::formats::load_audio(&path) {
                                Ok(buf) => {
                                    let id = format!("smp_{}", project.alloc_id());
                                    project.add_channel_sampler(id, Arc::new(buf));
                                    *sync_needed = true;
                                    *hint = format!("Muestra cargada: {}", path.display());
                                }
                                Err(e) => {
                                    *hint = format!("Error de audio: {e}");
                                }
                            }
                        }
                    }

                    let sample_list: Vec<(String, String)> = project
                        .samples
                        .iter()
                        .map(|(id, s)| (id.clone(), s.name.clone()))
                        .collect();
                    if sample_list.is_empty() {
                        ui.label(
                            RichText::new("Sin audios importados aún")
                                .size(10.5)
                                .color(TEXT_DIM),
                        );
                    } else {
                        for (sid, sname) in sample_list {
                            if !q.is_empty() && !sname.to_lowercase().contains(&q) {
                                continue;
                            }
                            ui.horizontal(|ui| {
                                inline_icon(ui, BIcon::Sample, Color32::from_rgb(110, 210, 140));
                                ui.label(RichText::new(&sname).size(11.0).color(TEXT_MAIN));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .small_button("Lista")
                                            .on_hover_text("Colocar como clip de audio en la Playlist (en el cabezal)")
                                            .clicked()
                                        {
                                            let start = project.bar_start(audio.telemetry.playhead_step());
                                            let mixer = project.selected_mixer_track;
                                            if project.add_audio_clip(&sid, start, mixer) {
                                                project.loop_mode = crate::model::LoopMode::Song;
                                                *sync_needed = true;
                                                *hint = "Clip de audio colocado en la Playlist".into();
                                            }
                                        }
                                        if add_button(ui)
                                        .on_hover_text("Añadir al Channel Rack").clicked() {
                                            if let Some(buf) = project.samples.get(&sid).cloned() {
                                                project.add_channel_sampler(sid, buf);
                                                *sync_needed = true;
                                            }
                                        }
                                    },
                                );
                            });
                        }
                    }
                });
                }

                // EFECTOS DEL MEZCLADOR
                if tab == 0 || tab == 2 {
                section(ui, "sec_efectos", BIcon::Effect, "Efectos del Mezclador", true, |ui| {
                    let target_tr = project.selected_mixer_track;
                    let target_label = if target_tr == 0 {
                        "Maestro".into()
                    } else {
                        format!("Inserción {target_tr}")
                    };
                    ui.label(
                        RichText::new(format!("Destino: {target_label}"))
                            .size(10.0)
                            .color(TEXT_DIM),
                    );
                    for fx_type in EffectType::ALL {
                        let label = fx_type.label();
                        if !q.is_empty() && !label.to_lowercase().contains(&q) {
                            continue;
                        }
                        ui.horizontal(|ui| {
                            inline_icon(ui, BIcon::Effect, Color32::from_rgb(235, 165, 65));
                            ui.label(RichText::new(label).size(11.0));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if add_button(ui)
                                        .on_hover_text("Insertar en la pista de Mixer seleccionada")
                                        .clicked()
                                    {
                                        let fx_id = project.alloc_id();
                                        if let Some(tr) = project.mixer_tracks.get_mut(target_tr) {
                                            if tr.effects.len() < 10 {
                                                tr.effects.push(MixerEffect::new(fx_id, fx_type));
                                                *sync_needed = true;
                                            }
                                        }
                                    }
                                },
                            );
                        });
                    }
                });
                }

                // PROYECTOS DEMO
                if tab == 0 || tab == 1 {
                section(ui, "sec_demos", BIcon::Document, "Proyectos de Demostración", false, |ui| {
                    for name in ["Trap Demo 140", "Synthwave 118", "House 126", "Vacío"] {
                        if ui.selectable_label(false, name).clicked() {
                            // la aplicación pregunta antes si hay cambios sin guardar
                            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("preset_request"), name));
                        }
                    }
                });
                }
            });

            // Pie de ayuda rápida
            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                egui::Frame::new()
                    .fill(BG_WELL)
                    .stroke(Stroke::new(1.0_f32, BORDER_DARK))
                    .corner_radius(3)
                    .inner_margin(egui::Margin::same(5))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Consejos: Clic derecho borra pasos/notas/clips.\nDoble clic en knobs o faders los restablece.")
                                .size(10.0)
                                .color(TEXT_DIM),
                        );
                    });
                preview_player(ui, audio);
            });
        });
}

/// Muestra elegida en el Explorador, con su onda reducida para dibujarla
#[derive(Clone)]
struct PreviewSel {
    name: String,
    buf: Arc<crate::model::SampleBuffer>,
    started: std::time::Instant,
    peaks: Vec<f32>,
}

impl PreviewSel {
    fn new(path: &std::path::Path, buf: Arc<crate::model::SampleBuffer>) -> Self {
        let n = 160;
        let len = buf.left.len().max(1);
        let peaks = (0..n)
            .map(|i| {
                let (a, b) = (i * len / n, ((i + 1) * len / n).max(i * len / n + 1));
                buf.left.get(a..b.min(buf.left.len())).unwrap_or(&[]).iter().fold(0.0_f32, |m, s| m.max(s.abs()))
            })
            .collect();
        Self {
            name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            buf,
            started: std::time::Instant::now(),
            peaks,
        }
    }
}

/// Reproductor de vista previa al pie del Explorador: nombre, onda con cursor, ▶/■ y volumen
fn preview_player(ui: &mut egui::Ui, audio: &AudioEngineHandle) {
    let ctx = ui.ctx().clone();
    let (sel_id, vol_id) = (egui::Id::new("preview_sel"), egui::Id::new("preview_vol"));
    let sel: Option<PreviewSel> = ctx.data(|d| d.get_temp(sel_id));
    let mut vol: f32 = ctx.data(|d| d.get_temp(vol_id)).unwrap_or(0.8);
    egui::Frame::new()
        .fill(BG_WELL)
        .stroke(Stroke::new(1.0_f32, BORDER_DARK))
        .corner_radius(3)
        .inner_margin(egui::Margin::same(5))
        .show(ui, |ui| {
            ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            let name = sel.as_ref().map_or("Elige una muestra para escucharla", |s| s.name.as_str());
            ui.label(RichText::new(name).size(10.5).color(TEXT_DIM));
            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, 2, BG_PANEL_DARK);
            let mut playing = false;
            if let Some(s) = &sel {
                let dur = s.buf.left.len() as f32 / s.buf.sample_rate.max(1) as f32;
                let t = s.started.elapsed().as_secs_f32();
                playing = t < dur;
                let mid = rect.center().y;
                for (i, p) in s.peaks.iter().enumerate() {
                    let x = rect.left() + (i as f32 + 0.5) / s.peaks.len() as f32 * rect.width();
                    let h = p * rect.height() * 0.5;
                    ui.painter().line_segment(
                        [egui::pos2(x, mid - h), egui::pos2(x, mid + h)],
                        Stroke::new(1.0_f32, FL_ORANGE),
                    );
                }
                if playing {
                    let x = rect.left() + t / dur * rect.width();
                    ui.painter().line_segment(
                        [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                        Stroke::new(1.5_f32, egui::Color32::WHITE),
                    );
                    ctx.request_repaint();
                }
            }
            ui.horizontal(|ui| {
                if flat_icon_button(ui, BIcon::Play, 22.0, if sel.is_some() { Color32::WHITE } else { TEXT_DIM }, FL_ORANGE).on_hover_text("Reproducir").clicked() && sel.is_some() {
                    if let Some(mut s) = sel.clone() {
                        s.started = std::time::Instant::now();
                        let _ = audio.tx.send(AudioCommand::PreviewSample(s.buf.clone()));
                        ctx.data_mut(|d| d.insert_temp(sel_id, s));
                    }
                }
                if flat_icon_button(ui, BIcon::Stop, 22.0, if playing { Color32::WHITE } else { TEXT_DIM }, FL_ORANGE).on_hover_text("Parar").clicked() && playing {
                    let _ = audio.tx.send(AudioCommand::PreviewStop);
                    ctx.data_mut(|d| {
                        if let Some(mut s) = d.get_temp::<PreviewSel>(sel_id) {
                            s.started -= std::time::Duration::from_secs(3600);
                            d.insert_temp(sel_id, s);
                        }
                    });
                }
                inline_icon(ui, BIcon::Speaker, TEXT_DIM);
                if ui.add(egui::Slider::new(&mut vol, 0.0..=1.0).show_value(false)).changed() {
                    let _ = audio.tx.send(AudioCommand::PreviewVolume(vol));
                    ctx.data_mut(|d| d.insert_temp(vol_id, vol));
                }
            });
            });
        });
}

/// El disco solo se lee para las carpetas desplegadas
#[allow(clippy::too_many_arguments)]
fn folder_tree(
    ui: &mut egui::Ui,
    folder: &std::path::Path,
    search: &str,
    project: &mut ProjectState,
    audio: &AudioEngineHandle,
    hint: &mut String,
    sync_needed: &mut bool,
) -> egui::Response {
    let name = folder.file_name().map_or_else(
        || folder.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    egui::CollapsingHeader::new(RichText::new(name).size(11.0))
        .id_salt(folder)
        .show(ui, |ui| {
            let listing = cached_listing(ui.ctx(), folder);
            let (subfolders, sounds) = &*listing;
            for sub in subfolders {
                folder_tree(ui, sub, search, project, audio, hint, sync_needed);
            }
            for path in sounds.iter().take(500) {
                let file = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if !search.is_empty() && !file.to_lowercase().contains(search) {
                    continue;
                }
                sound_row(ui, path, &file, project, audio, hint, sync_needed);
            }
            if subfolders.is_empty() && sounds.is_empty() {
                ui.label(RichText::new("Sin audios").size(10.0).color(TEXT_DIM));
            }
        })
        .header_response
}

type Listing = Arc<(Vec<std::path::PathBuf>, Vec<std::path::PathBuf>)>;

/// El listado se guarda 2 s: sin esto el disco se leería en cada fotograma
fn cached_listing(ctx: &egui::Context, folder: &std::path::Path) -> Listing {
    let id = egui::Id::new(("listado", folder));
    if let Some((when, listing)) = ctx.data(|d| d.get_temp::<(std::time::Instant, Listing)>(id)) {
        if when.elapsed().as_secs() < 2 {
            return listing;
        }
    }
    let listing: Listing = Arc::new(crate::files::list_sounds(folder));
    ctx.data_mut(|d| d.insert_temp(id, (std::time::Instant::now(), listing.clone())));
    listing
}

/// Fila de un audio del Explorador: ★ favorito, + al rack, clic para escuchar
fn sound_row(
    ui: &mut egui::Ui,
    path: &std::path::PathBuf,
    file: &str,
    _project: &mut ProjectState,
    audio: &AudioEngineHandle,
    hint: &mut String,
    _sync_needed: &mut bool,
) {
    ui.horizontal(|ui| {
        star_button(ui, path);
        if add_button(ui)
                                        .on_hover_text("Añadir al Channel Rack")
            .clicked()
        {
            crate::formats::load_audio_async(path.clone(), ui.ctx().clone());
            *hint = format!("Cargando {file}…");
        }
        if ui
            .selectable_label(false, RichText::new(file).size(10.5))
            .on_hover_text("Clic: escuchar")
            .clicked()
        {
            // decodificar fuera del hilo de la interfaz
            let (path, tx, ctx) = (path.clone(), audio.tx.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                if let Ok(buf) = crate::formats::load_audio(&path) {
                    let buf = Arc::new(buf);
                    let sel = PreviewSel::new(&path, buf.clone());
                    let _ = tx.send(AudioCommand::PreviewSample(buf));
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("preview_sel"), sel));
                    ctx.request_repaint();
                }
            });
        }
    });
}

fn favorites(ctx: &egui::Context) -> Vec<std::path::PathBuf> {
    let id = egui::Id::new("favs");
    if let Some(v) = ctx.data(|d| d.get_temp::<Vec<std::path::PathBuf>>(id)) {
        return v;
    }
    let v: Vec<std::path::PathBuf> = std::fs::read_to_string(crate::files::config_dir().join("favoritos.txt"))
        .unwrap_or_default()
        .lines()
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_file())
        .collect();
    ctx.data_mut(|d| d.insert_temp(id, v.clone()));
    v
}

fn star_button(ui: &mut egui::Ui, path: &std::path::PathBuf) {
    let mut favs = favorites(ui.ctx());
    let on = favs.contains(path);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
    paint_icon(ui.painter(), rect.center(), BIcon::Star(on), if on { FL_ORANGE } else if response.hovered() { Color32::WHITE } else { TEXT_DIM });
    if response.on_hover_text("Favorito").clicked() {
        if on {
            favs.retain(|p| p != path);
        } else {
            favs.push(path.clone());
        }
        let text: String = favs.iter().map(|p| format!("{}\n", p.display())).collect();
        let dir = crate::files::config_dir();
        let _ = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join("favoritos.txt"), text));
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("favs"), favs));
    }
}

/// Cabecera plegable como las del Explorador de FL: flecha, icono y nombre; el estado se recuerda
fn section(ui: &mut egui::Ui, id: &str, icon: BIcon, title: &str, default_open: bool, body: impl FnOnce(&mut egui::Ui)) {
    let key = egui::Id::new(("browser_section", id));
    let open: bool = ui.ctx().data(|d| d.get_temp(key)).unwrap_or(default_open);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), egui::Sense::click());
    let ink = if response.hovered() { Color32::WHITE } else { TEXT_MAIN };
    paint_icon(ui.painter(), rect.left_center() + egui::vec2(6.0, 0.0), BIcon::Chevron(open), TEXT_DIM);
    paint_icon(ui.painter(), rect.left_center() + egui::vec2(24.0, 0.0), icon, ink);
    ui.painter().text(
        rect.left_center() + egui::vec2(38.0, 0.0),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(11.5),
        ink,
    );
    let open = if response.clicked() { !open } else { open };
    ui.ctx().data_mut(|d| d.insert_temp(key, open));
    if open {
        ui.indent(key, body);
    }
}

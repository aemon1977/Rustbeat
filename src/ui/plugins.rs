//! Piezas de interfaz comunes a efectos e instrumentos CLAP.
use crate::clap_host::{PluginInfo, Target};
use crate::model::PluginRef;
use crate::ui::theme::TEXT_DIM;
use crate::ui::winbar::WinBarExt;
use egui::RichText;
use std::sync::Arc;

type List = Arc<Vec<PluginInfo>>;

fn list_id() -> egui::Id {
    egui::Id::new("plugin_list")
}

/// Plugins instalados; se buscan la primera vez que hacen falta
pub fn installed(ctx: &egui::Context) -> List {
    if let Some(list) = ctx.data(|d| d.get_temp::<List>(list_id())) {
        return list;
    }
    let mut found = crate::clap_host::scan();
    found.extend(crate::vst3_fx::scan());
    let list: List = Arc::new(found);
    ctx.data_mut(|d| d.insert_temp(list_id(), list.clone()));
    list
}

pub fn rescan(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<List>(list_id()));
}

/// Controles genéricos de los parámetros del plugin
pub fn params(
    ui: &mut egui::Ui,
    plugin: &mut PluginRef,
    height: f32,
    target: Target,
    mixer_track: Option<usize>,
) -> bool {
    let mut changed = false;
    if ui
        .button(RichText::new("Abrir ventana del plugin").size(10.5))
        .on_hover_text("Interfaz propia del plugin (si la tiene)")
        .clicked()
    {
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                egui::Id::new("gui_request"),
                (target.clone(), plugin.name.clone()),
            )
        });
    }
    ui.label(
        RichText::new("Controles genéricos")
            .size(9.0)
            .color(TEXT_DIM),
    );
    egui::ScrollArea::vertical()
        .id_salt(("plugin_params", &plugin.id))
        .max_height(height)
        .show(ui, |ui| {
            if plugin.params.is_empty() {
                ui.label("Este plugin no ofrece controles");
            }
            for param in &mut plugin.params {
                ui.label(RichText::new(&param.name).size(9.5).color(TEXT_DIM));
                let range = param.min..=param.max.max(param.min + f64::EPSILON);
                let slider = egui::Slider::new(&mut param.value, range);
                let slider = if param.stepped {
                    slider.integer()
                } else {
                    slider
                };
                let response = ui.add(slider);
                changed |= response.changed();
                let auto = match &target {
                    Target::Instrument(channel_id, _) => {
                        crate::model::AutoTarget::InstrumentParam {
                            channel_id: channel_id.clone(),
                            param_id: param.id,
                        }
                    }
                    Target::Effect(fx_id, _) => crate::model::AutoTarget::PluginFxParam {
                        track: mixer_track.unwrap_or(0),
                        fx_id: *fx_id,
                        param_id: param.id,
                    },
                };
                crate::ui::theme::control_menu(ui, &response, auto);
            }
        });
    changed
}

pub enum PickerChoice {
    External(PluginInfo),
    Synth(&'static str),
    Drum(crate::model::DrumType),
    Fm(&'static str),
    Effect(crate::model::EffectType),
}

/// Selector común de generadores y efectos, accesible con F8.
pub fn picker(ctx: &egui::Context, open: &mut bool) -> Option<PickerChoice> {
    if !*open {
        return None;
    }
    let mut query = ctx
        .data(|d| d.get_temp::<String>(egui::Id::new("picker_search")))
        .unwrap_or_default();
    let mut chosen = None;
    let mut wb_close = false;
    egui::Window::new("Selector de plugins — F8").open(open).default_size(egui::vec2(620.0,480.0)).fl_bar(ctx, "fl_win_plugin_picker").show(ctx,|ui| {
        let wb = crate::ui::winbar::bar_ex(ui, "fl_win_plugin_picker", &"Selector de plugins — F8", true);
        if wb.close { wb_close = true; }
        if wb.minimized { return; }
        ui.horizontal(|ui| {
            ui.label("Buscar");
            ui.text_edit_singleline(&mut query);
            if ui.button("Volver a buscar plugins").clicked() {rescan(ctx);}
        });
        let q=query.to_lowercase();
        egui::ScrollArea::vertical().max_height(600.0).show(ui,|ui| {
            ui.heading("Instrumentos internos");
            ui.horizontal_wrapped(|ui| {
                for name in crate::model::SynthParams::PRESETS {
                    if (q.is_empty() || name.to_lowercase().contains(&q)) && ui.button(name).clicked() {chosen=Some(PickerChoice::Synth(name));}
                }
                for name in crate::fm::FmParams::PRESETS {
                    if (q.is_empty() || name.to_lowercase().contains(&q)) && ui.button(name).clicked() {chosen=Some(PickerChoice::Fm(name));}
                }
                for drum in crate::model::DrumType::ALL {
                    if (q.is_empty() || drum.label().to_lowercase().contains(&q)) && ui.button(drum.label()).clicked() {chosen=Some(PickerChoice::Drum(drum));}
                }
            });
            let list=installed(ctx);
            ui.separator(); ui.heading("Instrumentos CLAP / VST3");
            ui.horizontal_wrapped(|ui| {
                for info in list.iter().filter(|p|p.instrument && (q.is_empty() || p.name.to_lowercase().contains(&q))) {
                    if ui.button(&info.name).on_hover_text(info.path.display().to_string()).clicked() {chosen=Some(PickerChoice::External(info.clone()));}
                }
            });
            ui.separator(); ui.heading("Efectos internos");
            ui.horizontal_wrapped(|ui| {
                for effect in crate::model::EffectType::ALL.into_iter().filter(|e|*e!=crate::model::EffectType::Clap) {
                    if (q.is_empty() || effect.label().to_lowercase().contains(&q)) && ui.button(effect.label()).clicked() {chosen=Some(PickerChoice::Effect(effect));}
                }
            });
            ui.separator(); ui.heading("Efectos CLAP / VST3");
            ui.horizontal_wrapped(|ui| {
                for info in list.iter().filter(|p|!p.instrument && (q.is_empty() || p.name.to_lowercase().contains(&q))) {
                    if ui.button(&info.name).on_hover_text(info.path.display().to_string()).clicked() {chosen=Some(PickerChoice::External(info.clone()));}
                }
            });
            ui.separator(); ui.label("Los instrumentos se añaden al Channel Rack; los efectos, a la inserción seleccionada.");
        });
    });
    if wb_close { *open = false; }
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("picker_search"), query));
    if chosen.is_some() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        *open = false;
    }
    chosen
}

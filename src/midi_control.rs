//! Enlaces de controles físicos y grabación de automatización en la Playlist.
use crate::model::{AutoTarget, ClipKind, ProjectState};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MidiBinding {
    pub channel: u8,
    pub controller: u8,
    pub target: AutoTarget,
    #[serde(default)]
    pub inverted: bool,
    #[serde(default)]
    pub min: f32,
    #[serde(default = "one")]
    pub max: f32,
    /// Si es `Some`, el vínculo es a este NRPN (14 bits) y `controller` no se usa
    #[serde(default)]
    pub nrpn: Option<u16>,
}

/// Origen de un valor MIDI vinculable
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiSource {
    Cc(u8),
    Nrpn(u16),
}

impl MidiBinding {
    pub fn matches(&self, channel: u8, source: MidiSource) -> bool {
        self.channel == channel
            && match source {
                MidiSource::Cc(controller) => self.nrpn.is_none() && self.controller == controller,
                MidiSource::Nrpn(number) => self.nrpn == Some(number),
            }
    }
}

/// Controladores que forman parte del protocolo RPN/NRPN: no se pueden aprender como un CC suelto
pub fn is_param_protocol_cc(controller: u8) -> bool {
    matches!(controller, 6 | 38 | 98..=101)
}
fn one() -> f32 {
    1.0
}

impl MidiBinding {
    pub fn new(channel: u8, controller: u8, target: AutoTarget) -> Self {
        Self {
            channel,
            controller,
            target,
            inverted: false,
            min: 0.0,
            max: 1.0,
            nrpn: None,
        }
    }
    #[cfg(test)]
    pub fn normalized(&self, value: u8) -> f32 {
        self.normalized_fraction(value.min(127) as f32 / 127.0)
    }
    /// Igual que `normalized`, partiendo de un valor ya en 0..1 (7 o 14 bits).
    pub fn normalized_fraction(&self, v: f32) -> f32 {
        let v = v.clamp(0.0, 1.0);
        let v = if self.inverted { 1.0 - v } else { v };
        (self.min + (self.max - self.min) * v).clamp(0.0, 1.0)
    }
}

impl ProjectState {
    pub fn bind_midi(&mut self, channel: u8, controller: u8, target: AutoTarget) {
        if channel > 15 || controller > 127 {
            return;
        }
        self.midi_bindings.retain(|b| b.target != target);
        self.midi_bindings
            .push(MidiBinding::new(channel, controller, target));
    }
    pub fn bind_nrpn(&mut self, channel: u8, number: u16, target: AutoTarget) {
        if channel > 15 || number > 16383 {
            return;
        }
        self.midi_bindings.retain(|b| b.target != target);
        let mut binding = MidiBinding::new(channel, 0, target);
        binding.nrpn = Some(number);
        self.midi_bindings.push(binding);
    }
    pub fn unbind_midi(&mut self, target: &AutoTarget) {
        self.midi_bindings.retain(|b| &b.target != target);
    }
    #[cfg(test)]
    pub fn apply_midi_cc(&mut self, channel: u8, controller: u8, value: u8) -> bool {
        self.apply_midi_cc_fraction(channel, controller, value.min(127) as f32 / 127.0)
    }
    #[cfg(test)]
    pub fn apply_midi_cc_fraction(&mut self, channel: u8, controller: u8, fraction: f32) -> bool {
        self.apply_midi_source(channel, MidiSource::Cc(controller), fraction)
    }
    /// Sin "pickup": solo queda para los tests que no les interesa (ver `apply_midi_source_with_pickup`,
    /// que es lo que usa de verdad el motor de audio).
    #[cfg(test)]
    pub fn apply_midi_source(&mut self, channel: u8, source: MidiSource, fraction: f32) -> bool {
        let mut matched = false;
        for i in 0..self.midi_bindings.len() {
            let binding = &self.midi_bindings[i];
            if !binding.matches(channel, source) {
                continue;
            }
            let target = binding.target.clone();
            let normalized = binding.normalized_fraction(fraction);
            if self.automation_read(&target).is_some() {
                self.automation_write(&target, normalized);
                matched = true;
            }
        }
        matched
    }
    /// Como `apply_midi_source`, pero para un único objetivo ya resuelto (p. ej. con el "pickup"
    /// de `midi_control_events`, que decide binding a binding si toca aplicar o no).
    pub fn apply_binding(&mut self, target: &AutoTarget, normalized: f32) -> bool {
        if self.automation_read(target).is_some() {
            self.automation_write(target, normalized);
            true
        } else {
            false
        }
    }

    /// `automation_read` devuelve el valor normalizado 0..1 para parámetros de plugin, pero el
    /// valor crudo (p. ej. volumen 0..1.25, tempo 40..240) para todo lo demás: hay que
    /// normalizarlo con el mismo rango para comparar (ver `ProjectState::add_automation_clip`,
    /// que hace exactamente esto). Para un parámetro de plugin `target.range()` es (0.0, 1.0), así
    /// que la cuenta no le cambia nada.
    fn normalize_for_range(target: &AutoTarget, raw: f32) -> f32 {
        let (min, max) = target.range();
        ((raw - min) / (max - min).max(f32::EPSILON)).clamp(0.0, 1.0)
    }

    /// Sin tocar nada, dice si el pickup dejaría pasar `normalized` para `target` ahora mismo (ver
    /// `apply_binding_with_pickup`); para poder decidir si grabar un valor en la automatización
    /// ANTES de escribirlo de verdad (`add_automation_clip` arranca el clip en el valor previo).
    pub fn pickup_allows(&mut self, target: &AutoTarget, normalized: f32, pickup: bool, caught_up: &[(AutoTarget, f32)]) -> bool {
        if !pickup {
            return true;
        }
        let Some(current) = self.automation_read(target) else {
            return false;
        };
        let current = Self::normalize_for_range(target, current);
        let still_caught = caught_up.iter().any(|(t, written)| t == target && (written - current).abs() <= 1e-4);
        still_caught || pickup_reached(current, normalized)
    }

    /// Como `apply_binding`, pero con "pickup" (ver `pickup_allows`/`pickup_reached`): no hace
    /// nada hasta que el control físico coincide con el valor actual del parámetro, para no dar un
    /// salto brusco al empezar a moverlo. `caught_up` guarda, por objetivo, el último valor
    /// normalizado que esta función escribió; mientras el valor leído siga siendo ese (nadie más
    /// lo ha tocado desde entonces, ni automatización ni otro control), se considera que sigue
    /// "enganchado" y no hace falta volver a acercarse. En cuanto algo externo lo cambia, se
    /// rearma solo. Devuelve si de verdad llegó a escribir el valor (no si solo existía el vínculo).
    pub fn apply_binding_with_pickup(
        &mut self,
        target: &AutoTarget,
        normalized: f32,
        pickup: bool,
        caught_up: &mut Vec<(AutoTarget, f32)>,
    ) -> bool {
        if !self.pickup_allows(target, normalized, pickup, caught_up) {
            caught_up.retain(|(t, _)| t != target);
            return false;
        }
        if !self.apply_binding(target, normalized) {
            return false;
        }
        if pickup {
            // Se guarda lo que de verdad quedó escrito (no lo pedido): si el objetivo redondea,
            // escalona o satura el valor, hay que compararse contra eso la próxima vez, o
            // parecería que algo externo lo cambió y se rearmaría el pickup en cada movimiento.
            let written = self
                .automation_read(target)
                .map_or(normalized, |raw| Self::normalize_for_range(target, raw));
            caught_up.retain(|(t, _)| t != target);
            caught_up.push((target.clone(), written));
        }
        true
    }

    /// Como `apply_midi_source`, pero con "pickup" para cada vínculo que encaje (ver
    /// `apply_binding_with_pickup`). Devuelve si existía algún vínculo (para que el que llama no
    /// trate el mensaje como sin consumir solo porque el pickup bloqueó la escritura esta vez).
    pub fn apply_midi_source_with_pickup(
        &mut self,
        channel: u8,
        source: MidiSource,
        fraction: f32,
        pickup: bool,
        caught_up: &mut Vec<(AutoTarget, f32)>,
    ) -> bool {
        let bindings: Vec<_> = self
            .midi_bindings
            .iter()
            .filter(|b| b.matches(channel, source))
            .cloned()
            .collect();
        let mut matched = false;
        for binding in bindings {
            matched |= self.automation_read(&binding.target).is_some();
            let normalized = binding.normalized_fraction(fraction);
            self.apply_binding_with_pickup(&binding.target, normalized, pickup, caught_up);
        }
        matched
    }
}

/// «Pickup»: si el control físico ya está cerca del valor actual del parámetro, se considera
/// "alcanzado" y a partir de ahí se aplica sin más comprobación (ver `apply_binding_with_pickup`).
pub fn pickup_reached(current: f32, incoming: f32) -> bool {
    (current - incoming).abs() <= 0.04
}

fn fine(msb: u8, lsb: u8) -> f32 {
    ((msb as u32) << 7 | lsb as u32) as f32 / 16383.0
}

/// Junta los pares de controladores de alta resolución: CC 0–31 (MSB) con CC 32–63 (LSB).
/// Un controlador cuyo LSB nunca llega sigue siendo de 7 bits.
pub struct ControlDecoder {
    msb: [[Option<u8>; 32]; 16],
    lsb: [[Option<u8>; 32]; 16],
}
impl Default for ControlDecoder {
    fn default() -> Self {
        Self { msb: [[None; 32]; 16], lsb: [[None; 32]; 16] }
    }
}
impl ControlDecoder {
    /// Valores (controlador, 0..1) que produce el mensaje: el propio y, si completa un par, el de 14 bits.
    pub fn feed(&mut self, channel: u8, cc: u8, value: u8) -> [Option<(u8, f32)>; 2] {
        let ch = (channel & 15) as usize;
        let value = value.min(127);
        let mut out = [None, None];
        match cc {
            0..=31 => {
                self.msb[ch][cc as usize] = Some(value);
                let v = self.lsb[ch][cc as usize].map_or(value as f32 / 127.0, |l| fine(value, l));
                out[0] = Some((cc, v));
            }
            32..=63 => {
                let n = (cc - 32) as usize;
                self.lsb[ch][n] = Some(value);
                out[0] = Some((cc, value as f32 / 127.0));
                if let Some(m) = self.msb[ch][n] {
                    out[1] = Some((n as u8, fine(m, value)));
                }
            }
            _ => out[0] = Some((cc, value as f32 / 127.0)),
        }
        out
    }
}

/// Parámetro RPN o NRPN con su valor de dato (MSB, LSB).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParamEvent {
    pub nrpn: bool,
    pub number: u16,
    pub msb: u8,
    pub lsb: u8,
    /// Ya llegó el LSB del dato (14 bits); si no, el dato es de 7 bits
    pub fine: bool,
}

impl ParamEvent {
    /// Valor del dato entre 0 y 1
    pub fn fraction(&self) -> f32 {
        if self.fine {
            ((self.msb as u32) << 7 | self.lsb as u32) as f32 / 16383.0
        } else {
            self.msb as f32 / 127.0
        }
    }
}

/// Sigue la selección RPN (CC 101/100) o NRPN (CC 99/98) y la entrada de datos (CC 6/38) de cada canal.
pub struct ParamDecoder {
    sel: [(bool, u8, u8); 16],
    data: [(u8, u8); 16],
    fine: [bool; 16],
}
impl Default for ParamDecoder {
    /// Al empezar no hay nada seleccionado (RPN nulo, 127/127)
    fn default() -> Self {
        Self { sel: [(false, 127, 127); 16], data: [(0, 0); 16], fine: [false; 16] }
    }
}
impl ParamDecoder {
    pub fn feed(&mut self, channel: u8, cc: u8, value: u8) -> Option<ParamEvent> {
        let ch = (channel & 15) as usize;
        match cc {
            99 | 101 => {
                self.sel[ch] = (cc == 99, value, self.sel[ch].2);
                self.data[ch] = (0, 0);
                self.fine[ch] = false;
                None
            }
            98 | 100 => {
                self.sel[ch] = (cc == 98, self.sel[ch].1, value);
                self.data[ch] = (0, 0);
                self.fine[ch] = false;
                None
            }
            6 | 38 => {
                let (nrpn, hi, lo) = self.sel[ch];
                if !nrpn && hi == 127 && lo == 127 {
                    return None; // RPN nulo: no hay parámetro seleccionado
                }
                if cc == 6 {
                    self.data[ch].0 = value;
                } else {
                    self.data[ch].1 = value;
                    self.fine[ch] = true;
                }
                Some(ParamEvent {
                    nrpn,
                    number: (hi as u16) << 7 | lo as u16,
                    msb: self.data[ch].0,
                    lsb: self.data[ch].1,
                    fine: self.fine[ch],
                })
            }
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct AutomationRecorder {
    clips: Vec<(AutoTarget, u64)>,
    last_step: Option<f32>,
}
impl AutomationRecorder {
    pub fn reset(&mut self) {
        self.clips.clear();
        self.last_step = None;
    }
    pub fn record(
        &mut self,
        project: &mut ProjectState,
        target: AutoTarget,
        step: f32,
        value: f32,
    ) {
        if !step.is_finite() || step < 0.0 {
            return;
        }
        if self.last_step.is_some_and(|last| step < last - 0.01) {
            self.reset();
        }
        self.last_step = Some(step);
        let existing = self
            .clips
            .iter()
            .find(|(t, _)| t == &target)
            .map(|(_, id)| *id);
        let id = match existing.filter(|id| project.playlist_clips.iter().any(|c| c.id == *id)) {
            Some(id) => id,
            None => {
                let before = project.playlist_clips.len();
                project.add_automation_clip(target.clone(), project.bar_start(step));
                if project.playlist_clips.len() == before {
                    return;
                }
                let id = project.playlist_clips.last().unwrap().id;
                self.clips.retain(|(existing, _)| existing != &target);
                self.clips.push((target, id));
                id
            }
        };
        let bar = project.steps_per_bar();
        if let Some(clip) = project.playlist_clips.iter_mut().find(|c| c.id == id) {
            let local = (step - clip.start_step).max(0.0);
            clip.length_steps = clip.length_steps.max(((local + 0.001) / bar).ceil() * bar);
            if let ClipKind::Automation { points, .. } = &mut clip.kind {
                // El último punto es un extremo provisional, no un evento grabado.
                points.retain(|p| p.0 <= local);
                let value = value.clamp(0.0, 1.0);
                if let Some(last) = points.last_mut().filter(|p| (p.0 - local).abs() < 0.001) {
                    *last = (local, value);
                } else {
                    points.push((local, value));
                }
                points.push((clip.length_steps, value));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pickup_only_reaches_once_the_physical_value_is_close_to_the_target() {
        assert!(!pickup_reached(0.8, 0.1));
        assert!(!pickup_reached(0.8, 0.76));
        assert!(pickup_reached(0.8, 0.78));
        assert!(pickup_reached(0.8, 0.8));
        assert!(pickup_reached(0.0, 0.03));
    }

    #[test]
    fn pickup_blocks_until_reached_then_applies_until_rearmed() {
        let mut p = ProjectState::new_empty();
        p.bind_midi(0, 74, AutoTarget::MixerVolume(0));
        // El volumen se guarda en bruto (rango 0..1.25, ver `AutoTarget::range`), no normalizado:
        // 1.0 de volumen == 0.8 normalizado, que es con lo que hay que comparar el CC entrante.
        p.mixer_tracks[0].volume = 1.0;
        let mut caught_up = Vec::new();
        // lejos del valor actual (0.1 contra 0.8 normalizado): el CC está vinculado (hay que
        // consumirlo, no dejarlo caer a otro manejador), pero el pickup bloquea la escritura.
        assert!(p.apply_midi_source_with_pickup(0, MidiSource::Cc(74), 0.1, true, &mut caught_up));
        assert_eq!(p.mixer_tracks[0].volume, 1.0);
        // ya cerca (0.78 contra 0.8): se "engancha" y aplica.
        assert!(p.apply_midi_source_with_pickup(0, MidiSource::Cc(74), 0.78, true, &mut caught_up));
        assert!((p.mixer_tracks[0].volume - 0.975).abs() < 1e-6);
        // enganchado, ya no hace falta volver a acercarse.
        assert!(p.apply_midi_source_with_pickup(0, MidiSource::Cc(74), 0.2, true, &mut caught_up));
        assert!((p.mixer_tracks[0].volume - 0.25).abs() < 1e-6);
    }

    #[test]
    fn links_follow_channels_ranges_inversion_and_save_reload() {
        let mut p = ProjectState::new_empty();
        p.bind_midi(2, 74, AutoTarget::MixerVolume(3));
        assert!(!p.apply_midi_cc(1, 74, 127));
        p.midi_bindings[0].min = 0.2;
        p.midi_bindings[0].max = 0.8;
        p.midi_bindings[0].inverted = true;
        assert!(p.apply_midi_cc(2, 74, 0));
        assert!((p.mixer_tracks[3].volume - 1.0).abs() < 1e-6);
        p.apply_midi_cc(2, 74, 127);
        assert!((p.mixer_tracks[3].volume - 0.25).abs() < 1e-6);
        let copy: ProjectState = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(copy.midi_bindings, p.midi_bindings);
        let old: ProjectState =
            serde_json::from_str(include_str!("../tests/fixtures/v1.flrs")).unwrap();
        assert!(old.midi_bindings.is_empty());
        p.unbind_midi(&AutoTarget::MixerVolume(3));
        assert!(!p.apply_midi_cc(2, 74, 0));
    }
    #[test]
    fn fourteen_bit_controllers_and_rpn_are_decoded() {
        let mut d = ControlDecoder::default();
        // sin LSB sigue siendo de 7 bits
        assert_eq!(d.feed(0, 1, 127)[0], Some((1, 1.0)));
        // con LSB, el par da 14 bits y refina el controlador del MSB
        let out = d.feed(0, 33, 64);
        assert_eq!(out[1].map(|v| v.0), Some(1));
        assert!((out[1].unwrap().1 - (127.0 * 128.0 + 64.0) / 16383.0).abs() < 1e-6);
        assert!((d.feed(0, 1, 0)[0].unwrap().1 - 64.0 / 16383.0).abs() < 1e-6);
        // otro canal no se mezcla
        assert_eq!(d.feed(1, 1, 127)[0], Some((1, 1.0)));
        let mut p = ParamDecoder::default();
        assert_eq!(p.feed(2, 6, 12), None, "sin selección los datos no cambian nada");
    }
    #[test]
    fn nrpn_bindings_follow_their_number_and_resolution() {
        let mut p = ProjectState::new_empty();
        p.bind_nrpn(1, 300, AutoTarget::MasterVolume);
        let mut d = ParamDecoder::default();
        d.feed(1, 99, 2);
        d.feed(1, 98, 44); // 2·128 + 44 = 300
        let seven = d.feed(1, 6, 127).unwrap();
        assert_eq!((seven.number, seven.fine, seven.fraction()), (300, false, 1.0));
        assert!(p.apply_midi_source(1, MidiSource::Nrpn(300), seven.fraction()));
        let fine = d.feed(1, 38, 0).unwrap();
        assert!(fine.fine && (fine.fraction() - 16256.0 / 16383.0).abs() < 1e-6);
        assert!(!p.apply_midi_source(1, MidiSource::Nrpn(301), 0.5), "otro número no vale");
        assert!(!p.apply_midi_source(0, MidiSource::Nrpn(300), 0.5), "otro canal no vale");
        assert!(!p.apply_midi_cc(1, 0, 64), "un NRPN no responde a un CC suelto");
        let copy: ProjectState = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(copy.midi_bindings[0].nrpn, Some(300));
        assert!(is_param_protocol_cc(99) && !is_param_protocol_cc(74));
    }
    #[test]
    fn rpn_selection_and_data_entry() {
        let mut p = ParamDecoder::default();
        assert_eq!(p.feed(3, 101, 0), None);
        assert_eq!(p.feed(3, 100, 0), None);
        let e = p.feed(3, 6, 24).unwrap();
        assert_eq!((e.nrpn, e.number, e.msb, e.lsb), (false, 0, 24, 0));
        let e = p.feed(3, 38, 50).unwrap();
        assert_eq!((e.msb, e.lsb), (24, 50));
        p.feed(3, 101, 127);
        p.feed(3, 100, 127);
        assert_eq!(p.feed(3, 6, 1), None, "RPN nulo");
        p.feed(3, 99, 1);
        p.feed(3, 98, 2);
        assert_eq!(p.feed(3, 6, 5).unwrap().number, 130);
    }
    #[test]
    fn automation_take_keeps_points_and_starts_a_new_clip_after_a_seek() {
        let mut p = ProjectState::new_empty();
        let mut rec = AutomationRecorder::default();
        rec.record(&mut p, AutoTarget::MasterVolume, 4.0, 0.2);
        rec.record(&mut p, AutoTarget::MasterVolume, 8.0, 0.8);
        assert_eq!(p.playlist_clips.len(), 1);
        let ClipKind::Automation { points, .. } = &p.playlist_clips[0].kind else {
            panic!()
        };
        assert!(points.contains(&(4.0, 0.2)) && points.contains(&(8.0, 0.8)));
        rec.record(&mut p, AutoTarget::MasterVolume, 2.0, 0.5);
        assert_eq!(p.playlist_clips.len(), 2);
        rec.reset();
        rec.record(&mut p, AutoTarget::MasterVolume, 3.0, 0.6);
        assert_eq!(p.playlist_clips.len(), 3);
    }
}

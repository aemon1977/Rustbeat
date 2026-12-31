//! Operaciones de edición sobre notas y clips (sin interfaz, para poder probarlas).
use crate::model::{ClipKind, NoteEvent, PlaylistClip, ProjectState};
use std::collections::HashSet;

/// Texto que se deja en el portapapeles del sistema: sin él egui no entrega Ctrl+V.
pub const CLIPBOARD_MARK: &str = "Rustbeat";

pub fn copy_notes(notes: &[NoteEvent], selected: &HashSet<u64>) -> Vec<NoteEvent> {
    notes.iter().filter(|n| selected.contains(&n.id)).cloned().collect()
}

/// Mueve la selección como bloque: se detiene en los bordes sin deformarse.
pub fn move_notes(
    notes: &mut [NoteEvent],
    selected: &HashSet<u64>,
    mut steps: f32,
    mut pitch: i32,
    pat_len: f32,
    pitch_range: (i32, i32),
) {
    for n in notes.iter().filter(|n| selected.contains(&n.id)) {
        steps = steps.max(-n.start_step).min((pat_len - n.start_step - n.duration_steps).max(0.0));
        pitch = pitch.max(pitch_range.0 - n.pitch).min(pitch_range.1 - n.pitch);
    }
    for n in notes.iter_mut().filter(|n| selected.contains(&n.id)) {
        n.start_step += steps;
        n.pitch += pitch;
    }
}

/// Pega conservando la separación entre notas; la primera cae en `at`. Devuelve los ids nuevos.
pub fn paste_notes(
    notes: &mut Vec<NoteEvent>,
    clipboard: &[NoteEvent],
    at: f32,
    pat_len: f32,
    next_id: &mut u64,
) -> HashSet<u64> {
    let first = clipboard.iter().map(|n| n.start_step).fold(f32::MAX, f32::min);
    let mut added = HashSet::new();
    for source in clipboard {
        let start = at + source.start_step - first;
        if start >= pat_len {
            continue;
        }
        *next_id += 1;
        let mut note = source.clone();
        note.id = *next_id;
        note.start_step = start;
        note.duration_steps = note.duration_steps.min(pat_len - start);
        added.insert(note.id);
        notes.push(note);
    }
    added
}

/// Parte un clip en dos; la segunda mitad continúa el contenido donde acabó la primera.
pub fn split_clip(project: &mut ProjectState, clip_id: u64, at: f32) -> bool {
    let Some(index) = project.playlist_clips.iter().position(|c| c.id == clip_id) else {
        return false;
    };
    let clip = &project.playlist_clips[index];
    let head = at - clip.start_step;
    if head < 0.25 || clip.length_steps - head < 0.25 {
        return false;
    }
    let mut tail = clip.clone();
    tail.id = project.alloc_id();
    tail.start_step = at;
    tail.length_steps -= head;
    tail.offset_steps += head;
    tail.fade_in = 0.0;
    project.playlist_clips[index].fade_out = 0.0;
    project.playlist_clips[index].length_steps = head;
    project.playlist_clips.push(tail);
    true
}

fn clip_end(c: &PlaylistClip) -> f32 {
    c.start_step + c.length_steps
}

/// Marca como tomas del mismo grupo los clips indicados (devuelve el grupo)
pub fn group_takes(project: &mut ProjectState, ids: &[u64]) -> u64 {
    let existing = project.playlist_clips.iter().filter(|c| ids.contains(&c.id)).map(|c| c.take_group).find(|g| *g != 0);
    let group = existing.unwrap_or_else(|| project.alloc_id());
    for c in project.playlist_clips.iter_mut().filter(|c| ids.contains(&c.id)) {
        c.take_group = group;
    }
    group
}

pub fn ungroup_takes(project: &mut ProjectState, clip_id: u64) {
    let group = project.playlist_clips.iter().find(|c| c.id == clip_id).map_or(0, |c| c.take_group);
    if group != 0 {
        for c in project.playlist_clips.iter_mut().filter(|c| c.take_group == group) {
            c.take_group = 0;
        }
    }
}

/// Comping: el clip elegido suena en su zona y el resto de tomas del grupo se silencian ahí.
/// Las otras tomas se cortan en los bordes del clip para que fuera de esa zona sigan sonando.
pub fn comp_select(project: &mut ProjectState, clip_id: u64) -> bool {
    let Some(chosen) = project.playlist_clips.iter().find(|c| c.id == clip_id).cloned() else {
        return false;
    };
    if chosen.take_group == 0 {
        return false;
    }
    let (s, e) = (chosen.start_step, clip_end(&chosen));
    let others = |p: &ProjectState| -> Vec<u64> {
        p.playlist_clips
            .iter()
            .filter(|c| c.take_group == chosen.take_group && c.id != clip_id && c.start_step < e && s < clip_end(c))
            .map(|c| c.id)
            .collect()
    };
    for id in others(project) {
        split_clip(project, id, s);
    }
    for id in others(project) {
        split_clip(project, id, e);
    }
    for c in project.playlist_clips.iter_mut().filter(|c| c.take_group == chosen.take_group && c.id != clip_id) {
        let mid = c.start_step + c.length_steps / 2.0;
        if mid > s && mid < e {
            c.muted = true;
        }
    }
    if let Some(c) = project.playlist_clips.iter_mut().find(|c| c.id == clip_id) {
        c.muted = false;
    }
    true
}

/// Tras grabar: si la toma nueva cae sobre otras grabaciones de la misma pista del mezclador,
/// forman un grupo de tomas y la nueva es la que suena.
#[cfg_attr(not(test), allow(dead_code))] // ya no se usa al grabar (las tomas suenan en capas); la agrupación manual sigue disponible
pub fn auto_take(project: &mut ProjectState, new_id: u64) -> bool {
    let Some(new) = project.playlist_clips.iter().find(|c| c.id == new_id).cloned() else {
        return false;
    };
    let ClipKind::Audio { mixer_track, .. } = &new.kind else {
        return false;
    };
    let recorded = |p: &ProjectState, c: &PlaylistClip| match &c.kind {
        ClipKind::Audio { sample_id, mixer_track: m } => {
            m == mixer_track && p.samples.get(sample_id).is_some_and(|b| b.name.starts_with("Grabacion_"))
        }
        _ => false,
    };
    let mut ids: Vec<u64> = project
        .playlist_clips
        .iter()
        .filter(|c| c.id != new_id && c.start_step < clip_end(&new) && new.start_step < clip_end(c) && recorded(project, c))
        .map(|c| c.id)
        .collect();
    if ids.is_empty() {
        return false;
    }
    // las que ya eran de un grupo arrastran a todo el grupo
    let groups: Vec<u64> = project.playlist_clips.iter().filter(|c| ids.contains(&c.id)).map(|c| c.take_group).filter(|g| *g != 0).collect();
    ids.extend(project.playlist_clips.iter().filter(|c| groups.contains(&c.take_group)).map(|c| c.id));
    ids.push(new_id);
    group_takes(project, &ids);
    comp_select(project, new_id)
}

pub fn copy_clips(project: &ProjectState, selected: &HashSet<u64>) -> Vec<PlaylistClip> {
    project.playlist_clips.iter().filter(|c| selected.contains(&c.id)).cloned().collect()
}

pub fn paste_clips(project: &mut ProjectState, clipboard: &[PlaylistClip], at: f32) -> HashSet<u64> {
    let first = clipboard.iter().map(|c| c.start_step).fold(f32::MAX, f32::min);
    let mut added = HashSet::new();
    for source in clipboard {
        let mut clip = source.clone();
        clip.id = project.alloc_id();
        clip.start_step = at + source.start_step - first;
        added.insert(clip.id);
        project.playlist_clips.push(clip);
    }
    added
}

/// Añade sobre cada nota seleccionada las notas a `intervals` semitonos
pub fn add_chord(
    notes: &mut Vec<NoteEvent>,
    selected: &mut HashSet<u64>,
    intervals: &[i32],
    max_pitch: i32,
    next_id: &mut u64,
) {
    for root in copy_notes(notes, selected) {
        for &interval in intervals {
            let pitch = root.pitch + interval;
            let taken = notes.iter().any(|n| n.pitch == pitch && (n.start_step - root.start_step).abs() < 0.05);
            if pitch <= max_pitch && !taken {
                *next_id += 1;
                selected.insert(*next_id);
                notes.push(NoteEvent { id: *next_id, pitch, ..root.clone() });
            }
        }
    }
}

/// Ids de las notas seleccionadas agrupadas por inicio, de grave a aguda
fn chords(notes: &[NoteEvent], selected: &HashSet<u64>) -> Vec<Vec<NoteEvent>> {
    let mut picked = copy_notes(notes, selected);
    picked.sort_by(|a, b| a.start_step.total_cmp(&b.start_step).then(a.pitch.cmp(&b.pitch)));
    let mut groups: Vec<Vec<NoteEvent>> = Vec::new();
    for note in picked {
        match groups.last_mut() {
            Some(g) if (g[0].start_step - note.start_step).abs() < 0.05 => g.push(note),
            _ => groups.push(vec![note]),
        }
    }
    groups
}

/// Rasgueo: cada nota del acorde entra `amount` pasos después de la anterior
pub fn strum(notes: &mut [NoteEvent], selected: &HashSet<u64>, amount: f32) {
    for group in chords(notes, selected) {
        for (i, member) in group.iter().enumerate() {
            if let Some(n) = notes.iter_mut().find(|n| n.id == member.id) {
                let shift = (i as f32 * amount).min(n.duration_steps - 0.25).max(0.0);
                n.start_step += shift;
                n.duration_steps -= shift;
            }
        }
    }
}

/// Arpegio ascendente: sustituye cada acorde por notas sueltas de `rate` pasos
pub fn arpeggiate(notes: &mut Vec<NoteEvent>, selected: &mut HashSet<u64>, rate: f32, next_id: &mut u64) {
    for group in chords(notes, selected).into_iter().filter(|g| g.len() > 1) {
        let length = group.iter().map(|n| n.duration_steps).fold(0.0, f32::max);
        notes.retain(|n| !group.iter().any(|g| g.id == n.id));
        for i in 0..(length / rate).floor().max(1.0) as usize {
            let source = &group[i % group.len()];
            *next_id += 1;
            selected.insert(*next_id);
            notes.push(NoteEvent {
                id: *next_id,
                start_step: source.start_step + i as f32 * rate,
                duration_steps: rate,
                ..source.clone()
            });
        }
    }
}

/// Humaniza notas: mueve cada inicio hasta ±`timing` pasos y cambia la velocidad hasta ±`velocity`
/// (0..1), sin salirse del patrón. `only` limita a las notas con esos ids (vacío = todas).
pub fn humanize_notes(
    notes: &mut [crate::model::NoteEvent],
    only: &std::collections::HashSet<u64>,
    timing: f32,
    velocity: f32,
    pat_len: f32,
    mut seed: u64,
) {
    let mut next = move || {
        // xorshift64*: suficiente para variar, sin añadir dependencias
        seed ^= seed >> 12;
        seed ^= seed << 25;
        seed ^= seed >> 27;
        let v = seed.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40;
        v as f32 / (1u64 << 24) as f32 * 2.0 - 1.0
    };
    for n in notes.iter_mut().filter(|n| only.is_empty() || only.contains(&n.id)) {
        let end = n.start_step + n.duration_steps;
        let moved = (n.start_step + next() * timing).clamp(0.0, (pat_len - 0.25).max(0.0));
        n.start_step = moved;
        n.duration_steps = (end - moved).max(0.25).min(n.duration_steps.max(0.25));
        n.velocity = (n.velocity + next() * velocity).clamp(0.05, 1.0);
    }
}

#[cfg(test)]
mod humanize_tests {
    use super::*;
    use crate::model::NoteEvent;

    fn note(id: u64, start: f32) -> NoteEvent {
        NoteEvent { id, pitch: 60, start_step: start, duration_steps: 1.0, velocity: 0.8, pan: 0.0, slide: false }
    }

    #[test]
    fn humanize_stays_in_range_and_only_touches_selection() {
        let mut notes: Vec<_> = (0..32).map(|i| note(i, i as f32 * 0.5)).collect();
        let before = notes.clone();
        let only: std::collections::HashSet<u64> = [3, 4].into_iter().collect();
        humanize_notes(&mut notes, &only, 0.3, 0.2, 16.0, 7);
        for (a, b) in notes.iter().zip(&before) {
            if only.contains(&a.id) {
                assert!((a.start_step - b.start_step).abs() <= 0.3 + 1e-4 && a.start_step >= 0.0);
                assert!((a.velocity - b.velocity).abs() <= 0.2 + 1e-4 && (0.05..=1.0).contains(&a.velocity));
            } else {
                assert_eq!(a.start_step, b.start_step);
                assert_eq!(a.velocity, b.velocity);
            }
        }
        // con rango cero no cambia nada
        let mut same = before.clone();
        humanize_notes(&mut same, &Default::default(), 0.0, 0.0, 16.0, 1);
        assert!(same.iter().zip(&before).all(|(a, b)| a.start_step == b.start_step && a.velocity == b.velocity));
        // y con rango real, sí varía
        let mut varied = before.clone();
        humanize_notes(&mut varied, &Default::default(), 0.3, 0.2, 16.0, 1);
        assert!(varied.iter().zip(&before).any(|(a, b)| a.start_step != b.start_step));
    }
}

/// Audio ya renderizado de un inserto, listo para añadirlo como clip
pub struct Frozen {
    pub idx: usize,
    pub name: String,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

/// Comprueba que el inserto se puede congelar (rápido; no renderiza nada)
pub fn freeze_check(project: &crate::model::ProjectState, idx: usize) -> Result<(), String> {
    let track = project.mixer_tracks.get(idx).ok_or("Pista inexistente")?;
    if idx == 0 {
        return Err("El Maestro no se puede congelar".into());
    }
    if track.frozen.is_some() {
        return Err("La pista ya está congelada".into());
    }
    let linked = |t: &crate::model::MixerTrack| t.sends.iter().any(|(to, _)| *to == idx) || t.sidechain.is_some_and(|(from, _)| from == idx);
    if !track.sends.is_empty()
        || track.sidechain.is_some()
        || !track.route_to_master
        || project.mixer_tracks.iter().any(linked)
    {
        return Err("Solo se pueden congelar insertos que van directos al Maestro, sin envíos ni sidechain".into());
    }
    Ok(())
}

/// Renderiza la canción y se queda con la salida del inserto (con sus efectos, retardo y fader).
/// Es la parte lenta: se puede llamar desde otro hilo con una copia del proyecto.
pub fn freeze_render(
    project: &crate::model::ProjectState,
    idx: usize,
    resampling_quality: crate::audio_settings::ResamplingQuality,
) -> Result<Frozen, String> {
    freeze_check(project, idx)?;
    let rendered = crate::export::render(
        project,
        crate::model::LoopMode::Song,
        44100,
        true,
        resampling_quality,
    );
    if !rendered.plugin_errors.is_empty() {
        return Err(format!("No se puede congelar: {}", rendered.plugin_errors.join("; ")));
    }
    let (_, (left, right)) = rendered
        .stems
        .into_iter()
        .find(|(i, _)| *i == idx)
        .ok_or("La pista no suena en la canción: no hay nada que congelar")?;
    Ok(Frozen { idx, name: format!("{} (congelada)", project.mixer_tracks[idx].name), left, right })
}

/// Añade el audio congelado como clip al principio de la Playlist y silencia el inserto
pub fn freeze_apply(project: &mut crate::model::ProjectState, frozen: Frozen) -> Result<(), String> {
    use crate::model::SampleBuffer;
    let idx = frozen.idx;
    freeze_check(project, idx)?;
    let id = format!("frozen_{idx}_{}", project.alloc_id());
    project.samples.insert(
        id.clone(),
        std::sync::Arc::new(SampleBuffer { name: frozen.name, sample_rate: 44100, left: frozen.left, right: frozen.right }),
    );
    if !project.add_audio_clip(&id, 0.0, 0) {
        project.samples.remove(&id);
        return Err("No se pudo crear el clip".into());
    }
    let t = &mut project.mixer_tracks[idx];
    t.muted = true;
    t.frozen = Some(id);
    Ok(())
}

/// Congela un inserto de una vez (comprobar, renderizar y aplicar)
#[cfg(test)]
pub fn freeze_track(project: &mut crate::model::ProjectState, idx: usize) -> Result<(), String> {
    let frozen = freeze_render(project, idx, Default::default())?;
    freeze_apply(project, frozen)
}

/// Deshace `freeze_track`: quita el clip congelado y vuelve a activar el inserto
pub fn unfreeze_track(project: &mut crate::model::ProjectState, idx: usize) -> Result<(), String> {
    use crate::model::ClipKind;
    let id = project
        .mixer_tracks
        .get_mut(idx)
        .and_then(|t| t.frozen.take())
        .ok_or("La pista no está congelada")?;
    project
        .playlist_clips
        .retain(|c| !matches!(&c.kind, ClipKind::Audio { sample_id, .. } if *sample_id == id));
    project.samples.remove(&id);
    project.mixer_tracks[idx].muted = false;
    Ok(())
}

#[cfg(test)]
mod freeze_tests {
    use super::*;
    use crate::model::ProjectState;

    #[test]
    fn freeze_replaces_a_track_with_audio_and_can_be_undone() {
        let mut p = ProjectState::preset_project("Trap Demo 140");
        // los canales nuevos van al Maestro: se mandan a sus inserciones para poder congelar una
        for (i, c) in p.channels.iter_mut().enumerate() {
            c.mixer_track = i + 1;
        }
        let idx = (1..p.mixer_tracks.len())
            .find(|&i| p.channels.iter().any(|c| c.mixer_track == i))
            .expect("algún inserto con canal");
        // el render sin congelar, para comparar
        let before = crate::export::render(&p, crate::model::LoopMode::Song, 44100, false, Default::default()).master;
        let clips = p.playlist_clips.len();
        freeze_track(&mut p, idx).expect("congelar");
        assert_eq!(p.playlist_clips.len(), clips + 1);
        assert!(p.mixer_tracks[idx].muted && p.mixer_tracks[idx].frozen.is_some());
        assert!(freeze_track(&mut p, idx).is_err(), "no se congela dos veces");
        // la mezcla sigue siendo prácticamente la misma (el clip sustituye al inserto)
        let after = crate::export::render(&p, crate::model::LoopMode::Song, 44100, false, Default::default()).master;
        let energy = |v: &Vec<f32>| v.iter().map(|s| s * s).sum::<f32>();
        let (a, b) = (energy(&before.0), energy(&after.0));
        assert!(a > 0.0 && (a - b).abs() / a < 0.25, "energía {a} -> {b}");
        unfreeze_track(&mut p, idx).expect("descongelar");
        assert_eq!(p.playlist_clips.len(), clips);
        assert!(!p.mixer_tracks[idx].muted && p.mixer_tracks[idx].frozen.is_none());
        assert!(freeze_track(&mut p, 0).is_err(), "el Maestro no se congela");
    }
}

#[cfg(test)]
mod track_delay_tests {
    use crate::model::{LoopMode, ProjectState};

    fn first_sound(project: &ProjectState) -> usize {
        let m = crate::export::render(project, LoopMode::Song, 44100, false, Default::default()).master;
        m.0.iter().position(|s| s.abs() > 1e-4).expect("suena algo")
    }

    #[test]
    fn track_delay_shifts_the_sound_by_the_chosen_time() {
        let mut p = ProjectState::preset_project("Trap Demo 140");
        // todo va por un solo inserto: así el retardo desplaza toda la mezcla
        let target = 1;
        for c in &mut p.channels {
            c.mixer_track = target;
        }
        let base = first_sound(&p);
        p.mixer_tracks[target].delay_ms = 100.0;
        let delayed = first_sound(&p);
        let shift = delayed as i64 - base as i64;
        assert!((shift - 4410).abs() <= 130, "desplazamiento {shift} muestras, esperado ≈4410");
    }
}

#[cfg(test)]
mod negative_delay_tests {
    use crate::model::{LoopMode, ProjectState};

    /// Primera muestra audible de la salida de cada inserto (por número de inserto)
    fn onsets(project: &ProjectState) -> std::collections::HashMap<usize, usize> {
        crate::export::render(project, LoopMode::Song, 44100, true, Default::default())
            .stems
            .into_iter()
            .filter_map(|(i, (l, _))| l.iter().position(|s| s.abs() > 1e-4).map(|p| (i, p)))
            .collect()
    }

    fn project() -> ProjectState {
        let mut p = ProjectState::preset_project("Trap Demo 140");
        for (i, c) in p.channels.iter_mut().enumerate() {
            c.mixer_track = if i == 0 { 1 } else { 2 };
        }
        p
    }

    #[test]
    fn negative_delay_advances_one_track_and_leaves_the_others_in_place() {
        let base = onsets(&project());
        let (a0, b0) = (base[&1], base[&2]);
        // pista 2 adelantada 100 ms: la 1 no debe moverse respecto a la canción
        let mut p = project();
        p.mixer_tracks[2].delay_ms = -100.0;
        let moved = onsets(&p);
        assert!((moved[&1] as i64 - a0 as i64).abs() <= 130, "pista 1: {a0} -> {}", moved[&1]);
        // la 2 llega antes (o ya estaba al principio y queda en 0)
        assert!(moved[&2] <= b0, "pista 2: {b0} -> {}", moved[&2]);
        // retraso en una y adelanto en otra: la primera queda 50 ms más tarde que en la canción original
        let mut q = project();
        q.mixer_tracks[1].delay_ms = 50.0;
        q.mixer_tracks[2].delay_ms = -50.0;
        let both = onsets(&q);
        assert!((both[&1] as i64 - a0 as i64 - 2205).abs() <= 130, "pista 1: {a0} -> {}", both[&1]);
    }
}

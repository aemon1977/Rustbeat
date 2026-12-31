//! Deshacer/rehacer y detección de cambios comparando el contenido real del proyecto.
use crate::model::ProjectState;

const MAX_STEPS: usize = 100;

pub struct History {
    undo: Vec<ProjectState>,
    redo: Vec<ProjectState>,
    /// Estado tras el último paso registrado
    baseline: ProjectState,
    /// Lo que hay en disco; `None` si nunca se ha guardado (p. ej. un autoguardado recuperado)
    saved: Option<ProjectState>,
    /// Configurable desde Ajustes > General > Niveles de deshacer (ver `audio_settings::GeneralSettings`).
    max_steps: usize,
}

impl History {
    pub fn new(project: &ProjectState) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            baseline: project.clone(),
            saved: Some(project.clone()),
            max_steps: MAX_STEPS,
        }
    }

    /// Aplica un límite nuevo, recortando ahora mismo los pasos más antiguos si ya se superaba.
    pub fn set_max_steps(&mut self, max: usize) {
        self.max_steps = max.max(1);
        while self.undo.len() > self.max_steps {
            self.undo.remove(0);
        }
    }

    /// Registra un paso si el contenido cambió. Llamar al terminar cada gesto (no durante un arrastre).
    pub fn commit(&mut self, project: &ProjectState) -> bool {
        if self.baseline.same_content(project) {
            return false;
        }
        self.undo.push(std::mem::replace(&mut self.baseline, project.clone()));
        if self.undo.len() > self.max_steps {
            self.undo.remove(0);
        }
        self.redo.clear();
        true
    }

    pub fn undo(&mut self, project: &mut ProjectState) -> bool {
        self.commit(project);
        let Some(previous) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(&mut self.baseline, previous));
        restore(project, &self.baseline);
        true
    }

    pub fn redo(&mut self, project: &mut ProjectState) -> bool {
        self.commit(project);
        let Some(next) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(&mut self.baseline, next));
        // Mismo tope que `commit`: si se bajó `max_steps` mientras había pasos en `redo`,
        // rehacerlos todos no debe devolver más pasos de deshacer que el límite configurado.
        if self.undo.len() > self.max_steps {
            self.undo.remove(0);
        }
        restore(project, &self.baseline);
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn mark_saved(&mut self, project: &ProjectState) {
        self.saved = Some(project.clone());
    }

    pub fn mark_unsaved(&mut self) {
        self.saved = None;
    }

    pub fn is_modified(&self, project: &ProjectState) -> bool {
        self.saved.as_ref().is_none_or(|s| !s.same_content(project))
    }

    /// La automatización mueve controles al reproducir: eso no es una edición del usuario.
    pub fn absorb_automation(&mut self, step: f32) {
        self.baseline.apply_automation(step);
        if let Some(saved) = &mut self.saved {
            saved.apply_automation(step);
        }
    }
}

/// Vuelve al estado guardado sin cambiar lo que el usuario está mirando.
fn restore(project: &mut ProjectState, target: &ProjectState) {
    let pattern = std::mem::take(&mut project.active_pattern_id);
    let channel = std::mem::take(&mut project.selected_channel_id);
    let mixer = project.selected_mixer_track;
    let mode = project.loop_mode;
    let next_id = project.next_id;
    *project = target.clone();
    if project.patterns.iter().any(|p| p.id == pattern) {
        project.active_pattern_id = pattern;
    }
    if project.channels.iter().any(|c| c.id == channel) {
        project.selected_channel_id = channel;
    }
    project.selected_mixer_track = mixer;
    project.loop_mode = mode;
    // los ids nunca retroceden: evita repetirlos tras deshacer
    project.next_id = project.next_id.max(next_id);
}

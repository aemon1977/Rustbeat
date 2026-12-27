//! Protección contra plugins que tiran la aplicación abajo. Rustbeat se ejecuta dentro de un proceso
//! supervisor (ver `supervise` en main.rs): si el proceso de trabajo muere, se reabre solo con el último
//! autoguardado y el plugin que se estaba cargando queda bloqueado hasta que el usuario lo desbloquee.
//! No es aislamiento real (el plugin sigue viviendo en el mismo proceso que el audio).
use crate::files::config_dir;
use std::path::PathBuf;

fn marker() -> PathBuf {
    config_dir().join("plugin_cargando.txt")
}

fn blocked_file() -> PathBuf {
    config_dir().join("plugins_bloqueados.txt")
}

pub fn blocked() -> Vec<String> {
    std::fs::read_to_string(blocked_file())
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

pub fn block(path: &str) {
    let mut all = blocked();
    if !all.iter().any(|p| p == path) {
        all.push(path.into());
        let _ = std::fs::create_dir_all(config_dir());
        let _ = std::fs::write(blocked_file(), all.join("\n") + "\n");
    }
}

pub fn unblock_all() {
    let _ = std::fs::remove_file(blocked_file());
}

/// Plugin que se estaba cargando cuando el proceso murió (y limpia la marca)
pub fn take_crashed_plugin() -> Option<String> {
    let p = std::fs::read_to_string(marker()).ok()?;
    let _ = std::fs::remove_file(marker());
    let p = p.trim().to_string();
    (!p.is_empty()).then_some(p)
}

/// Mientras vive, el plugin figura como «en carga». Si el proceso muere con ella puesta, se bloquea.
pub struct LoadGuard(bool);

impl LoadGuard {
    pub fn enter(plugin_path: &str) -> Result<Self, String> {
        // en el proceso aparte de un plugin no hay marca: es la aplicación la que decide qué bloquear
        if cfg!(test) || std::env::var_os("RUSTBEAT_PLUGIN_HOST").is_some() {
            return Ok(Self(false));
        }
        if blocked().iter().any(|p| p == plugin_path) {
            return Err("Plugin bloqueado: provocó un cierre inesperado. Desbloquéalo en HERRAMIENTAS > Desbloquear plugins".into());
        }
        let _ = std::fs::create_dir_all(config_dir());
        let _ = std::fs::write(marker(), plugin_path);
        Ok(Self(true))
    }
}

impl LoadGuard {
    /// Igual, para abrir la ventana de un plugin que solo se conoce por su identificador
    pub fn enter_gui(plugin_id: &str) -> Result<Self, String> {
        Self::enter(&format!("id:{plugin_id}"))
    }
}

/// ¿Está bloqueado el plugin con este identificador (por haber fallado al abrir su ventana)?
pub fn id_is_blocked(plugin_id: &str) -> bool {
    !cfg!(test) && blocked().iter().any(|p| *p == format!("id:{plugin_id}"))
}

impl Drop for LoadGuard {
    fn drop(&mut self) {
        if self.0 {
            let _ = std::fs::remove_file(marker());
        }
    }
}

/// Decide qué hacer tras un cierre inesperado: devuelve el plugin culpable, si lo había
pub fn after_crash() -> Option<String> {
    let culprit = take_crashed_plugin()?;
    block(&culprit);
    Some(culprit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_marker_blocks_the_plugin_once() {
        let dir = std::env::temp_dir().join(format!("rb_guard_{}", std::process::id()));
        // SAFETY: este es el único test que toca XDG_CONFIG_HOME
        unsafe { std::env::set_var("XDG_CONFIG_HOME", &dir) };
        std::fs::create_dir_all(config_dir()).unwrap();
        std::fs::write(marker(), "/tmp/x/malo.vst3").unwrap();
        assert_eq!(after_crash().as_deref(), Some("/tmp/x/malo.vst3"));
        assert_eq!(blocked(), vec!["/tmp/x/malo.vst3".to_string()]);
        assert_eq!(after_crash(), None, "la marca se consume");
        unblock_all();
        assert!(blocked().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! Guardar, proyectos recientes y autoguardado.
use crate::model::ProjectState;
use std::path::{Path, PathBuf};

const MAX_RECENT: usize = 8;

fn config_base() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir)
}

pub fn config_dir() -> PathBuf {
    config_base().join("rustbeat")
}

/// Primer arranque tras el cambio de nombre: copia la configuración de la carpeta antigua
/// («fl_rust_studio») a la nueva sin tocar la antigua.
pub fn migrate_old_config() {
    fn copy_all(from: &Path, to: &Path) {
        let _ = std::fs::create_dir_all(to);
        for entry in std::fs::read_dir(from).into_iter().flatten().flatten() {
            let (src, dst) = (entry.path(), to.join(entry.file_name()));
            if src.is_dir() {
                copy_all(&src, &dst);
            } else {
                let _ = std::fs::copy(&src, &dst);
            }
        }
    }
    let (old, new) = (config_base().join("fl_rust_studio"), config_dir());
    if old.is_dir() && !new.exists() {
        copy_all(&old, &new);
    }
}

/// Escribe en un temporal y renombra: un corte nunca deja el proyecto a medias.
pub fn save_project(project: &ProjectState, path: &Path) -> Result<(), String> {
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("flp")) {
        return crate::flp::save(project, path);
    }
    // en disco solo van los audios en uso; en memoria se conservan para poder deshacer
    let mut on_disk = project.clone();
    on_disk.drop_unused_samples();
    let json = serde_json::to_string(&on_disk).map_err(|e| e.to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    std::fs::write(&temp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, path).map_err(|e| e.to_string())
}

pub fn load_project(path: &Path) -> Result<ProjectState, String> {
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("flp")) {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let name = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let folder = path.parent().unwrap_or_else(|| Path::new("."));
        return Ok(crate::flp::import(&bytes, folder, None, &name)?.project);
    }
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut project: ProjectState = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    project.upgrade();
    Ok(project)
}

pub fn load_recent(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string(dir.join("recientes.txt"))
        .unwrap_or_default()
        .lines()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .take(MAX_RECENT)
        .collect()
}

pub fn add_recent(dir: &Path, list: &mut Vec<PathBuf>, path: &Path) {
    list.retain(|p| p != path);
    list.insert(0, path.to_path_buf());
    list.truncate(MAX_RECENT);
    let text: String = list.iter().map(|p| format!("{}\n", p.display())).collect();
    let _ =
        std::fs::create_dir_all(dir).and_then(|_| std::fs::write(dir.join("recientes.txt"), text));
}

const MAX_RECENT_FORMATS: usize = 5;

/// Para Archivo > Exportar > «Último formatos exportados...»: los últimos formatos usados, el
/// más reciente primero, sin repetidos.
pub fn load_recent_formats(dir: &Path) -> Vec<crate::export::Format> {
    std::fs::read_to_string(dir.join("formatos_recientes.txt"))
        .unwrap_or_default()
        .lines()
        .filter_map(crate::export::Format::from_key)
        .take(MAX_RECENT_FORMATS)
        .collect()
}

pub fn add_recent_format(dir: &Path, list: &mut Vec<crate::export::Format>, format: crate::export::Format) {
    list.retain(|f| *f != format);
    list.insert(0, format);
    list.truncate(MAX_RECENT_FORMATS);
    let text: String = list.iter().map(|f| format!("{}\n", f.key())).collect();
    let _ = std::fs::create_dir_all(dir)
        .and_then(|_| std::fs::write(dir.join("formatos_recientes.txt"), text));
}

const COPIES_PER_SESSION: u32 = 5;
const SESSIONS_KEPT: usize = 8;

/// Cada sesión rota entre 5 copias propias: una sesión nunca pisa las de otra.
pub fn autosave_file(dir: &Path, session: u64, number: u32) -> PathBuf {
    dir.join("autoguardados").join(format!(
        "{session:012}-{}.flrs",
        number % COPIES_PER_SESSION
    ))
}

fn session_of(path: &Path) -> Option<String> {
    let (session, _) = path.file_stem()?.to_str()?.split_once('-')?;
    (session.len() == 12 && session.bytes().all(|b| b.is_ascii_digit()))
        .then(|| session.to_string())
}

fn session_copies(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir.join("autoguardados"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "flrs") && session_of(p).is_some())
        .collect()
}

/// Conserva las copias de las 8 sesiones más recientes
pub fn prune_autosaves(dir: &Path) {
    let copies = session_copies(dir);
    let mut sessions: Vec<String> = copies.iter().filter_map(|p| session_of(p)).collect();
    sessions.sort_unstable_by(|a, b| b.cmp(a));
    sessions.dedup();
    for old in copies {
        if session_of(&old)
            .is_some_and(|s| sessions.iter().position(|k| *k == s).unwrap_or(0) >= SESSIONS_KEPT)
        {
            let _ = std::fs::remove_file(old);
        }
    }
}

/// De más reciente a más antigua, incluidas las del formato anterior
pub fn list_autosaves(dir: &Path) -> Vec<(PathBuf, std::time::SystemTime)> {
    let legacy = ["autoguardado.flrs", "autoguardado-anterior.flrs"].map(|n| dir.join(n));
    let mut list: Vec<_> = session_copies(dir)
        .into_iter()
        .chain(legacy)
        .filter_map(|p| {
            let modified = std::fs::metadata(&p).ok()?.modified().ok()?;
            Some((p, modified))
        })
        .collect();
    list.sort_by(|a, b| b.1.cmp(&a.1));
    list
}

pub fn load_folders(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string(dir.join("carpetas.txt"))
        .unwrap_or_default()
        .lines()
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .collect()
}

pub fn save_folders(dir: &Path, folders: &[PathBuf]) {
    let text: String = folders
        .iter()
        .map(|p| format!("{}\n", p.display()))
        .collect();
    let _ =
        std::fs::create_dir_all(dir).and_then(|_| std::fs::write(dir.join("carpetas.txt"), text));
}

/// Subcarpetas y audios de una carpeta, en orden alfabético y sin ocultos
pub fn list_sounds(folder: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut folders, mut sounds) = (Vec::new(), Vec::new());
    for path in std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
    {
        if path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        {
            continue;
        }
        if path.is_dir() {
            folders.push(path);
        } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            crate::formats::AUDIO_EXTENSIONS
                .iter()
                .any(|a| a.eq_ignore_ascii_case(e))
        }) {
            sounds.push(path);
        }
    }
    folders.sort();
    sounds.sort();
    (folders, sounds)
}

/// Busca el siguiente nombre de versión sin sobrescribir las versiones existentes.
pub fn next_version_path(current: &Path) -> Result<PathBuf, String> {
    let stem = current
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("El proyecto no tiene un nombre válido")?;
    let (base, mut version) = match stem.rsplit_once('_') {
        Some((base, suffix)) if !base.is_empty() => match suffix.parse::<u64>() {
            Ok(n) => (
                base,
                n.checked_add(1).ok_or("Se agotó el número de versión")?,
            ),
            Err(_) => (stem, 2),
        },
        _ => (stem, 2),
    };
    let extension = current
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("flrs");
    loop {
        let path = current.with_file_name(format!("{base}_{version}.{extension}"));
        if !path.exists() {
            return Ok(path);
        }
        version = version
            .checked_add(1)
            .ok_or("Se agotó el número de versión")?;
    }
}

#[cfg(test)]
mod version_tests {
    use super::*;
    #[test]
    fn save_new_version_skips_existing_files_and_leaves_the_original_intact() {
        let folder = std::env::temp_dir().join(format!("flrs_version_test_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let original = folder.join("Canción.flrs");
        std::fs::write(&original, b"original").unwrap();
        std::fs::write(folder.join("Canción_2.flrs"), b"version 2").unwrap();
        assert_eq!(
            next_version_path(&original).unwrap(),
            folder.join("Canción_3.flrs")
        );
        assert_eq!(
            next_version_path(&folder.join("Canción_9.flrs")).unwrap(),
            folder.join("Canción_10.flrs")
        );
        assert_eq!(std::fs::read(original).unwrap(), b"original");
        std::fs::remove_dir_all(folder).unwrap();
    }
}

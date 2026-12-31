//! Autoactualización: comprueba en segundo plano si hay una versión más nueva publicada en
//! GitHub Releases y, si la hay, sustituye el ejecutable actual por el de esa plataforma.

/// Nombre exacto del asset suelto (sin comprimir) que hay que descargar para esta
/// plataforma/arquitectura, o `None` si no hay ninguno publicado para ella (no se comprueba nada).
pub fn asset_name_for(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Some("Rustbeat-x86_64.AppImage"),
        ("windows", "x86_64") => Some("rustbeat-windows-x86_64.exe"),
        ("macos", "x86_64") => Some("rustbeat-macos-x86_64"),
        ("macos", "aarch64") => Some("rustbeat-macos-arm64"),
        _ => None,
    }
}

/// Si el ejecutable corre desde una carpeta `target` (salida de `cargo build`), es un build de
/// desarrollo y nunca debe autoactualizarse: lo sustituiría por un binario de release descargado,
/// perdiendo el que acaba de compilar quien lo esté desarrollando. Se trocea por `/` y `\` a la
/// vez, no con `Path::components()`, para que una ruta de Windows (con `\`) se reconozca igual
/// aunque esto corra en Linux, donde `\` no es separador de ruta.
pub fn is_dev_build(exe_path: &std::path::Path) -> bool {
    exe_path.to_string_lossy().split(['/', '\\']).any(|part| part == "target")
}

/// Interpreta "major.minor.patch" (ignorando una «v»/«V» inicial y cualquier sufijo de
/// pre-release). `None` si no tiene esa forma.
fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let s = s.trim_start_matches(['v', 'V']);
    let mut parts = s.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    Some((major, minor, patch))
}

/// La versión publicada (`tag_name` de GitHub) es estrictamente más reciente que la compilada.
/// Si cualquiera de las dos no se puede interpretar como "major.minor.patch", no se considera
/// más reciente: mejor quedarse en la versión actual que arriesgarse a una descarga en bucle, o
/// a un downgrade, por una comparación que no entiende el formato.
pub fn tag_is_newer(current_version: &str, tag_name: &str) -> bool {
    match (parse_version(current_version), parse_version(tag_name)) {
        (Some(current), Some(tag)) => tag > current,
        _ => false,
    }
}

/// Por debajo de esto, una descarga no puede ser un binario real de Rustbeat (pesan 14-20 MB):
/// es señal de una descarga truncada o cortada a medias, nunca algo que sustituya al ejecutable
/// que sí funciona.
pub const MIN_PLAUSIBLE_BINARY_BYTES: u64 = 1_000_000;

pub fn looks_like_a_real_binary(len: u64) -> bool {
    len >= MIN_PLAUSIBLE_BINARY_BYTES
}

/// Ruta del ejecutable que hay que sustituir. Dentro de un AppImage, `APPIMAGE` (puesta por su
/// runtime) apunta al archivo `.AppImage` exterior, en una carpeta normal de verdad: hay que
/// sustituir ESE archivo, nunca el binario interior, que vive de solo lectura dentro del squashfs
/// montado (`current_exe()` resolvería ahí dentro, y cualquier intento de escribir falla). Fuera
/// de un AppImage no hay `APPIMAGE`, y el ejecutable a sustituir es el propio proceso en marcha.
pub fn target_path(appimage_env: Option<&str>, current_exe: &std::path::Path) -> std::path::PathBuf {
    match appimage_env {
        Some(p) if !p.is_empty() => std::path::PathBuf::from(p),
        _ => current_exe.to_path_buf(),
    }
}

/// Ruta del archivo temporal donde se descarga la actualización antes de aplicarla: al lado del
/// archivo que se va a sustituir (mismo sistema de archivos, para que sustituirlo al final sea un
/// `rename` atómico, sin copia entre discos) y con el pid del proceso que la descarga en el
/// nombre, para que dos instancias corriendo a la vez no se pisen la descarga la una a la otra.
pub fn staging_path_for(target: &std::path::Path, pid: u32) -> std::path::PathBuf {
    let dir = target.parent().unwrap_or_else(|| std::path::Path::new("."));
    let file_name = target.file_name().and_then(|n| n.to_str()).unwrap_or("rustbeat");
    dir.join(format!(".{file_name}.update-{pid}"))
}

#[derive(serde::Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<ReleaseAsset>,
}

#[derive(serde::Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: String,
}

/// Límite más alto que el que trae `ureq` por defecto (~10 MiB): los binarios de Rustbeat pesan
/// 14-20 MB y se quedarían truncados con el límite de serie.
const MAX_DOWNLOAD_BYTES: u64 = 64 * 1024 * 1024;

/// `ureq::get`/`ureq::post` (las funciones sueltas del crate) siempre usan el agente global por
/// defecto, que a su vez siempre usa el proveedor TLS Rustls sin importar qué features de Cargo
/// estén compiladas. Como este proyecto compila `ureq` con `native-tls` (para no arrastrar
/// `aws-lc-rs`/`aws-lc-sys`, que necesitan `cmake`/`nasm`), hay que construir el agente a mano
/// pidiendo explícitamente `TlsProvider::NativeTls`.
fn https_agent() -> ureq::Agent {
    ureq::config::Config::builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        )
        .build()
        .new_agent()
}

/// Actualización descargada y lista para aplicar, a la espera de un momento seguro para hacerlo
/// (ver `apply_pending_update`).
struct StagedUpdate {
    staging_path: std::path::PathBuf,
    target_path: std::path::PathBuf,
    is_appimage: bool,
}

static STAGED_UPDATE: std::sync::Mutex<Option<StagedUpdate>> = std::sync::Mutex::new(None);

/// Comprueba si hay una versión nueva y, si la hay, la descarga y la deja preparada junto al
/// ejecutable que habrá que sustituir — pero sin sustituir nada todavía, eso lo hace
/// `apply_pending_update` en un momento seguro. Nunca bloquea: la llama `spawn_background_check`
/// desde un hilo aparte. `github_api_base`, `appimage_env`, `current_exe` y `pid` son parámetros
/// en vez de leerse directamente del entorno/proceso, para poder probar esta lógica sin tocar la
/// red real ni el proceso real.
fn check_and_stage_update(
    github_api_base: &str,
    appimage_env: Option<&str>,
    current_exe: &std::path::Path,
    pid: u32,
) -> Result<Option<std::path::PathBuf>, String> {
    let agent = https_agent();
    let url = format!("{github_api_base}/repos/aemon1977/Rustbeat/releases/latest");
    let body: String = agent
        .get(&url)
        .header("User-Agent", "Rustbeat-Updater")
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    let release: Release = serde_json::from_str(&body).map_err(|e| e.to_string())?;

    if !tag_is_newer(env!("CARGO_PKG_VERSION"), &release.tag_name) {
        return Ok(None);
    }
    let Some(asset_name) = asset_name_for(std::env::consts::OS, std::env::consts::ARCH) else {
        return Ok(None);
    };
    let Some(asset) = release.assets.iter().find(|a| a.name == asset_name) else {
        return Ok(None);
    };

    let bytes: Vec<u8> = agent
        .get(&asset.browser_download_url)
        .header("User-Agent", "Rustbeat-Updater")
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .with_config()
        .limit(MAX_DOWNLOAD_BYTES)
        .read_to_vec()
        .map_err(|e| e.to_string())?;

    if !looks_like_a_real_binary(bytes.len() as u64) {
        return Err("descarga sospechosamente pequeña".to_string());
    }

    let target = target_path(appimage_env, current_exe);
    let staging_path = staging_path_for(&target, pid);
    std::fs::write(&staging_path, &bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staging_path, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }

    Ok(Some(staging_path))
}

/// Hilo de fuego y olvido: se lanza una vez al arrancar, nunca bloquea la ventana principal, y si
/// falla por lo que sea (sin red, API caída, descarga mala...) se traga el error salvo dejar
/// constancia en stderr para poder diagnosticarlo después. Un build de desarrollo (dentro de una
/// carpeta `target`, ver `is_dev_build`) ni siquiera llega a lanzar el hilo. Solo deja la
/// actualización descargada y preparada (ver `StagedUpdate`); aplicarla es cosa de
/// `apply_pending_update`.
pub fn spawn_background_check() {
    let Ok(exe) = std::env::current_exe() else { return };
    if is_dev_build(&exe) {
        return;
    }
    std::thread::spawn(move || {
        let appimage_env = std::env::var("APPIMAGE").ok();
        let pid = std::process::id();
        match check_and_stage_update("https://api.github.com", appimage_env.as_deref(), &exe, pid) {
            Ok(Some(staging_path)) => {
                let staged = StagedUpdate {
                    staging_path,
                    target_path: target_path(appimage_env.as_deref(), &exe),
                    is_appimage: appimage_env.is_some(),
                };
                *STAGED_UPDATE.lock().unwrap() = Some(staged);
            }
            Ok(None) => {}
            Err(e) => eprintln!("Autoactualización: {e}"),
        }
    });
}

/// Si `spawn_background_check` dejó una actualización descargada, la aplica ahora. Debe llamarse
/// justo antes de que el proceso termine (al volver de `eframe::run_native`, con la ventana ya
/// cerrada), nunca a mitad de sesión: así el ejecutable que resuelve `current_exe()` (el supervisor
/// de caídas al relanzar tras un cierre inesperado, el host remoto de plugins al lanzarse) no
/// cambia mientras la sesión sigue en marcha. Dentro de un AppImage, el archivo exterior se
/// sustituye con un simple `rename` (nada lo tiene abierto como ejecutable en marcha, el binario
/// que corre de verdad es el de dentro del squashfs montado, de solo lectura); fuera de uno, hace
/// falta `self_replace` para sustituir el propio ejecutable en marcha.
pub fn apply_pending_update() {
    let Some(staged) = STAGED_UPDATE.lock().unwrap().take() else {
        return;
    };
    let result = if staged.is_appimage {
        std::fs::rename(&staged.staging_path, &staged.target_path).map_err(|e| e.to_string())
    } else {
        self_replace::self_replace(&staged.staging_path).map_err(|e| e.to_string())
    };
    if let Err(e) = result {
        eprintln!("Autoactualización: no se pudo aplicar: {e}");
        let _ = std::fs::remove_file(&staged.staging_path);
        return;
    }
    if !staged.is_appimage {
        let _ = std::fs::remove_file(&staged.staging_path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_name_for_known_platforms() {
        assert_eq!(asset_name_for("linux", "x86_64"), Some("Rustbeat-x86_64.AppImage"));
        assert_eq!(asset_name_for("windows", "x86_64"), Some("rustbeat-windows-x86_64.exe"));
        assert_eq!(asset_name_for("macos", "x86_64"), Some("rustbeat-macos-x86_64"));
        assert_eq!(asset_name_for("macos", "aarch64"), Some("rustbeat-macos-arm64"));
    }

    #[test]
    fn asset_name_for_unknown_platform_is_none() {
        assert_eq!(asset_name_for("freebsd", "x86_64"), None);
        assert_eq!(asset_name_for("linux", "arm"), None);
    }

    #[test]
    fn is_dev_build_detects_a_cargo_target_dir() {
        assert!(is_dev_build(std::path::Path::new("/home/user/proyecto/target/release/rustbeat")));
        assert!(is_dev_build(std::path::Path::new(r"C:\Users\shalt\Documents\Rustbeat\target\release\rustbeat.exe")));
        assert!(!is_dev_build(std::path::Path::new("/opt/rustbeat/rustbeat")));
    }

    #[test]
    fn tag_is_newer_ignores_the_v_prefix_but_requires_a_higher_version() {
        assert!(!tag_is_newer("0.2.1", "v0.2.1"));
        assert!(!tag_is_newer("0.2.1", "0.2.1"));
        assert!(tag_is_newer("0.2.1", "v0.2.2"));
    }

    #[test]
    fn tag_is_newer_rejects_a_downgrade() {
        // Una build 0.2.3 copiada fuera de `target/` antes de que exista su release no debe
        // dejarse sustituir por la 0.2.2 ya publicada, ni entrar en un bucle de descarga si el
        // asset de una release ya instalada se resube sin cambiar de versión.
        assert!(!tag_is_newer("0.2.3", "v0.2.2"));
        assert!(!tag_is_newer("0.2.2", "v0.2.2"));
    }

    #[test]
    fn tag_is_newer_is_false_when_either_side_fails_to_parse() {
        assert!(!tag_is_newer("0.2.1", "latest"));
        assert!(!tag_is_newer("dev", "v0.2.2"));
    }

    #[test]
    fn target_path_prefers_the_appimage_env_over_current_exe() {
        let current_exe = std::path::Path::new("/tmp/.mount_abc123/usr/bin/rustbeat");
        assert_eq!(
            target_path(Some("/home/user/Rustbeat-x86_64.AppImage"), current_exe),
            std::path::PathBuf::from("/home/user/Rustbeat-x86_64.AppImage")
        );
    }

    #[test]
    fn target_path_falls_back_to_current_exe_without_appimage_env() {
        let current_exe = std::path::Path::new("/opt/rustbeat/rustbeat");
        assert_eq!(target_path(None, current_exe), current_exe.to_path_buf());
    }

    #[test]
    fn staging_path_for_lives_next_to_the_target_with_the_pid_in_the_name() {
        let target = std::path::Path::new("/home/user/Rustbeat-x86_64.AppImage");
        let staging = staging_path_for(target, 4242);
        assert_eq!(staging.parent(), Some(std::path::Path::new("/home/user")));
        assert_eq!(staging.file_name().unwrap().to_str().unwrap(), ".Rustbeat-x86_64.AppImage.update-4242");
    }

    #[test]
    fn looks_like_a_real_binary_rejects_truncated_downloads() {
        assert!(!looks_like_a_real_binary(0));
        assert!(!looks_like_a_real_binary(1024));
        assert!(looks_like_a_real_binary(14_878_720));
    }

    #[test]
    fn https_agent_can_reach_a_real_https_endpoint() {
        // `ureq::get` (la función suelta) usa el agente global, que siempre usa Rustls sin
        // importar qué features de Cargo estén compiladas; con solo `native-tls` compilado eso
        // falla con "provider Rustls requires feature: rustls". `https_agent()` debe evitarlo.
        let result = https_agent()
            .get("https://api.github.com")
            .header("User-Agent", "Rustbeat-Updater")
            .call();
        assert!(result.is_ok(), "esperaba una llamada https correcta, obtuve: {:?}", result.err());
    }

    #[test]
    fn check_and_stage_update_fails_quietly_without_a_reachable_api() {
        // Puerto improbable, sin nada escuchando: debe volver Err sin entrar en pánico ni colgarse.
        let current_exe = std::path::Path::new("/opt/rustbeat/rustbeat");
        let result = check_and_stage_update("http://127.0.0.1:1", None, current_exe, 1);
        assert!(result.is_err());
    }

    #[test]
    fn apply_pending_update_does_nothing_without_anything_staged() {
        // Sin llamada previa a `check_and_stage_update` que deje algo listo, no debe intentar
        // sustituir ni tocar ningún archivo.
        apply_pending_update();
    }

    #[test]
    fn apply_pending_update_replaces_the_appimage_file_with_a_plain_rename() {
        // El binario interior de un AppImage vive de solo lectura dentro del squashfs montado:
        // `self_replace` no puede escribir ahí (es justo el bug que esto arregla). Para el caso
        // AppImage, sustituir el archivo exterior con un `rename` normal nunca toca ese montaje.
        let dir = std::env::temp_dir().join(format!(
            "rustbeat-test-appimage-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("Rustbeat-x86_64.AppImage");
        std::fs::write(&target, b"version vieja").unwrap();
        let staging = staging_path_for(&target, std::process::id());
        std::fs::write(&staging, b"version nueva").unwrap();

        *STAGED_UPDATE.lock().unwrap() = Some(StagedUpdate {
            staging_path: staging.clone(),
            target_path: target.clone(),
            is_appimage: true,
        });
        apply_pending_update();

        assert_eq!(std::fs::read(&target).unwrap(), b"version nueva");
        assert!(!staging.exists(), "el archivo temporal debe quedar renombrado, no duplicado");
        assert!(STAGED_UPDATE.lock().unwrap().is_none(), "no debe quedar nada pendiente tras aplicarla");

        std::fs::remove_dir_all(&dir).unwrap();
    }
}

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

/// La versión publicada (`tag_name` de GitHub, con o sin «v» por delante) es distinta de la
/// compilada. No es una comparación de "más reciente que": basta con que no coincidan, porque
/// las propias releases del proyecto siempre van hacia delante.
pub fn tag_differs(current_version: &str, tag_name: &str) -> bool {
    tag_name.trim_start_matches(['v', 'V']) != current_version
}

/// Por debajo de esto, una descarga no puede ser un binario real de Rustbeat (pesan 14-20 MB):
/// es señal de una descarga truncada o cortada a medias, nunca algo que sustituya al ejecutable
/// que sí funciona.
pub const MIN_PLAUSIBLE_BINARY_BYTES: u64 = 1_000_000;

pub fn looks_like_a_real_binary(len: u64) -> bool {
    len >= MIN_PLAUSIBLE_BINARY_BYTES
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

/// Comprueba si hay una versión nueva y, si la hay, se sustituye a sí mismo por ella. Nunca
/// bloquea: la llama `spawn_background_check` desde un hilo aparte. `github_api_base` es
/// parametrizable para poder apuntar a un host inexistente en los tests, sin tocar la red real.
fn check_and_self_update(github_api_base: &str) -> Result<(), String> {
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

    if !tag_differs(env!("CARGO_PKG_VERSION"), &release.tag_name) {
        return Ok(());
    }
    let Some(asset_name) = asset_name_for(std::env::consts::OS, std::env::consts::ARCH) else {
        return Ok(());
    };
    let Some(asset) = release.assets.iter().find(|a| a.name == asset_name) else {
        return Ok(());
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

    let tmp_path = std::env::temp_dir().join(format!("rustbeat-update-{}", release.tag_name));
    std::fs::write(&tmp_path, &bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }

    self_replace::self_replace(&tmp_path).map_err(|e| e.to_string())?;
    std::fs::remove_file(&tmp_path).map_err(|e| e.to_string())?;
    Ok(())
}

/// Hilo de fuego y olvido: se lanza una vez al arrancar, nunca bloquea la ventana principal, y si
/// falla por lo que sea (sin red, API caída, descarga mala...) se traga el error salvo dejar
/// constancia en stderr para poder diagnosticarlo después. Un build de desarrollo (dentro de una
/// carpeta `target`, ver `is_dev_build`) ni siquiera llega a lanzar el hilo.
pub fn spawn_background_check() {
    let Ok(exe) = std::env::current_exe() else { return };
    if is_dev_build(&exe) {
        return;
    }
    std::thread::spawn(|| {
        if let Err(e) = check_and_self_update("https://api.github.com") {
            eprintln!("Autoactualización: {e}");
        }
    });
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
    fn tag_differs_ignores_the_v_prefix() {
        assert!(!tag_differs("0.2.1", "v0.2.1"));
        assert!(!tag_differs("0.2.1", "0.2.1"));
        assert!(tag_differs("0.2.1", "v0.2.2"));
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
    fn check_and_self_update_fails_quietly_without_a_reachable_api() {
        // Puerto improbable, sin nada escuchando: debe volver Err sin entrar en pánico ni colgarse.
        let result = check_and_self_update("http://127.0.0.1:1");
        assert!(result.is_err());
    }
}

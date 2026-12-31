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
}

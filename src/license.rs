//! Comprueba las licencias de Rustbeat: el mismo sistema (contenedor PHP + libsodium) que ya se usa
//! para otros programas, con su propio programa, prefijo y par de claves Ed25519 ahí dentro.
//! Formato de una licencia: `PREFIJO-AAAAMMDD-DDD-nonce-firma` (firma en base64 "url safe").
//! Aquí solo se puede comprobar la firma, nunca fabricar una licencia: la clave secreta está
//! solo en ese contenedor, nunca en este código.
use base64::Engine;
use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD as B64_URL};
use ed25519_dalek::{Signature, VerifyingKey};

/// Prefijo que debe llevar una licencia de este programa (así no cuela la de otro)
pub const PREFIX: &str = "DAW";

const KEY_LEN: usize = 44;
/// Clave pública del programa «daw» en el creador de licencias, en base64 estándar (con relleno),
/// guardada con un XOR simple para que no aparezca como texto plano en el ejecutable.
const PUBLIC_KEY_OBFUSCATED: [u8; KEY_LEN] =
    xor_bytes(*b"BBYziA+xGccxT8Ct9bzGStQvHTk/5p1fEHcDUYg7B6k=");
const OBFUSCATION_KEY: u8 = 0x5A;

const fn xor_bytes(mut bytes: [u8; KEY_LEN]) -> [u8; KEY_LEN] {
    let mut i = 0;
    while i < KEY_LEN {
        bytes[i] ^= OBFUSCATION_KEY;
        i += 1;
    }
    bytes
}

fn public_key() -> Result<VerifyingKey, String> {
    let plain = xor_bytes(PUBLIC_KEY_OBFUSCATED);
    let text = std::str::from_utf8(&plain).map_err(|_| "licencias sin configurar")?;
    let bytes = B64.decode(text).map_err(|_| "licencias sin configurar")?;
    let array: [u8; 32] = bytes.try_into().map_err(|_| "licencias sin configurar")?;
    VerifyingKey::from_bytes(&array).map_err(|_| "licencias sin configurar".to_string())
}

pub struct LicenseStatus {
    /// Caducidad en segundos desde la época Unix; None = sin caducidad
    pub expires: Option<u64>,
}

/// Comprueba la firma de una licencia (con la clave pública de Rustbeat) y, si lleva caducidad,
/// que no haya pasado ya. El nombre del cliente no va en la licencia en sí: solo queda anotado en
/// el historial del creador de licencias, para que tú lo veas.
pub fn verify(license: &str) -> Result<LicenseStatus, String> {
    let license = license.trim();
    // Los 4 primeros campos nunca llevan '-'; el 5º (la firma, en base64 "url safe") puede llevarlo,
    // así que se separa en como mucho 5 trozos y el último se queda entero.
    let parts: Vec<&str> = license.splitn(5, '-').collect();
    let [prefix, date, duration, nonce, sig_b64] = parts[..] else {
        return Err("Licencia con un formato incorrecto".into());
    };
    if prefix != PREFIX {
        return Err("Esta licencia no es de Rustbeat".into());
    }
    if date.len() != 8 || !date.bytes().all(|b| b.is_ascii_digit()) {
        return Err("Licencia dañada".into());
    }
    if duration.len() != 3 || !duration.bytes().all(|b| b.is_ascii_digit()) {
        return Err("Licencia dañada".into());
    }
    if nonce.len() != 16 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Licencia dañada".into());
    }
    let payload = format!("{prefix}|{date}|{duration}|{nonce}");
    let sig_bytes = B64_URL.decode(sig_b64).map_err(|_| "Licencia dañada")?;
    let sig_bytes: [u8; 64] = sig_bytes.as_slice().try_into().map_err(|_| "Licencia dañada")?;
    let sig = Signature::from_bytes(&sig_bytes);
    public_key()?
        .verify_strict(payload.as_bytes(), &sig)
        .map_err(|_| "Esta licencia no es válida")?;

    let duration: u32 = duration.parse().map_err(|_| "Licencia dañada")?;
    let expires = if duration == 0 {
        None
    } else {
        let year: i32 = date[0..4].parse().map_err(|_| "Licencia dañada")?;
        let month: u32 = date[4..6].parse().map_err(|_| "Licencia dañada")?;
        let day: u32 = date[6..8].parse().map_err(|_| "Licencia dañada")?;
        let start = days_from_civil(year, month, day).ok_or("Licencia dañada")? * 86400;
        Some(start + duration as u64 * 86400)
    };
    if let Some(exp) = expires {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if now > exp {
            return Err("Esta licencia caducó".into());
        }
    }
    Ok(LicenseStatus { expires })
}

/// Días desde la época Unix para una fecha de calendario (algoritmo de Howard Hinnant, sin tablas,
/// válido para cualquier fecha del calendario gregoriano). Devuelve segundos * 0 + días, como u64.
fn days_from_civil(y: i32, m: u32, d: u32) -> Option<u64> {
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as i64; // [0, 399]
    let mp = ((m as i64 + 9) % 12) as i64; // [0, 11]
    let doy = (153 * mp + 2) / 5 + d as i64 - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    let days = era * 146097 + doe - 719468; // días desde 1970-01-01
    (days >= 0).then_some(days as u64)
}

fn license_path() -> std::path::PathBuf {
    crate::files::config_dir().join("license.key")
}

/// La licencia guardada, si hay una y sigue siendo válida
pub fn load() -> Option<LicenseStatus> {
    let text = std::fs::read_to_string(license_path()).ok()?;
    verify(&text).ok()
}

/// Guarda una licencia nueva (sustituye a la anterior) tras comprobar que es válida
pub fn save(license: &str) -> Result<LicenseStatus, String> {
    let status = verify(license)?;
    let dir = crate::files::config_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(license_path(), license.trim()).map_err(|e| e.to_string())?;
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_from_civil_matches_known_unix_days() {
        assert_eq!(days_from_civil(1970, 1, 1), Some(0));
        assert_eq!(days_from_civil(2026, 4, 11), Some(20554));
        assert_eq!(days_from_civil(2000, 3, 1), Some(11017));
    }

    #[test]
    fn garbage_is_rejected_without_panicking() {
        assert!(verify("esto no es una licencia").is_err());
        assert!(verify("").is_err());
        assert!(verify("DAW-2026-mal").is_err());
        assert!(verify("OTRO-20260411-365-0011223344556677-abc").is_err());
    }

    #[test]
    fn a_well_formed_but_unsigned_license_is_rejected() {
        let fake = "DAW-20260411-000-0011223344556677-YWJj";
        assert!(verify(fake).is_err());
    }

    #[test]
    fn a_real_license_signed_by_the_license_creator_verifies() {
        // emitida de verdad con el creador de licencias, programa "daw", sin caducidad
        let real = "DAW-20260101-000-9ce3fe6077e61773-xxKJzFn3Frp_5s3PNp110XaX3hol4mgJhmk55DPb2AS0AEKjfWle36SV4bIovDi5CSGK8GKnRYhKHBH22hCRDw";
        let status = verify(real).expect("una licencia real y sin caducidad debe ser válida");
        assert_eq!(status.expires, None);
    }
}

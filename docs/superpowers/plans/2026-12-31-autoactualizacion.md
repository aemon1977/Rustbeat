# Autoactualización de Rustbeat Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Al arrancar, Rustbeat comprueba en segundo plano si hay una versión más nueva publicada en GitHub Releases y, si la hay, se sustituye a sí mismo en el disco con el binario nuevo (efecto visible en el próximo arranque, nunca a mitad de la sesión actual).

**Architecture:** Un hilo aparte, lanzado desde `main()` justo después de la puerta del supervisor (para no correr nunca en el proceso supervisor, solo en el proceso real de la app), pide `GET /repos/aemon1977/Rustbeat/releases/latest` a la API de GitHub, compara el `tag_name` con `env!("CARGO_PKG_VERSION")`, descarga el binario suelto de esta plataforma/arquitectura si son distintos, y llama a `self_replace::self_replace` sobre el ejecutable actual. Cualquier fallo (sin red, API caída, binario demasiado pequeño...) se registra por `eprintln!` y se abandona en silencio: la ventana ya está abierta de todas formas, porque el hilo nunca la bloquea.

**Tech Stack:** Rust, `ureq` (cliente HTTP bloqueante, sin runtime async — el proyecto no usa async en ningún otro sitio), `self-replace` (crate `self_replace`, sustitución del ejecutable en marcha), `serde_json` (ya en el proyecto).

**Spec:** Diseño corto aprobado por el usuario en la conversación (sin documento aparte): comprobación en segundo plano sin bloquear el arranque, sustitución silenciosa efectiva en el próximo arranque, sin verificación de firma/checksum por ahora, mismo comportamiento en Windows/Linux/macOS.

## Global Constraints

- No bloquea nunca la apertura de la ventana principal: toda la red/descarga va en un `std::thread::spawn` aparte.
- Nunca se autoactualiza un build de desarrollo: si la ruta de `std::env::current_exe()` contiene un componente `target` (la carpeta de salida de `cargo build`), se aborta sin tocar nada. Esto es lo que protege los checkouts de desarrollo reales de este proyecto (este repo y `C:\Users\shalt\Documents\Rustbeat` en el minipc, ver memoria `minipc-estudio-real`).
- Cualquier fallo (red, parseo, descarga, tamaño sospechoso) se traga en silencio para el usuario; solo se deja constancia por `eprintln!` para poder diagnosticarlo después (mismo patrón ya usado en el diagnóstico del panel ASIO, `src/audio_settings.rs`).
- Sin verificación de firma ni checksum del binario descargado por ahora (decisión explícita del diseño aprobado).
- Nombres de asset fijos por plataforma/arquitectura (deben coincidir exactamente con lo que se sube a cada release de GitHub):
  - Linux x86_64: `Rustbeat-x86_64.AppImage` (ya existe tal cual)
  - Windows x86_64: `rustbeat-windows-x86_64.exe` (asset nuevo, suelto, aparte del `.zip` que ya se sube)
  - macOS x86_64: `rustbeat-macos-x86_64` (asset nuevo, suelto, aparte del `.zip`)
  - macOS arm64: `rustbeat-macos-arm64` (asset nuevo, suelto, aparte del `.zip`)
  - Cualquier otra combinación de plataforma/arquitectura: no se comprueba nada, se omite.
- Nuevas dependencias en `Cargo.toml`: `ureq` (última serie 3.x estable en el momento de implementar; comprobar en crates.io/docs.rs) y `self-replace` (crate Rust `self_replace`, última 1.x). `serde_json` ya está en el proyecto.
- El límite por defecto de `ureq` para leer un cuerpo de respuesta entero (~10 MiB en la serie 3.x) hay que subirlo explícitamente (al menos 64 MiB) antes de descargar el binario: los binarios de Rustbeat pesan 14-20 MB y se quedarían truncados con el límite por defecto.
- La API de GitHub exige cabecera `User-Agent` (si no, responde 403): usar `"Rustbeat-Updater"`.

## Review Focus

- Un build de desarrollo (este repo, o el checkout del minipc) no debe autoactualizarse nunca y sustituirse por un binario de release descargado: cubierto por `is_dev_build` y su test con una ruta real de `target/release/`.
- Sin red o con la API de GitHub caída, la app debe seguir abriendo con normalidad, sin ningún diálogo de error ni cuelgue: cubierto apuntando `check_and_self_update` a un host inexistente en el test y comprobando que vuelve `Err` sin entrar en pánico.
- Un tag que solo difiere de la versión compilada en el prefijo `v` (`v0.2.1` frente a `0.2.1`) no debe disparar una descarga innecesaria: cubierto por el test de `tag_differs`.
- Una plataforma/arquitectura sin asset conocido (lo que sea que no sea Windows/Linux/macOS x86_64 o macOS arm64) debe omitir la comprobación sin fallar: cubierto por el test de `asset_name_for` con una combinación desconocida.
- Una descarga truncada o vacía (por ejemplo, un corte de red a mitad) no debe sustituir el ejecutable que sí funciona por un archivo roto e inarrancable: cubierto por `looks_like_a_real_binary` y su test con tamaños pequeños.

---

### Task 1: Lógica pura de decisión (`src/updater.rs`)

**Files:**
- Create: `src/updater.rs`
- Modify: `Cargo.toml` (añadir `ureq` y `self-replace` a `[dependencies]`)
- Modify: `src/main.rs:7-50` (añadir `mod updater;` en la lista de módulos, orden alfabético junto a `ui;`)
- Test: inline, `#[cfg(test)] mod tests` al final de `src/updater.rs` (mismo patrón que el resto de archivos del proyecto, p. ej. `src/audio_settings.rs`)

**Interfaces:**
- Produces:
  - `pub fn asset_name_for(os: &str, arch: &str) -> Option<&'static str>`
  - `pub fn is_dev_build(exe_path: &std::path::Path) -> bool`
  - `pub fn tag_differs(current_version: &str, tag_name: &str) -> bool`
  - `pub const MIN_PLAUSIBLE_BINARY_BYTES: u64 = 1_000_000;`
  - `pub fn looks_like_a_real_binary(len: u64) -> bool`

- [ ] **Step 1: Añadir dependencias**

En `Cargo.toml`, bajo `[dependencies]`: añadir `ureq` (última 3.x) y `self-replace` (última 1.x, se importa como `self_replace`). Comprobar los números de versión exactos en crates.io antes de fijarlos (no inventarlos).

- [ ] **Step 2: Escribir los tests que fallan**

```rust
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
```

- [ ] **Step 3: Ejecutar los tests y comprobar que fallan**

Run: `cargo test --lib updater:: 2>&1 | tail -20`
Expected: FAIL (no existe el módulo/las funciones todavía)

- [ ] **Step 4: Implementar las cinco funciones en `src/updater.rs`**

`asset_name_for`: `match (os, arch)` sobre los cuatro pares fijados en Global Constraints, `_ => None` para el resto. `is_dev_build`: trocear `exe_path.to_string_lossy()` por `/` y `\` a la vez (`split(['/', '\\'])`) y mirar si algún trozo es exactamente `"target"` — necesario para que el test con la ruta de Windows (con `\`) dé el resultado correcto aunque los tests corran en Linux, donde `Path::components()` no reconoce `\` como separador y trataría toda la ruta como un solo trozo. `tag_differs`: quitar un posible `v`/`V` inicial de `tag_name` con `trim_start_matches` y comparar `!=` con `current_version`. `looks_like_a_real_binary`: `len >= MIN_PLAUSIBLE_BINARY_BYTES`.

- [ ] **Step 5: Ejecutar los tests y comprobar que pasan**

Run: `cargo test --lib updater:: 2>&1 | tail -20`
Expected: PASS, 5 tests ok

- [ ] **Step 6: Commit**

```bash
git add Cargo.toml Cargo.lock src/main.rs src/updater.rs
git commit -m "Lógica pura de decisión para la autoactualización"
```

---

### Task 2: Comprobación en red, descarga y sustitución

**Files:**
- Modify: `src/updater.rs` (añadir la orquestación sobre las funciones de la Task 1)
- Modify: `src/main.rs` (llamar a `updater::spawn_background_check()` justo después de la puerta del supervisor, antes de `files::migrate_old_config()`)
- Test: inline en `src/updater.rs`, añadidos al mismo `mod tests`

**Interfaces:**
- Consumes (de la Task 1): `asset_name_for`, `is_dev_build`, `tag_differs`, `looks_like_a_real_binary`, `MIN_PLAUSIBLE_BINARY_BYTES`
- Produces:
  - `pub fn spawn_background_check()` — sin argumentos, pensada para llamarse una vez desde `main()`
  - `fn check_and_self_update(github_api_base: &str) -> Result<(), String>` — con la base de la API como parámetro para poder apuntarla a un host falso en el test; `spawn_background_check` la llama con `"https://api.github.com"`

- [ ] **Step 1: Escribir el test que falla**

```rust
#[test]
fn check_and_self_update_fails_quietly_without_a_reachable_api() {
    // Puerto improbable, sin nada escuchando: debe volver Err sin entrar en pánico ni colgarse.
    let result = check_and_self_update("http://127.0.0.1:1");
    assert!(result.is_err());
}
```

- [ ] **Step 2: Ejecutar el test y comprobar que falla**

Run: `cargo test --lib updater::tests::check_and_self_update_fails_quietly_without_a_reachable_api -- --nocapture`
Expected: FAIL (la función no existe todavía)

- [ ] **Step 3: Implementar `check_and_self_update` y `spawn_background_check` en `src/updater.rs`**

`check_and_self_update`:
1. `let exe = std::env::current_exe().map_err(|e| e.to_string())?;` — si `is_dev_build(&exe)`, `return Ok(())` de inmediato (nada que hacer, no es un fallo).
2. `GET {github_api_base}/repos/aemon1977/Rustbeat/releases/latest` con `ureq`, cabecera `User-Agent: Rustbeat-Updater`; parsear el cuerpo con `serde_json` a una estructura con `tag_name: String` y `assets: Vec<{ name: String, browser_download_url: String }>`.
3. Si `!tag_differs(env!("CARGO_PKG_VERSION"), &tag_name)`, `return Ok(())`.
4. `let Some(asset) = asset_name_for(std::env::consts::OS, std::env::consts::ARCH) else { return Ok(()) };` buscar en `assets` el elemento cuyo `name` sea ese, si no está `return Ok(())`.
5. Descargar `browser_download_url` con `ureq`, subiendo el límite por defecto del cuerpo (ver Global Constraints) a al menos 64 MiB.
6. Si `!looks_like_a_real_binary(bytes.len() as u64)`, `return Err("descarga sospechosamente pequeña".into())`.
7. Escribir los bytes a un archivo temporal (`std::env::temp_dir()`), marcarlo ejecutable en Unix (`std::fs::set_permissions`, modo `0o755`), llamar a `self_replace::self_replace(&ruta_temporal)`, y luego `std::fs::remove_file(&ruta_temporal)` (el propio crate documenta este orden).
8. Devolver `Ok(())`; cualquier error de los pasos 2-7 se propaga como `Err(String)` con `map_err`/`?`.

`spawn_background_check`: `std::thread::spawn(|| { if let Err(e) = check_and_self_update("https://api.github.com") { eprintln!("Autoactualización: {e}"); } });` sin guardar el `JoinHandle` (hilo de fuego y olvido, el proceso puede cerrarse con él a medias sin problema).

- [ ] **Step 4: Ejecutar el test y comprobar que pasa**

Run: `cargo test --lib updater:: 2>&1 | tail -20`
Expected: PASS, todos los tests de `updater` ok (los 5 de la Task 1 más este)

- [ ] **Step 5: Cablear la llamada en `main()`**

En `src/main.rs`, justo después del bloque `if std::env::var_os("RUSTBEAT_CHILD").is_none() && ... { supervise(); }` (línea ~2827-2829) y antes de `files::migrate_old_config();`: añadir `updater::spawn_background_check();`. Así nunca corre en el proceso supervisor (que nunca llega a esa línea, porque `supervise()` termina el proceso con `std::process::exit`), solo en el proceso real de la app.

- [ ] **Step 6: Compilar y pasar toda la suite**

Run: `cargo build --release && cargo test --release 2>&1 | tail -15`
Expected: compila sin warnings nuevos, `230+` tests `ok` (los que ya había más los nuevos de `updater`)

- [ ] **Step 7: Commit**

```bash
git add src/main.rs src/updater.rs
git commit -m "Comprobación en segundo plano y autoactualización silenciosa al arrancar"
```

---

### Task 3: Publicar los binarios sueltos que la Task 2 necesita descargar

**Files:**
- Modify: `.github/workflows/macos-build.yml` (paso «Adjuntar al Release»: subir también el binario suelto, no solo el `.zip`)
- No crear nada nuevo para Linux: `Rustbeat-x86_64.AppImage` ya se sube suelto tal cual a cada release (ver memoria `releases-todas-plataformas`).
- Windows no tiene CI (se compila a mano en el minipc, ver memoria `minipc-estudio-real`): este task no toca ningún workflow de Windows, pero fija la convención a seguir a mano en la próxima subida manual.

**Interfaces:**
- Consumes: los nombres de asset fijados en Global Constraints (deben coincidir carácter a carácter con lo que lee `asset_name_for` en la Task 1).

- [ ] **Step 1: Editar `.github/workflows/macos-build.yml`**

En el paso «Adjuntar al Release» (ahora mismo solo `gh release upload "${{ github.ref_name }}" "dist/rustbeat-macos-$arch.zip" --clobber`), añadir también la ruta del binario suelto ya compilado en el paso «Compilar» (`target/${{ matrix.target }}/release/rustbeat`), subido con el nombre fijado en Global Constraints: copiarlo primero a `dist/rustbeat-macos-$arch` (sin extensión) antes de subirlo, para no depender de que `gh` permita renombrar al subir.

- [ ] **Step 2: Verificar con un run manual**

Run: `gh workflow run macos-build.yml` seguido de `gh run watch <id> --exit-status`, y comprobar con `gh release view <tag más reciente>` que aparecen `rustbeat-macos-x86_64` y `rustbeat-macos-arm64` sueltos además de los `.zip`.
Expected: la Action termina en éxito y la release lista los dos assets nuevos.

- [ ] **Step 3: Commit**

```bash
git add .github/workflows/macos-build.yml
git commit -m "Sube también el binario suelto de macOS a cada release, para la autoactualización"
```

---

### Task 4: Verificación de extremo a extremo contra una release real

**Files:** ninguno (verificación manual, no cambia código)

**Interfaces:** ninguna nueva; usa `spawn_background_check` de la Task 2 tal cual queda compilado.

- [ ] **Step 1: Publicar una release de prueba con los tres binarios sueltos**

Subir a una release de GitHub (nueva, p. ej. `v0.2.2`, o reutilizando una de prueba si el usuario prefiere no cortar versión todavía) los tres binarios sueltos (Windows, macOS x2, más el AppImage de Linux que ya existe), siguiendo la norma de `releases-todas-plataformas`.

- [ ] **Step 2: Lanzar un binario compilado fuera de cualquier carpeta `target`**

Copiar el `rustbeat` o `rustbeat.exe` ya compilado (con una versión antigua, p. ej. recompilar momentáneamente con `version = "0.2.0"` en `Cargo.toml` solo para esta prueba, sin commitearlo) a una carpeta que no se llame `target` (p. ej. `/tmp/prueba-rustbeat/rustbeat`) y ejecutarlo.

Run: tras unos segundos, comprobar en los logs de consola (`eprintln!`) o relanzando el binario que el archivo en disco ha cambiado de tamaño/fecha, y que el siguiente arranque ya reporta la versión nueva (`--version`).
Expected: el binario de la carpeta de prueba queda sustituido por el de la release; un `cargo build` normal en este mismo repo (dentro de `target/`) no se ve afectado en ningún momento.

- [ ] **Step 3: Confirmar con el usuario que lo ha visto funcionar**

Nada que commitear en este paso: es la confirmación final de que el diseño aprobado funciona de verdad, no solo en los tests.

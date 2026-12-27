use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=WINDRES");
    println!("cargo:rerun-if-changed=assets/rustbeat.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("gnu")
    {
        return;
    }

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let icon_path = manifest_dir.join("assets/rustbeat.ico");
    let icon_path = icon_path
        .to_string_lossy()
        .replace('\\', "/")
        .replace('"', "\\\"");
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let resource_script = out_dir.join("rustbeat.rc");
    let resource_object = out_dir.join("rustbeat_icon.o");
    fs::write(&resource_script, format!("1 ICON \"{icon_path}\"\n"))
        .expect("write Windows icon resource script");

    let target = env::var("TARGET").expect("TARGET");
    // compilando desde Windows (MinGW) el programa se llama simplemente `windres`
    let default_windres = if target.starts_with("x86_64") && !cfg!(windows) {
        "x86_64-w64-mingw32-windres"
    } else {
        "windres"
    };
    let windres = env::var_os("WINDRES").unwrap_or_else(|| default_windres.into());
    let output = Command::new(&windres)
        .arg("--input-format=rc")
        .arg("--output-format=coff")
        .arg("-o")
        .arg(&resource_object)
        .arg(&resource_script)
        .output()
        .unwrap_or_else(|error| panic!("could not run {}: {error}", windres.to_string_lossy()));
    assert!(
        output.status.success(),
        "{} failed: {}",
        windres.to_string_lossy(),
        String::from_utf8_lossy(&output.stderr)
    );

    println!("cargo:rustc-link-arg={}", resource_object.display());
}

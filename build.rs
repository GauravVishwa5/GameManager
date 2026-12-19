use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/game_hub.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // Embed icon & Windows version metadata when targeting MinGW (windres)
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
        let res_obj = out_dir.join("app_res.o");

        let status = Command::new("windres")
            .args([
                "-i",
                "app.rc",
                "-o",
                res_obj.to_str().expect("invalid OUT_DIR path"),
                "-O",
                "coff",
            ])
            .status();

        match status {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg-bins={}", res_obj.display());
            }
            Ok(s) => {
                panic!("windres failed with exit status: {s}");
            }
            Err(e) => {
                println!("cargo:warning=windres not found ({e}); building without embedded exe icon");
            }
        }
    }
}

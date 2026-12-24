//! Links the program with the speech libraries. An ordinary build has stand-in
//! engines and needs none of this.

use std::{
    env,
    error::Error,
    path::{Path, PathBuf},
};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=SUZURI_PIPER_DIR");
    if env::var_os("CARGO_CFG_SUZURI_SPEECH").is_none() {
        return Ok(());
    }

    let piper = env::var_os("SUZURI_PIPER_DIR")
        .map(|directory| PathBuf::from(directory).join("lib"))
        .ok_or("SUZURI_PIPER_DIR is not set, use script/build-voice-helper")?;
    let transcribe = env::var_os("DEP_TRANSCRIBE_CPP_LIB_DIR")
        .map(PathBuf::from)
        .ok_or("transcribe-cpp does not tell where its libraries are")?;
    println!("cargo::rustc-link-search=native={}", piper.display());
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // Also used for the libraries of the libraries.
        println!("cargo::rustc-link-arg-bins=-Wl,-rpath,@executable_path/../Frameworks");
    } else {
        search_as_on_linux(&[&piper, &transcribe]);
    }
    Ok(())
}

fn search_as_on_linux(libraries: &[&Path]) {
    // For the linker, which looks for the libraries of the libraries.
    for directory in libraries {
        println!(
            "cargo::rustc-link-arg-bins=-Wl,-rpath-link,{}",
            directory.display()
        );
    }
    // The old kind of search path, because the new kind is not used for the
    // libraries of a library: libpiper has none of its own and needs onnxruntime.
    println!(
        "cargo::rustc-link-arg-bins=-Wl,--disable-new-dtags,-rpath,$ORIGIN/../lib/voice:$ORIGIN/../lib"
    );
}

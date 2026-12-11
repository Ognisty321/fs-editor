//! Builds the C++ media layer against the vcpkg-installed FFmpeg, libass,
//! BestSource and xxHash. `FS_DEPS_DIR` points at the vcpkg prefix (set by
//! tools/deps.ps1 / tools/deps.sh in .cargo/config.toml).

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=FS_DEPS_DIR");
    for f in [
        "src/ffi.rs",
        "cpp/fsmedia.h",
        "cpp/fsmedia.cpp",
        "cpp/script.h",
        "cpp/script.cpp",
        "cpp/vapoursynth/VapourSynth4.h",
        "cpp/vapoursynth/VSScript4.h",
        "cpp/bridge.h",
        "cpp/bridge.cpp",
    ] {
        println!("cargo:rerun-if-changed={f}");
    }
    let deps = std::env::var_os("FS_DEPS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            panic!(
                "FS_DEPS_DIR is not set. Build the C/C++ dependencies first: \
             `pwsh tools/deps.ps1` (Windows) or `tools/deps.sh` (Linux/macOS)."
            )
        });
    let include = deps.join("include");
    assert!(
        include.join("bestsource").join("videosource.h").exists(),
        "BestSource headers not found under {} — run tools/deps first",
        include.display()
    );

    let mut b = cxx_build::bridge("src/ffi.rs");
    b.file("cpp/fsmedia.cpp")
        .file("cpp/script.cpp")
        .file("cpp/bridge.cpp")
        .include(&include)
        .include(include.join("bestsource"))
        .std("c++20");
    if b.get_compiler().is_like_msvc() {
        // /EHsc: C++ exceptions are part of the API (cxx turns them into Err)
        b.flag("/EHsc")
            .flag("/utf-8")
            .flag("/permissive-")
            .flag("/Zc:__cplusplus")
            .flag("/external:anglebrackets")
            .flag("/external:W0")
            .define("NOMINMAX", None);
    }
    b.compile("fs_media_cpp");

    println!(
        "cargo:rustc-link-search=native={}",
        deps.join("lib").display()
    );
    for lib in [
        "bestsource",
        "xxhash",
        "avformat",
        "avcodec",
        "swscale",
        "swresample",
        "avutil",
        "ass",
    ] {
        println!("cargo:rustc-link-lib={lib}");
    }

    // script.cpp finds Avisynth and VapourSynth at run time: the registry on Windows, dlopen elsewhere
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" {
        println!("cargo:rustc-link-lib=advapi32");
    } else if target_os == "linux" {
        println!("cargo:rustc-link-lib=dl");
    }

    // Shared libraries where the binaries find them, so tests and the CLI run in place.
    if cfg!(windows) {
        let bin = deps.join("bin");
        // rebuilt dependencies (tools/deps) put new DLLs under the names of the old ones
        println!("cargo:rerun-if-changed={}", bin.display());
        copy_runtime(&bin, "dll");
    } else {
        // Unix has no "next to the exe" lookup: an rpath for our own tests, and the
        // directory for dependents (DEP_FS_MEDIA_CPP_LIBDIR) to do the same.
        println!(
            "cargo:rustc-link-arg=-Wl,-rpath,{}",
            deps.join("lib").display()
        );
        println!("cargo:libdir={}", deps.join("lib").display());
    }
}

/// Copies the DLLs into the profile directory (`target/<profile>`) and its `examples`, beside the
/// programs Cargo leaves there, and names the profile directory as a library search path: Cargo
/// puts a build script's search paths that lie inside the target directory on the `PATH` of what
/// `cargo test` and `cargo run` start. The test programs depend on that. Since Cargo 1.100 each is
/// built in a directory of its own (`build/<package>/<hash>/out`); before, they all stood in
/// `deps`, which still gets its copies where it exists.
fn copy_runtime(bin: &Path, ext: &str) {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    // OUT_DIR is target/<profile>/build/<package>/<hash>/out, and was build/<package>-<hash>/out
    // before Cargo 1.100: the profile directory is the parent of the nearest `build` either way
    let Some(profile_dir) = out
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "build"))
        .and_then(Path::parent)
    else {
        return;
    };
    println!("cargo:rustc-link-search=native={}", profile_dir.display());
    let Ok(entries) = std::fs::read_dir(bin) else {
        return;
    };
    let mut dirs = vec![profile_dir.to_path_buf(), profile_dir.join("examples")];
    if profile_dir.join("deps").is_dir() {
        dirs.push(profile_dir.join("deps"));
    }
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)) {
            for dir in &dirs {
                let _ = std::fs::create_dir_all(dir);
                let dst = dir.join(p.file_name().unwrap());
                let stale = match (std::fs::metadata(&dst), e.metadata()) {
                    (Ok(d), Ok(s)) => d.len() != s.len() || d.modified().ok() < s.modified().ok(),
                    _ => true,
                };
                if stale {
                    let _ = std::fs::copy(&p, &dst);
                }
            }
        }
    }
}

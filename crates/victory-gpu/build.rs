//! Fingerprints the shader translator, so that cached translations
//! (`src/shader_cache.rs`) last until the translator itself changes and not
//! only until the next build of anything.

use std::path::{Path, PathBuf};

// The cache I/O rewrite leaves the translator, key inputs and VSH1 bytes
// intact. Keep warm caches for this exact set of inputs. Any other digest,
// including a future translator or codec change, takes its own namespace.
const CACHE_IO_REWRITE: &str = "ab061730a0df663e15921c389a43aada29cd6e295ae2bb3848e4cc4ace25f4bd";
const BEFORE_CACHE_IO_REWRITE: &str = "dfb27ca369a5d75cfd07bfa890a8f750cf398e10e372d53226e254c8cd658655";

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn main() {
    let here = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let crates = here.join("..");
    let root = crates.join("..");
    // The translator, what it is built from, and the form entries are kept in.
    let mut all = vec![
        crates.join("victory-shader/Cargo.toml"),
        here.join("src/shader_cache.rs"),
        root.join("Cargo.lock"),
        root.join("rust-toolchain.toml"),
    ];
    let source = crates.join("victory-shader/src");
    println!("cargo:rerun-if-changed={}", source.display());
    files(&source, &mut all);
    all.sort();
    let mut hash = blake3::Hasher::new();
    for path in &all {
        println!("cargo:rerun-if-changed={}", path.display());
        // Names and line endings as they are in every checkout.
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let bytes: Vec<u8> = std::fs::read(path).unwrap_or_default().into_iter().filter(|&b| b != 13).collect();
        hash.update(name.as_bytes());
        hash.update(&(bytes.len() as u64).to_le_bytes());
        hash.update(&bytes);
    }
    println!("cargo:rerun-if-changed=build.rs");
    let digest = hash.finalize().to_hex();
    let fingerprint = match digest.as_str() {
        CACHE_IO_REWRITE => BEFORE_CACHE_IO_REWRITE,
        current => current,
    };
    println!("cargo:rustc-env=VICTORY_TRANSLATOR={fingerprint}");
}

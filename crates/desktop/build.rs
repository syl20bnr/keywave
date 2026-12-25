//! Compiles the page of the switch popup, see `popup/`, for `src/popup.rs`.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // Linux doesn't show the page.
    #[cfg(any(windows, target_os = "macos"))]
    if ["windows", "macos"].contains(&&*std::env::var("CARGO_CFG_TARGET_OS").unwrap()) {
        page::build();
    }
}

#[cfg(any(windows, target_os = "macos"))]
mod page {
    use std::{
        env, fs,
        path::{Path, PathBuf},
        process::Command,
    };

    pub fn build() {
        let var = |name| PathBuf::from(env::var_os(name).expect("Cargo sets it"));
        let source = var("CARGO_MANIFEST_DIR").join("../../popup");
        let out = var("OUT_DIR");
        for path in [
            "src",
            "fonts",
            "Cargo.toml",
            "Cargo.lock",
            "build.rs",
            "index.html",
        ] {
            println!("cargo:rerun-if-changed={}", source.join(path).display());
        }
        println!("cargo:rerun-if-changed=icons");

        let wasm = compile(&source, &out);
        let page = out.join("page");
        let _ = fs::remove_dir_all(&page);
        wasm_bindgen_cli_support::Bindgen::new()
            .input_path(wasm)
            .web(true)
            .expect("one kind of output")
            .typescript(false)
            .remove_name_section(true)
            .remove_producers_section(true)
            .generate(&page)
            .expect("wasm-bindgen has the version in popup/Cargo.toml");
        for file in ["index.html", "fonts/IBMPlexSans-Bold.woff2"] {
            let path = source.join(file);
            fs::copy(&path, page.join(path.file_name().unwrap())).unwrap();
        }

        let mut files = vec![];
        list(&page, "", &mut files);
        let table = format!(
            "pub static FILES: &[(&str, &[u8])] = &[\n{}];\n",
            files.concat()
        );
        fs::write(out.join("page.rs"), table).unwrap();
    }

    fn compile(source: &Path, out: &Path) -> PathBuf {
        // Every profile shares one build of the page beside its own folder.
        let target = out
            .ancestors()
            .find(|folder| folder.join("CACHEDIR.TAG").is_file())
            .unwrap_or(out)
            .join("popup");
        let mut cargo = Command::new(env::var_os("CARGO").expect("Cargo sets it"));
        // Settings for the app, such as those of Clippy, do not suit the page.
        for (name, _) in env::vars_os() {
            let text = name.to_string_lossy();
            if text.contains("RUSTFLAGS")
                || text.starts_with("CARGO_PROFILE_")
                || text.starts_with("CARGO_TARGET_")
                || [
                    "RUSTC",
                    "RUSTC_WORKSPACE_WRAPPER",
                    "CARGO_BUILD_TARGET",
                    "CLIPPY_ARGS",
                ]
                .contains(&&*text)
            {
                cargo.env_remove(&name);
            }
        }
        let status = cargo
            .current_dir(source)
            .args([
                "build",
                "--release",
                "--locked",
                "--target",
                "wasm32-unknown-unknown",
            ])
            .arg("--target-dir")
            .arg(&target)
            .status()
            .expect("Cargo runs");
        assert!(
            status.success(),
            "Cannot build popup/. It needs `rustup target add wasm32-unknown-unknown`."
        );
        target.join("wasm32-unknown-unknown/release/keywave-popup.wasm")
    }

    fn list(folder: &Path, name: &str, files: &mut Vec<String>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = format!("{name}/{}", path.file_name().unwrap().to_str().unwrap());
            if path.is_dir() {
                list(&path, &name, files);
            } else {
                files.push(format!("    ({name:?}, include_bytes!({path:?})),\n"));
            }
        }
    }
}

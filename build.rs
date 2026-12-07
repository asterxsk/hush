use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));

    println!("cargo:rerun-if-changed=assets/hush.rc");
    println!("cargo:rerun-if-changed=assets/hush.ico");
    println!("cargo:rerun-if-changed=frontend/dist");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" {
        compile_windows_icon(
            &manifest_dir.join("assets").join("hush.rc"),
            &out_dir.join("hush_res.o"),
        );
    }

    if env::var_os("CARGO_FEATURE_DYNAMIC_BACKENDS").is_some() {
        match target_os.as_str() {
            "macos" => {
                println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
                println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path");
            }
            "linux" => {
                println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
                println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN/../lib/hush");
            }
            _ => {}
        }
    }

    generate_embedded_assets(&manifest_dir.join("frontend").join("dist"), &out_dir);
}

fn compile_windows_icon(rc_path: &Path, out_obj: &Path) {
    if !rc_path.is_file() {
        return;
    }
    let windres = env::var("WINDRES").unwrap_or_else(|_| "windres".to_string());
    let status = Command::new(&windres)
        .arg(rc_path)
        .arg("-O")
        .arg("coff")
        .arg("-o")
        .arg(out_obj)
        .status();

    match status {
        Ok(s) if s.success() => {
            println!("cargo:rustc-link-arg={}", out_obj.display());
        }
        Ok(s) => {
            println!(
                "cargo:warning=windres exited with {s}; executable icon will be omitted"
            );
        }
        Err(err) => {
            println!(
                "cargo:warning=windres ({windres}) unavailable ({err}); executable icon will be omitted"
            );
        }
    }
}

fn generate_embedded_assets(dist_dir: &Path, out_dir: &Path) {
    let dest = out_dir.join("embedded_assets.rs");
    let mut files = Vec::new();
    collect_files(dist_dir, dist_dir, &mut files);
    files.sort();

    let mut code = String::from("pub fn lookup_asset(req_path: &str) -> Option<(&'static [u8], &'static str)> {\n    match req_path {\n");
    for (rel, full) in files {
        let route = format!("/{rel}");
        let mime = guess_mime(&rel);
        let escaped = full.display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
        code.push_str(&format!(
            "        \"{route}\" => Some((include_bytes!(\"{escaped}\"), \"{mime}\")),\n"
        ));
    }
    code.push_str("        _ => None,\n    }\n}\n");

    let mut f = fs::File::create(&dest).expect("create embedded_assets.rs");
    f.write_all(code.as_bytes()).expect("write embedded_assets.rs");
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            println!("cargo:rerun-if-changed={}", path.display());
            collect_files(root, &path, out);
        } else if path.is_file() {
            println!("cargo:rerun-if-changed={}", path.display());
            if let Ok(rel) = path.strip_prefix(root) {
                let rel_slash = rel.to_string_lossy().replace('\\', "/");
                out.push((rel_slash, path));
            }
        }
    }
}

fn guess_mime(path: &str) -> &'static str {
    if path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if path.ends_with(".js") || path.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".woff2") {
        "font/woff2"
    } else if path.ends_with(".woff") {
        "font/woff"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else if path.ends_with(".png") {
        "image/png"
    } else if path.ends_with(".ico") {
        "image/x-icon"
    } else if path.ends_with(".json") {
        "application/json; charset=utf-8"
    } else {
        "application/octet-stream"
    }
}

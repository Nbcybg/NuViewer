// Compresses the release nuviewer.exe, nugallery.exe, nueditor.exe and nuimporter.exe into OUT_DIR/payload.bin so the installer is one self-contained
// file. They come from $NUVIEWER_EXE / $NUGALLERY_EXE / $NUEDITOR_EXE, else <target>/release/. If nuviewer.exe isn't there yet the payload is
// empty (the crate still builds and its tests run; tools/package.ps1 builds both first, so a real setup always has them).
// A missing nugallery.exe or nueditor.exe is only a warning: the setup then installs what it has.
use std::path::PathBuf;

/// Every file under `dir`, recursively, as (payload name under `prefix`, path).
fn collect_recursive(dir: &std::path::Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            let name = format!("{prefix}/{}", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            if p.is_dir() {
                collect_recursive(&p, &name, out);
            } else if p.is_file() {
                out.push((name, p));
            }
        }
    }
}

fn find(var: &str, name: &str, out: &std::path::Path) -> Option<(String, Vec<u8>)> {
    println!("cargo:rerun-if-env-changed={var}");
    // The programs sit in <target>/<profile>; OUT_DIR is somewhere below it (how deep depends on the cargo
    // version), so walk up until the folder that holds the file is found.
    let path = match std::env::var_os(var) {
        Some(p) => PathBuf::from(p),
        None => out.ancestors().map(|d| d.join(name)).find(|p| p.is_file())?,
    };
    let bytes = std::fs::read(&path).ok()?;
    println!("cargo:rerun-if-changed={}", path.display());
    Some((name.to_string(), bytes))
}

#[path = "../tools/winicon.rs"]
mod winicon;

fn main() {
    winicon::embed(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/icons/nuviewer.ico"));
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let viewer = find("NUVIEWER_EXE", "nuviewer.exe", &out);
    let gallery = find("NUGALLERY_EXE", "nugallery.exe", &out);
    let editor = find("NUEDITOR_EXE", "nueditor.exe", &out);
    let importer = find("NUIMPORTER_EXE", "nuimporter.exe", &out);
    let quick = find("NUQUICK_EXE", "nuquick.exe", &out);
    let note = find("NUNOTE_EXE", "nunote.exe", &out);
    if viewer.is_none() {
        println!("cargo:warning=nuviewer.exe not found: building the setup WITHOUT a payload (build nuviewer first, or set NUVIEWER_EXE)");
    } else if editor.is_none() {
        println!("cargo:warning=nueditor.exe not found: the setup will install without NuEditor (build nueditor first, or set NUEDITOR_EXE)");
    }
    if viewer.is_some() && gallery.is_none() {
        println!("cargo:warning=nugallery.exe not found: the setup will install NuViewer without NuGallery (build nugallery first, or set NUGALLERY_EXE)");
    }
    // Besides the programs: the language files (one per language, see crates/nv-text/lang), the licence and the readme. Their names
    // carry the sub-folder with a '/' (`lang/th.txt`); Setup creates it, the uninstaller removes exactly these.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut extras: Vec<(String, Vec<u8>)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(root.join("crates/nv-text/lang")) {
        let mut names: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "txt")).collect();
        names.sort();
        for p in names {
            println!("cargo:rerun-if-changed={}", p.display());
            if let (Some(n), Ok(b)) = (p.file_name(), std::fs::read(&p)) {
                extras.push((format!("lang/{}", n.to_string_lossy()), b));
            }
        }
    }
    for f in ["LICENSE", "README.md", "CHANGELOG.md"] {
        let p = root.join(f);
        println!("cargo:rerun-if-changed={}", p.display());
        if let Ok(b) = std::fs::read(&p) {
            extras.push((f.to_string(), b));
        }
    }
    // The error-code list the programs' error cards point at (docs\error-codes.md next to the exe, as the portable zip has it).
    let error_codes = root.join("docs/error-codes.md");
    println!("cargo:rerun-if-changed={}", error_codes.display());
    if let Ok(b) = std::fs::read(&error_codes) {
        extras.push(("docs/error-codes.md".to_string(), b));
    }
    // The full manual README.md points at (docs\guide.md), installed and removed like error-codes.md.
    let guide = root.join("docs/guide.md");
    println!("cargo:rerun-if-changed={}", guide.display());
    if let Ok(b) = std::fs::read(&guide) {
        extras.push(("docs/guide.md".to_string(), b));
    }
    // The AI upscaling engine and its models, when they are in third_party/upscale (they are not part of the sources: see
    // docs/upscale.md), with the notice of whose they are.
    let upscale = root.join("third_party/upscale");
    let notice = root.join("docs/third-party/upscale-NOTICE.txt");
    println!("cargo:rerun-if-changed={}", upscale.display());
    let mut engine: Vec<(String, PathBuf)> = Vec::new();
    for (folder, prefix) in [(upscale.clone(), "upscale"), (upscale.join("models"), "upscale/models")] {
        if let Ok(rd) = std::fs::read_dir(folder) {
            engine.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).filter_map(|p| Some((format!("{prefix}/{}", p.file_name()?.to_string_lossy()), p))));
        }
    }
    engine.sort();
    if engine.is_empty() {
        println!("cargo:warning=third_party/upscale is empty: the setup will install without the AI upscaling engine and models");
    } else {
        engine.push(("upscale/NOTICE.txt".to_string(), notice));
        for (name, p) in engine {
            println!("cargo:rerun-if-changed={}", p.display());
            // A file that is listed but can't be read must stop the build: a half engine is worse than none.
            extras.push((name, std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))));
        }
    }
    // The bundled libgphoto2 runtime for NuImporter's brand-independent PTP capture, when it is in
    // third_party/gphoto2 (see that folder's README): the whole tree, lib/ subfolders included.
    let gphoto = root.join("third_party/gphoto2");
    println!("cargo:rerun-if-changed={}", gphoto.display());
    let mut gp_files: Vec<(String, PathBuf)> = Vec::new();
    collect_recursive(&gphoto, "gphoto2", &mut gp_files);
    gp_files.sort();
    if gp_files.is_empty() {
        println!("cargo:warning=third_party/gphoto2 is empty: the setup will install without the bundled libgphoto2 runtime");
    } else {
        let notice = root.join("docs/third-party/gphoto2-NOTICE.txt");
        println!("cargo:rerun-if-changed={}", notice.display());
        gp_files.push(("gphoto2/NOTICE.txt".to_string(), notice));
        for (name, p) in gp_files {
            println!("cargo:rerun-if-changed={}", p.display());
            extras.push((name, std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))));
        }
    }
    // Zadig, bundled for NuImporter's "Install WinUSB driver" button, when it is in third_party/zadig.
    let zadig = root.join("third_party/zadig/zadig.exe");
    println!("cargo:rerun-if-changed={}", zadig.display());
    if let Ok(bytes) = std::fs::read(&zadig) {
        extras.push(("zadig.exe".to_string(), bytes));
        let notice = root.join("docs/third-party/zadig-NOTICE.txt");
        println!("cargo:rerun-if-changed={}", notice.display());
        if let Ok(b) = std::fs::read(&notice) {
            extras.push(("zadig/NOTICE.txt".to_string(), b));
        }
    } else {
        println!("cargo:warning=third_party/zadig/zadig.exe is not there: the setup will install without the bundled Zadig (NuImporter can download it on first use)");
    }
    // Layout of the blob: for every file: name length (u8), name, data length (u64 LE), data.
    let mut blob = Vec::new();
    if let Some(v) = viewer {
        for (name, data) in std::iter::once(v).chain(gallery).chain(editor).chain(importer).chain(quick).chain(note).chain(extras) {
            blob.push(name.len() as u8);
            blob.extend(name.as_bytes());
            blob.extend((data.len() as u64).to_le_bytes());
            blob.extend(data);
        }
    }
    let packed = if blob.is_empty() { Vec::new() } else { miniz_oxide::deflate::compress_to_vec(&blob, 9) };
    std::fs::write(out.join("payload.bin"), &packed).unwrap();
    std::fs::write(out.join("payload.len"), blob.len().to_string()).unwrap();

    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools/app.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
}

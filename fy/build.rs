//! The build identity (`fy --version`).

fn main() {
    println!("cargo:rustc-env=FYLITE_KERNEL_SHA256=");
    println!("cargo:rustc-env=FYLITE_KERNEL_VERSION=0.0.1");
    embed_facts();
    build_identity();
}

fn embed_facts() {
    use std::fmt::Write;
    use std::path::{Path, PathBuf};
    println!("cargo:rerun-if-env-changed=FY_FACTS_RS");
    println!("cargo:rerun-if-env-changed=FY_FACTS_DIR");
    let table = std::env::var("FY_FACTS_RS").ok().filter(|s| !s.is_empty());
    let mut output = String::new();
    if let Some(table) = table {
        println!("cargo:rerun-if-changed={table}");
        let text = std::fs::read_to_string(&table).expect("read published facts table");
        let flavour = text.lines().find(|l| l.starts_with("pub static FLAVOUR:"))
            .and_then(|l| l.split('"').nth(1)).expect("facts table flavour");
        assert_eq!(flavour, "internal", "public fy reads external facts; only internal fy embeds them");
        let dir = std::env::var("FY_FACTS_DIR").expect("FY_FACTS_RS requires the selected FY_FACTS_DIR");
        let root = PathBuf::from(dir).canonicalize().expect("selected facts directory");
        fn collect(root: &Path, dir: &Path, output: &mut String) {
            println!("cargo:rerun-if-changed={}", dir.display());
            let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
            entries.sort();
            for path in entries {
                assert!(!path.is_symlink(), "facts cannot contain symlinks");
                if path.is_dir() { collect(root, &path, output); }
                else {
                    let rel = path.strip_prefix(root).unwrap().to_str().unwrap();
                    assert!(!rel.starts_with("experiment/"), "experiment data cannot be embedded");
                    assert!(matches!(path.extension().and_then(|s| s.to_str()), Some("json" | "jsonld")), "unexpected facts file");
                    println!("cargo:rerun-if-changed={}", path.display());
                    writeln!(output, "({rel:?}, include_bytes!({:?}) as &[u8]),", path.to_str().unwrap()).unwrap();
                }
            }
        }
        writeln!(output, "pub const FLAVOUR: &str = {flavour:?};\npub const FILES: &[(&str, &[u8])] = &[").unwrap();
        collect(&root, &root, &mut output);
        output.push_str("];\n");
    } else {
        output.push_str("pub const FLAVOUR: &str = \"none\";\npub const FILES: &[(&str, &[u8])] = &[];\n");
    }
    let builtin_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../facts/builtin");
    println!("cargo:rerun-if-changed={}", builtin_dir.display());
    output.push_str("pub const BUILTIN_FILES: &[(&str, &[u8])] = &[\n");
    if let Ok(read_dir) = std::fs::read_dir(&builtin_dir) {
        let mut dirs: Vec<_> = read_dir.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for dir in dirs {
            println!("cargo:rerun-if-changed={}", dir.display());
            let card = dir.join("device.jsonld");
            if card.is_file() {
                println!("cargo:rerun-if-changed={}", card.display());
                let slug = dir.file_name().unwrap().to_str().unwrap();
                let rel = format!("device/{slug}.jsonld");
                let abs = card.canonicalize().unwrap_or(card);
                writeln!(output, "({rel:?}, include_bytes!({:?}) as &[u8]),", abs.to_str().unwrap()).unwrap();
            }
        }
    }
    output.push_str("];\n");
    let path = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("host_facts.rs");
    std::fs::write(path, output).expect("write embedded corpus index");
}

fn build_identity() {
    for k in ["VERSION", "COMMIT", "MODE", "LINK"] {
        println!("cargo:rerun-if-env-changed=FY_BUILD_{k}");
    }
    let root = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("..");
    println!("cargo:rerun-if-changed={}", root.join("VERSION").display());
    println!("cargo:rerun-if-changed={}", root.join(".git/HEAD").display());
    if let Ok(head) = std::fs::read_to_string(root.join(".git/HEAD")) {
        if let Some(reference) = head.trim().strip_prefix("ref: ") {
            println!("cargo:rerun-if-changed={}", root.join(".git").join(reference).display());
        }
    }
    println!("cargo:rerun-if-changed={}", root.join(".git/packed-refs").display());
    let given = |k: &str| std::env::var(format!("FY_BUILD_{k}")).ok().filter(|v| !v.is_empty());
    let version = given("VERSION").or_else(|| {
        std::fs::read_to_string(root.join("VERSION")).ok().map(|v| v.trim().to_string())
    });
    let commit = given("COMMIT").or_else(|| {
        let out = std::process::Command::new("git")
            .args(["-C", root.to_str().unwrap_or("."), "rev-parse", "--short=8", "HEAD"])
            .output()
            .ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    });
    let feature = |f: &str| std::env::var(format!("CARGO_FEATURE_{f}")).is_ok();
    let mode = given("MODE").unwrap_or_else(|| {
        if feature("CLI") {
            "cli"
        } else if feature("CLI_CORE") {
            "cli_core"
        } else {
            "cli_static"
        }
        .to_string()
    });
    let link = given("LINK").unwrap_or_else(|| {
        if feature("STATIC") {
            "static"
        } else if !feature("HDF5") && !feature("NETCDF") && !feature("ZARR") {
            "minimal"
        } else {
            "dynamic"
        }
        .to_string()
    });
    let or_unknown = |v: Option<String>| v.unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=FY_BUILD_VERSION={}", or_unknown(version));
    println!("cargo:rustc-env=FY_BUILD_COMMIT={}", or_unknown(commit));
    println!("cargo:rustc-env=FY_BUILD_MODE={mode}");
    println!("cargo:rustc-env=FY_BUILD_LINK={link}");
}

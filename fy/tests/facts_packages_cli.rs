//! End-to-end integration test for `fy data facts` package lifecycle and `fy data --facts-manager`.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scratch_dir() -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "fy-facts-pkg-cli-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn fy_cmd(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fy"))
        .env("FY_NO_BANNER", "1")
        .arg("--nobanner")
        .args(args)
        .output()
        .expect("run fy")
}

fn fy_json(args: &[&str]) -> Value {
    let out = fy_cmd(args);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "fy {:?} failed ({}):\nstdout:\n{stdout}\nstderr:\n{stderr}",
        args,
        out.status,
    );
    serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!("invalid JSON from fy {:?}: {e}\nstdout:\n{stdout}\nstderr:\n{stderr}", args)
    })
}

fn build_synthetic_catalog(work: &Path) -> PathBuf {
    let script = r#"
import gzip, hashlib, io, json, sys, tarfile
from pathlib import Path

work = Path(sys.argv[1])
def sha(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()

tf_doc = {
    "@type": "fyo:tf",
    "r0": 1.85,
    "b_field_phi_vacuum_r": {"data": [-4.625], "unit": "T.m"},
}
dev_doc = {
    "@type": "fyo:DeviceDescription",
    "_machine": "synthetic",
    "tf": tf_doc,
}
tf_bytes = (json.dumps(tf_doc, indent=2) + "\n").encode()
dev_bytes = (json.dumps(dev_doc, indent=2) + "\n").encode()

members = {
    "facts/device/synthetic.jsonld": dev_bytes,
    "facts/device/synthetic/tf.jsonld": tf_bytes,
    "references/synthetic/tf.jsonld": tf_bytes,
}
manifest = {
    "profile": "sp-facts-package/1",
    "package_id": "fy-facts-synthetic-test",
    "version": "0.1.0",
    "kind": "device",
    "facts_root": "facts",
    "entries": ["device/synthetic"],
    "dependencies": [],
    "files": {k: {"sha256": sha(v), "byte_size": len(v)} for k, v in sorted(members.items())},
    "runtime": {
        "profile": "sp-facts-runtime/1",
        "min_libsp_version": "0.4.0",
        "api_contract": 1,
        "features": [],
        "platforms": [],
    },
    "provider_reader": {
        "profile": "sp-facts-provider-reader/1",
        "comparison": "static-reader-document-without-dev-payload/1",
        "providers": [{"source": "facts/device/synthetic/tf.jsonld", "reference": "references/synthetic/tf.jsonld"}],
    },
}
manifest_bytes = (json.dumps(manifest, indent=2) + "\n").encode()
sums_bytes = "".join(
    f"{sha(v)}  {k}\n" for k, v in sorted([("manifest.json", manifest_bytes), *members.items()])
).encode()

archive_path = (work / "fy-facts-synthetic-test-0.1.0.tar.gz").resolve()
buf = io.BytesIO()
with gzip.GzipFile(filename="", mode="wb", fileobj=buf, mtime=0) as gz:
    with tarfile.open(fileobj=gz, mode="w", format=tarfile.USTAR_FORMAT) as tf:
        for name, data in [("manifest.json", manifest_bytes), ("SHA256SUMS", sums_bytes), *sorted(members.items())]:
            info = tarfile.TarInfo(name=name)
            info.type = tarfile.REGTYPE
            info.mode = 0o644
            info.mtime = 0
            info.size = len(data)
            tf.addfile(info, io.BytesIO(data))
raw = buf.getvalue()
archive_path.write_bytes(raw)

catalog = {
    "profile": "sp-facts-catalog/1",
    "packages": [{
        "pin": {
            "id": "fy-facts-synthetic-test",
            "version": "0.1.0",
            "archive_sha256": sha(raw),
        },
        "kind": "device",
        "archive_bytes": len(raw),
        "entries": ["device/synthetic"],
        "facts_files": {
            k[len("facts/"):]: {"sha256": sha(v), "bytes": len(v)}
            for k, v in sorted(members.items()) if k.startswith("facts/")
        },
        "dependencies": [],
        "use_decision": {"status": "permitted", "evidence": "Synthetic integration test fixture."},
        "withdrawn": False,
        "locations": [{"path": str(archive_path)}],
    }],
}
cat_path = work / "catalog.json"
cat_path.write_text(json.dumps(catalog, indent=2) + "\n", encoding="utf-8")
"#;
    let out = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(work)
        .output()
        .expect("run python3 archive builder");
    assert!(
        out.status.success(),
        "python3 fixture builder failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    work.join("catalog.json")
}

#[test]
fn fy_facts_full_package_lifecycle_and_managed_data_binding() {
    let work = scratch_dir();
    let catalog = build_synthetic_catalog(&work);
    let lock = work.join("facts.lock.json");
    let cache = work.join("cache");
    let managed = work.join("managed");
    let scratch = work.join("scratch");
    fs::create_dir_all(&scratch).unwrap();

    let catalog_s = catalog.to_string_lossy().into_owned();
    let lock_s = lock.to_string_lossy().into_owned();
    let cache_s = cache.to_string_lossy().into_owned();
    let managed_s = managed.to_string_lossy().into_owned();
    let scratch_s = scratch.to_string_lossy().into_owned();

    let res = fy_json(&[
        "data",
        "facts",
        "resolve",
        "--catalog",
        &catalog_s,
        "--package",
        "fy-facts-synthetic-test@0.1.0",
        "--output",
        &lock_s,
        "--json",
    ]);
    assert_eq!(res["accepted"], true);
    assert!(lock.is_file());

    let insp = fy_json(&["data", "facts", "inspect", "--lock", &lock_s, "--json"]);
    assert_eq!(insp["accepted"], true);

    let got = fy_json(&["data", "facts", "get", "--lock", &lock_s, "--cache", &cache_s, "--json"]);
    assert_eq!(got["accepted"], true);

    let verified_cache = fy_json(&[
        "data",
        "facts",
        "verify",
        "--lock",
        &lock_s,
        "--cache",
        &cache_s,
        "--check-runtime",
        "--check-providers",
        "--scratch",
        &scratch_s,
        "--json",
    ]);
    assert_eq!(verified_cache["accepted"], true);

    let installed = fy_json(&[
        "data",
        "facts",
        "install",
        "--lock",
        &lock_s,
        "--cache",
        &cache_s,
        "--root",
        &managed_s,
        "--json",
    ]);
    assert_eq!(installed["accepted"], true);
    assert_eq!(installed["installation"]["activated"], true);
    let gen = installed["installation"]["generation"]
        .as_str()
        .expect("generation sha")
        .to_string();
    let facts_root = installed["installation"]["facts_root"]
        .as_str()
        .expect("facts_root path")
        .to_string();

    let verified_root = fy_json(&[
        "data",
        "facts",
        "verify",
        "--lock",
        &lock_s,
        "--root",
        &facts_root,
        "--json",
    ]);
    assert_eq!(verified_root["accepted"], true);

    let status = fy_json(&[
        "data",
        "facts",
        "status",
        "--root",
        &managed_s,
        "--generation",
        &gen,
        "--json",
    ]);
    assert_eq!(status["accepted"], true);

    let activated = fy_json(&[
        "data",
        "facts",
        "activate",
        "--root",
        &managed_s,
        "--generation",
        &gen,
        "--json",
    ]);
    assert_eq!(activated["accepted"], true);

    let listed = fy_json(&["list", "facts", "device", "--facts", &facts_root, "--json"]);
    let entries = listed.as_array().expect("list facts json array");
    assert!(
        entries.iter().any(|e| e["id"] == "synthetic"),
        "expected synthetic entry in {listed}"
    );

    let tf_path = format!("{facts_root}/device/synthetic/tf.jsonld");
    let data_out = fy_cmd(&[
        "data",
        &tf_path,
        "--facts-manager",
        &managed_s,
        "--facts-generation",
        &gen,
        "--format",
        "json",
        "-o",
        "-",
    ]);
    assert!(
        data_out.status.success(),
        "fy data failed: {}",
        String::from_utf8_lossy(&data_out.stderr)
    );
    let doc: Value = serde_json::from_slice(&data_out.stdout).expect("dataset json on stdout");
    assert_eq!(doc["r0"], 1.85);
    let stderr = String::from_utf8_lossy(&data_out.stderr);
    let report_start = stderr.find('{').expect("JSON report on stderr");
    let report: Value = serde_json::from_str(&stderr[report_start..]).expect("stderr JSON report");
    assert_eq!(
        report["execution_context"]["facts_binding"]["verified_generation"],
        true
    );

    let _ = fs::remove_dir_all(&work);
}

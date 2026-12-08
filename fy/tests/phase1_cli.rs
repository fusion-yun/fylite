#![cfg(feature = "cli")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn scratch_dir(name: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "fy-phase1-{name}-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn fy(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fy"))
        .env("FY_NO_BANNER", "1")
        .env("RAYON_NUM_THREADS", "4")
        .arg("--nobanner")
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("failed to invoke fy {:?}: {e}", args))
}

fn parse_stdout_json(out: &Output) -> Value {
    let text = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(&text).unwrap_or_else(|e| {
        panic!(
            "invalid JSON on stdout: {e}\nstdout:\n{text}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn has_expected_six_ids(record_dir: &Path) {
    for stem in [
        "summary",
        "equilibrium",
        "core_profiles",
        "core_sources",
        "core_transport",
        "pf_active",
        "entry",
    ] {
        let p = record_dir.join(format!("{stem}.fyo.jsonld"));
        assert!(p.is_file(), "missing output file {}", p.display());
        let doc: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        assert!(doc.is_object(), "{} must be a JSON object", p.display());
    }
}

#[test]
fn doctor_reports_builtin_devices_without_external_facts() {
    let out = fy(&["doctor", "--json"]);
    assert!(
        out.status.success(),
        "fy doctor failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = parse_stdout_json(&out);
    assert_eq!(doc["ok"], true);
    let builtins: Vec<&str> = doc["builtin_devices"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for dev in ["generic-d", "generic-st", "generic-iter"] {
        assert!(
            builtins.contains(&dev),
            "missing builtin device {dev} in {builtins:?}"
        );
    }
}

#[test]
fn validate_accepts_all_three_builtin_devices_with_circuit_and_magnetics() {
    for dev in ["generic-d", "generic-st", "generic-iter"] {
        let out = fy(&[
            "validate",
            "--device",
            dev,
            "--require-circuit",
            "--require-magnetics",
            "--json",
        ]);
        assert!(
            out.status.success(),
            "validate failed for {dev}: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let rep = parse_stdout_json(&out);
        assert_eq!(rep["ok"], true, "{dev} report: {rep}");
        assert!(rep["errors"].as_array().unwrap().is_empty(), "{dev}: {rep}");
    }
}

#[test]
fn validate_rejects_malformed_observations() {
    let dir = scratch_dir("bad-obs");
    let bad_sigma = dir.join("bad_sigma.json");
    fs::write(
        &bad_sigma,
        r#"{"observations":[{"channel_id":"CH0","value":1.0,"sigma":-0.5}]}"#,
    )
    .unwrap();
    let out = fy(&["validate", "--observations", bad_sigma.to_str().unwrap(), "--json"]);
    assert!(!out.status.success(), "expected non-zero exit for negative sigma");
    let rep = parse_stdout_json(&out);
    assert_eq!(rep["ok"], false);
    assert!(!rep["errors"].as_array().unwrap().is_empty());

    let dup_loop = dir.join("dup_loop.json");
    fs::write(
        &dup_loop,
        r#"{"magnetics":{"flux_loop":[{"name":"FL1","flux":{"data":[0.1]}},{"name":"FL1","flux":{"data":[0.2]}}]}}"#,
    )
    .unwrap();
    let out2 = fy(&["validate", "--observations", dup_loop.to_str().unwrap(), "--json"]);
    assert!(!out2.status.success());
    let rep2 = parse_stdout_json(&out2);
    assert_eq!(rep2["ok"], false);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn run_accepts_space_separated_key_val_flags() {
    let out = fy(&[
        "run",
        "0d-design",
        "--device",
        "generic-d",
        "--ip_a",
        "750000",
        "--t_end_s",
        "0.15",
        "--dry-run",
        "--json",
    ]);
    assert!(
        out.status.success(),
        "0d-design --ip_a 750000 failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let plan = parse_stdout_json(&out);
    assert_eq!(plan["prescribes_code"]["id"], "code/universal_pulse");
    let launch = plan["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["binds_port"]["port_name"] == "universal_launch")
        .unwrap();
    assert_eq!(launch["bound_to"]["initial_ip_a"], 750000.0);
    assert_eq!(launch["bound_to"]["tier"], "fast");

    let ev_out = fy(&[
        "run",
        "model",
        "evolve",
        "--device",
        "generic-d",
        "--beamenergy",
        "85000",
        "--dry-run",
        "--json",
    ]);
    assert!(
        ev_out.status.success(),
        "legacy scenario spaced --beamenergy 85000 failed: {}",
        String::from_utf8_lossy(&ev_out.stderr)
    );
    let ev_plan = parse_stdout_json(&ev_out);
    let has_beam_85000 = ev_plan["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["sets_parameter"] == "code/evolve#beamenergy" && p["literal_value"] == 85000);
    assert!(has_beam_85000, "plan parameters: {}", ev_plan["parameters"]);
}

#[test]
fn l1_toml_and_yaml_validate_compile_and_hint_on_mistakes() {
    let dir = scratch_dir("l1-configs");
    let toml_path = dir.join("pulse.toml");
    fs::write(
        &toml_path,
        r#"
mode = "0d-design"
device = "generic-st"

[plasma]
ip_a = 550000.0
te0_ev = 2800.0
ne0_m3 = 4.2e19

[heating]
p_ec_w = 1.5e6

[time]
t_start_s = 0.0
t_end_s = 0.12
dt_s = 0.02
"#,
    )
    .unwrap();
    let v_toml = fy(&["validate", "--plan", toml_path.to_str().unwrap(), "--json"]);
    assert!(v_toml.status.success(), "{}", String::from_utf8_lossy(&v_toml.stderr));
    let v_rep = parse_stdout_json(&v_toml);
    assert_eq!(v_rep["ok"], true);
    assert_eq!(v_rep["details"]["plan_format"], "L1 TOML");

    let yaml_path = dir.join("evolve.yaml");
    fs::write(
        &yaml_path,
        "mode: 1.5d-evolve\ndevice: generic-d\nplasma:\n  ip_a: 620000\ntime:\n  t_end_s: 0.1\n",
    )
    .unwrap();
    let v_yaml = fy(&["validate", "--plan", yaml_path.to_str().unwrap(), "--json"]);
    assert!(v_yaml.status.success(), "{}", String::from_utf8_lossy(&v_yaml.stderr));
    let dry_yaml = fy(&["run", yaml_path.to_str().unwrap(), "--dry-run", "--json"]);
    assert!(dry_yaml.status.success());
    let yaml_plan = parse_stdout_json(&dry_yaml);
    assert_eq!(yaml_plan["prescribes_code"]["id"], "code/universal_pulse");

    let legacy_path = dir.join("legacy.toml");
    fs::write(&legacy_path, "mode = \"0d-design\"\n[plasma]\nte0 = 3.5\n").unwrap();
    let bad_legacy = fy(&["run", legacy_path.to_str().unwrap(), "--dry-run"]);
    assert!(!bad_legacy.status.success());
    let stderr = String::from_utf8_lossy(&bad_legacy.stderr);
    assert!(stderr.contains("te0_ev"), "expected SI hint, got: {stderr}");

    let bad_time = fy(&[
        "run",
        "0d-design",
        "--device",
        "generic-d",
        "--time",
        "0.2",
        "--dry-run",
    ]);
    assert!(!bad_time.status.success());
    let bad_time_err = String::from_utf8_lossy(&bad_time.stderr);
    assert!(
        bad_time_err.contains("t_end_s"),
        "expected L1 time override hint, got: {bad_time_err}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn l0_zerod_design_and_15d_evolve_emit_six_ids_under_target_latency() {
    let dir = scratch_dir("l0-runs");
    let rec_0d = dir.join("rec_0d");
    let start = Instant::now();
    let out_0d = fy(&[
        "run",
        "0d-design",
        "--device",
        "generic-d",
        "--ip_a",
        "600000",
        "--t_end_s",
        "0.2",
        "--record",
        rec_0d.to_str().unwrap(),
    ]);
    let elapsed = start.elapsed().as_secs_f64();
    assert!(
        out_0d.status.success(),
        "0d-design failed: {}",
        String::from_utf8_lossy(&out_0d.stderr)
    );
    assert!(elapsed < 5.0, "0d-design took {elapsed:.2}s (expected < 5s)");
    let rec0: Value = serde_json::from_slice(&fs::read(rec_0d.join("record.jsonld")).unwrap()).unwrap();
    assert_eq!(rec0["run_state"], "succeeded");
    has_expected_six_ids(&rec_0d);

    let rec_15d = dir.join("rec_15d");
    let out_15d = fy(&[
        "run",
        "1.5d-evolve",
        "--device",
        "generic-d",
        "--ip_a",
        "600000",
        "--t_end_s",
        "0.08",
        "--record",
        rec_15d.to_str().unwrap(),
    ]);
    assert!(
        out_15d.status.success(),
        "1.5d-evolve failed: {}",
        String::from_utf8_lossy(&out_15d.stderr)
    );
    let rec15: Value = serde_json::from_slice(&fs::read(rec_15d.join("record.jsonld")).unwrap()).unwrap();
    assert_eq!(rec15["run_state"], "succeeded");
    has_expected_six_ids(&rec_15d);
    let _ = fs::remove_dir_all(&dir);
}

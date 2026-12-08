use serde_json::Value;
use std::{fs, path::Path, process::{Command, Output}, time::{SystemTime, UNIX_EPOCH}};

fn run(plan: &Path, directory: &Path, resume: Option<&Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fy"));
    command.env_remove("FYLITE_KERNEL_LIB").env("OPENBLAS_NUM_THREADS", "1")
        .arg("run").arg(plan).arg("--record").arg(directory);
    if let Some(path) = resume {
        command.arg("--resume").arg(path);
    }
    command.output().unwrap()
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn window(path: &Path) -> Value {
    let data = read_json(path);
    let payload: Value = serde_json::from_str(data["payload"].as_str().unwrap()).unwrap();
    payload["window"].clone()
}

#[test]
fn frozen_exterior_history_rejects_stale_absolute_flux_anchors() {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("fy-graph-stale-exterior-{}-{now}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let plan = root.join("plan.jsonld");
    fs::write(&plan, include_str!("fixtures/graph_lifecycle.jsonld")).unwrap();
    let record = root.join("record");
    let output = run(&plan, &record, None);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("exterior history is invalid or does not cover the new LCFS (0.300125 s,"), "{stderr}");
    assert!(!record.join("entry.fyo.jsonld").exists());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn runs_graph_lifecycle_document_and_replays_terminal_receipt() {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("fy-graph-lifecycle-cli-{}-{now}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let plan = root.join("plan.jsonld");
    fs::write(&plan, include_str!("fixtures/graph_lifecycle_current_geometry.jsonld")).unwrap();
    let record = root.join("record");
    let output = run(&plan, &record, None);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let snapshot = record.join("pulse-snapshot.json");
    let previous = record.join("pulse-snapshot.previous.json");
    let expected_bytes = fs::read(&snapshot).unwrap();
    let entry = record.join("entry.fyo.jsonld");
    let expected = read_json(&entry)["record"].clone();
    let receipt = &expected["fylite:terminal_material"];
    assert_eq!(window(&snapshot)["phase"], "terminal");
    assert_eq!(window(&previous)["phase"], "tail");
    assert_eq!(expected["fylite:pulse_completion"]["reason"], "terminal_material_transfer");
    assert!(receipt["thermal"]["current"]["absolute_a"].as_f64().unwrap() <= 1000.);
    assert!(receipt["thermal"]["electrons"]["removed"].as_f64().unwrap() > 7e19);
    assert_eq!(receipt["lumped_fast_energy"]["receiver"], "fast-energy receiver");

    fs::write(&snapshot, b"damaged current generation").unwrap();
    let recovery = run(&plan, &record, Some(&previous));
    assert!(recovery.status.success(), "{}", String::from_utf8_lossy(&recovery.stderr));
    assert_eq!(fs::read(&snapshot).unwrap(), expected_bytes);
    assert_eq!(read_json(&entry)["record"], expected);
    let replay = run(&plan, &record, Some(&snapshot));
    assert!(replay.status.success(), "{}", String::from_utf8_lossy(&replay.stderr));
    assert_eq!(fs::read(&snapshot).unwrap(), expected_bytes);
    assert_eq!(read_json(&entry)["record"], expected);

    let mut modified = read_json(&plan);
    modified["inputs"][0]["bound_to"]["exterior_history"][0]["ion_heat_j"][0] = Value::from(1.);
    let mismatch = root.join("different.jsonld");
    fs::write(&mismatch, serde_json::to_vec(&modified).unwrap()).unwrap();
    let refused = run(&mismatch, &record, Some(&snapshot));
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("input plan SHA-256"));
    assert_eq!(fs::read(&snapshot).unwrap(), expected_bytes);
    println!("terminal s={}, checkpoint_bytes={}, restored_receipt=unchanged",
        receipt["time_s"], expected_bytes.len());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn tail_ohmic_feedback_closes_electron_heat_and_restores_its_accepted_state() {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("fy-graph-ohmic-{}-{now}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let path = root.join("plan.jsonld");
    let mut plan: Value = serde_json::from_str(include_str!("fixtures/graph_lifecycle_current_geometry.jsonld")).unwrap();
    plan["inputs"][0]["bound_to"]["ohmic_heating"] = Value::Bool(true);
    plan["inputs"][0]["bound_to"]["tail_end_s"] = Value::from(0.503);
    plan["inputs"][0]["bound_to"]["ramp_to_zero_s"] = Value::from(1e-5);
    fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
    let record = root.join("record");
    let result = run(&path, &record, None);
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("tail horizon reached"), "{stderr}");
    let snapshot = record.join("pulse-snapshot.json");
    let original = fs::read(&snapshot).unwrap();
    let state = window(&snapshot);
    let handoff = window(&record.join("pulse-snapshot.previous.json"));
    let heat = |window: &Value| window["tail"]["material"].as_array().unwrap().iter()
        .map(|cell| cell["electron_heat_j"].as_f64().unwrap()).sum::<f64>();
    let ohmic = state["tail"]["ohmic_feedback"]["deposited_j"].as_f64().unwrap();
    assert_eq!(state["tail"]["time_s"], 0.503);
    assert_eq!(state["phase"], "tail");
    assert!(ohmic > 1e4);
    assert!((heat(&state) - heat(&handoff) - ohmic).abs() / heat(&state) < 1e-12);
    let base = handoff["tail"]["resistive_model"]["constitutive"]["conductivity_s_m"].as_array().unwrap();
    let sigma = state["tail"]["ohmic_feedback"]["last_edge_conductivity_s_m"].as_f64().unwrap();
    assert!(sigma > base.last().unwrap().as_f64().unwrap());
    let resumed = run(&path, &record, Some(&snapshot));
    assert!(!resumed.status.success());
    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert!(stderr.contains("tail horizon reached"), "{stderr}");
    assert_eq!(fs::read(&snapshot).unwrap(), original);
    println!("Ohmic horizon s={} deposited_j={ohmic} edge_conductivity_s_m={sigma}", 0.503);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn tail_bremsstrahlung_closes_electron_heat_and_binds_snapshot_mode() {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("fy-graph-brems-{}-{now}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let path = root.join("plan.jsonld");
    let mut plan: Value = serde_json::from_str(include_str!("fixtures/graph_lifecycle_current_geometry.jsonld")).unwrap();
    let bound = &mut plan["inputs"][0]["bound_to"];
    bound["ohmic_heating"] = Value::Bool(true);
    bound["bremsstrahlung"] = Value::Bool(true);
    bound["tail_end_s"] = Value::from(0.503);
    bound["ramp_to_zero_s"] = Value::from(1e-5);
    fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
    let record = root.join("record");
    let result = run(&path, &record, None);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success() && stderr.contains("tail horizon reached"), "{stderr}");
    let snapshot = record.join("pulse-snapshot.json");
    let original = fs::read(&snapshot).unwrap();
    let state = window(&snapshot);
    let handoff = window(&record.join("pulse-snapshot.previous.json"));
    let electron_heat = |window: &Value| window["tail"]["material"].as_array().unwrap().iter()
        .map(|cell| cell["electron_heat_j"].as_f64().unwrap()).sum::<f64>();
    let feedback = &state["tail"]["ohmic_feedback"];
    let radiated = feedback["radiated_j"].as_f64().unwrap();
    let deposited = feedback["deposited_j"].as_f64().unwrap();
    let heat = electron_heat(&state);
    let continuum_w = |window: &Value| window["tail"]["material"].as_array().unwrap().iter()
        .map(|cell| {
            let read = |key: &str| cell[key].as_f64().unwrap();
            let electrons = read("electrons");
            let density_product = (electrons / 1e20) * (read("deuterons") / 1e20);
            let te_kev = read("electron_heat_j") / (1.5 * 1.602176634e-16 * electrons);
            5355. * (density_product / read("volume_m3")) * te_kev.sqrt()
        }).sum::<f64>();
    let average_w = radiated / (0.503 - handoff["tail"]["time_s"].as_f64().unwrap());
    // The short fixture is heating throughout this interval. Its mean
    // continuum power is bounded by the independently recomputed endpoints.
    assert!(average_w > continuum_w(&handoff) && average_w < continuum_w(&state));
    assert!((heat - electron_heat(&handoff) - deposited + radiated).abs() / deposited < 1e-12);
    let resumed = run(&path, &record, Some(&snapshot));
    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert!(!resumed.status.success() && stderr.contains("tail horizon reached"), "{stderr}");
    assert_eq!(fs::read(&snapshot).unwrap(), original);

    plan["inputs"][0]["bound_to"]["bremsstrahlung"] = Value::Bool(false);
    fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
    let mismatched = run(&path, &record, Some(&snapshot));
    let stderr = String::from_utf8_lossy(&mismatched.stderr);
    assert!(!mismatched.status.success() && stderr.contains("input plan SHA-256"), "{stderr}");
    assert_eq!(fs::read(&snapshot).unwrap(), original);
    println!("Bremsstrahlung horizon s=0.503 radiated_j={radiated} deposited_j={deposited}");
    fs::remove_dir_all(&root).unwrap();
}

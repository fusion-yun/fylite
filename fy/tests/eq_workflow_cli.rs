#![cfg(feature = "cli_core")]

use fy_host::document::Node;
use fy_host::kernel::Kernel;
use serde_json::{json, Value};
use std::f64::consts::TAU;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn scratch_dir(name: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "fy-eq-cli-{name}-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn fy(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fy"))
        .env("FY_NO_BANNER", "1")
        .env("RAYON_NUM_THREADS", "2")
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

fn valid_cert_json() -> Value {
    json!({
        "schema": "fydida.calibration-cert/1",
        "device": "east",
        "shot": 91548,
        "time_ns": 4_420_000_000_i64,
        "channels": [
            { "id": "PF_1", "sigma": 0.005 },
            { "id": "HRS_1", "sigma": 45.0 }
        ],
        "covariance": [
            [0.000025, 0.0],
            [0.0, 2025.0]
        ],
        "stages": [
            { "stage": "M", "status": "qualified" },
            { "stage": "D", "status": "qualified" }
        ],
        "owner_signoff": "diag-owner@example.org",
        "sha256": "a".repeat(64)
    })
}

#[test]
fn eq_solovev_runs_resumes_and_emits_fyo_trust_badge() {
    let dir = scratch_dir("solovev");
    let rec1 = dir.join("run1");

    // 1. Pause after `plan` stage
    let paused = fy(&[
        "run",
        "eq",
        "solovev",
        "--nr",
        "33",
        "--record",
        rec1.to_str().unwrap(),
        "--stop-after",
        "plan",
        "--json",
    ]);
    assert!(
        paused.status.success(),
        "solovev --stop-after plan failed: {}",
        String::from_utf8_lossy(&paused.stderr)
    );
    let m1 = parse_stdout_json(&paused);
    assert_eq!(m1["workflow"], "eq-solovev");
    assert_eq!(m1["run_state"], "paused");
    assert_eq!(m1["stages"][0]["id"], "plan");
    assert_eq!(m1["stages"][0]["status"], "completed");
    assert_eq!(m1["stages"][1]["status"], "pending");

    // 2. Resume into `run2` and complete
    let rec2 = dir.join("run2");
    let full = fy(&[
        "run",
        "eq",
        "solovev",
        "--nr",
        "33",
        "--record",
        rec2.to_str().unwrap(),
        "--resume-from",
        rec1.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        full.status.success(),
        "solovev --resume-from failed: {}",
        String::from_utf8_lossy(&full.stderr)
    );
    let m2 = parse_stdout_json(&full);
    assert_eq!(m2["run_state"], "succeeded");
    assert_eq!(m2["stages"][0]["status"], "reused");
    assert_eq!(m2["stages"][1]["status"], "completed");
    assert_eq!(m2["stages"][2]["status"], "completed");
    assert_eq!(m2["trust_badge"]["schema"], "fylite.trust-badge/1");
    assert_eq!(m2["trust_badge"]["status"], "verified");

    // Canonical FYO outputs exist
    assert!(rec2.join("equilibrium.fyo.jsonld").is_file());
    assert!(rec2.join("entry.fyo.jsonld").is_file());
    assert!(rec2.join("record.jsonld").is_file());
    let entry: Value = serde_json::from_slice(&fs::read(rec2.join("entry.fyo.jsonld")).unwrap()).unwrap();
    assert_eq!(entry["record"]["fylite:trust_badge"]["status"], "verified");
    let report: Value = serde_json::from_slice(&fs::read(rec2.join("report.json")).unwrap()).unwrap();
    assert!(
        report["analytic_comparison"]["q0_rel_error"].as_f64().unwrap() < 0.02,
        "unexpected q0 rel error: {}",
        report["analytic_comparison"]
    );

    // 3. Invalid grid size must fail closed
    let bad = fy(&["run", "eq", "solovev", "--nr", "50", "--record", dir.join("bad").to_str().unwrap()]);
    assert!(!bad.status.success(), "nr=50 must fail closed");

    // 4. Inspect & tamper detection
    let insp = fy(&["run", "eq", "inspect", "--record", rec2.to_str().unwrap(), "--stage", "report", "--json"]);
    assert!(
        insp.status.success(),
        "eq inspect failed: {}",
        String::from_utf8_lossy(&insp.stderr)
    );
    let insp_val = parse_stdout_json(&insp);
    assert_eq!(insp_val["verified"], true);
    assert_eq!(insp_val["stage"]["stage"]["id"], "report");

    // Compare rec2 against a 65x65 run
    let rec65 = dir.join("run65");
    let out65 = fy(&["run", "eq", "solovev", "--nr", "65", "--record", rec65.to_str().unwrap(), "--json"]);
    assert!(out65.status.success(), "{}", String::from_utf8_lossy(&out65.stderr));
    let cmp = fy(&[
        "run",
        "eq",
        "inspect",
        "--record",
        rec2.to_str().unwrap(),
        "--compare",
        rec65.to_str().unwrap(),
        "--json",
    ]);
    assert!(cmp.status.success(), "{}", String::from_utf8_lossy(&cmp.stderr));
    let cmp_val = parse_stdout_json(&cmp);
    assert_eq!(cmp_val["compare"]["aligned"], true);
    assert!(!cmp_val["compare"]["input_diff"].as_array().unwrap().is_empty());

    // Tampering with an artifact must fail closed on inspect
    fs::write(rec2.join("report.json"), b"{\"tampered\":true}\n").unwrap();
    let tampered = fy(&["run", "eq", "inspect", "--record", rec2.to_str().unwrap(), "--json"]);
    assert!(!tampered.status.success(), "tampered artifact must be rejected");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn eq_reconstruct_fyo_pipeline_stages_channel_audit_and_gate() {
    let dir = scratch_dir("reconstruct");
    let dev_text = include_str!("../../facts/builtin/generic-d/device.jsonld");
    let dev_val: Value = serde_json::from_str(dev_text).unwrap();
    let n_coils = dev_val["pf_active"]["coil"].as_array().unwrap().len();
    let n_loops = dev_val["magnetics"]["flux_loop"].as_array().unwrap().len();
    let n_probes = dev_val["magnetics"]["b_field_pol_probe"].as_array().unwrap().len();

    // Synthesize physically self-consistent measurements via in-process code/coilshare
    // plus an interior elliptic plasma current column (modeled on kernel recon_kinetic_tests).
    let ip_a = 4.5e5_f64;
    let mut aturns = vec![0.0_f64; n_coils];
    aturns[0] = 4.0e4;
    aturns[1] = 4.0e4;
    aturns[10] = -8.0e4;
    aturns[11] = -8.0e4;
    aturns[12] = -1.1e5;
    aturns[13] = -1.1e5;

    let coil_tree = json!({
        "settings": {},
        "inputs": {
            "device": dev_val,
            "discharge": {
                "@type": "fyo:discharge",
                "fylite:channel_aturns": aturns,
                "fylite:ip": [ip_a],
                "fylite:b_tor": [-2.5]
            }
        }
    });
    let tree_node: Node = fy_host::json::parse(&coil_tree.to_string()).unwrap();
    let k = Kernel::load(None).expect("in-process kernel");
    let coil_rec = k.run_tree("code/coilshare", &tree_node).expect("coilshare");
    let (coil_out, coil_raw) = fy_host::case::outcome_from_record(&coil_rec).unwrap();

    let field_vec = |out: &fy_host::case::Outcome, raw: &fy_host::kernel::RawOutcome, name: &str| -> Vec<f64> {
        let f = out.fields.iter().find(|f| f.path == name).unwrap();
        raw.data[f.offset..f.offset + f.len].to_vec()
    };
    let loop_coil = field_vec(&coil_out, &coil_raw, "loop_coil");
    let probe_coil = field_vec(&coil_out, &coil_raw, "probe_coil");
    assert_eq!(loop_coil.len(), n_loops);
    assert_eq!(probe_coil.len(), n_probes);

    // Elliptic plasma current column inside generic-d limiter (r0=1.85, a=0.35, b=0.45)
    let mut cells: Vec<(f64, f64, f64)> = Vec::new();
    let (nr_g, nz_g) = (17usize, 17usize);
    for ir in 0..nr_g {
        let r = 1.45 + (2.25 - 1.45) * (ir as f64) / ((nr_g - 1) as f64);
        for iz in 0..nz_g {
            let z = -0.55 + (1.10) * (iz as f64) / ((nz_g - 1) as f64);
            let t = 1.0 - ((r - 1.85) / 0.35).powi(2) - (z / 0.45).powi(2);
            if t > 0.0 {
                cells.push((r, z, t));
            }
        }
    }
    let w_sum: f64 = cells.iter().map(|c| c.2).sum();
    for c in &mut cells {
        c.2 = c.2 * ip_a / w_sum;
    }

    let loop_plasma: Vec<f64> = (0..n_loops)
        .map(|i| {
            let lr = dev_val["magnetics"]["flux_loop"][i]["position"][0]["r"].as_f64().unwrap();
            let lz = dev_val["magnetics"]["flux_loop"][i]["position"][0]["z"].as_f64().unwrap();
            cells
                .iter()
                .map(|&(r, z, cur)| fy_kernel::kernels::mutual_scalar(lr, lz, r, z) * cur)
                .sum::<f64>()
                / TAU
        })
        .collect();

    let probe_field: Vec<f64> = (0..n_probes)
        .map(|i| {
            let pr = dev_val["magnetics"]["b_field_pol_probe"][i]["position"][0]["r"].as_f64().unwrap();
            let pz = dev_val["magnetics"]["b_field_pol_probe"][i]["position"][0]["z"].as_f64().unwrap();
            let ang = dev_val["magnetics"]["b_field_pol_probe"][i]["poloidal_angle"].as_f64().unwrap();
            let h = 1.0e-4_f64;
            let (mut dr, mut dz) = (0.0_f64, 0.0_f64);
            for &(r, z, cur) in &cells {
                dr += (fy_kernel::kernels::mutual_scalar(pr + h, pz, r, z)
                    - fy_kernel::kernels::mutual_scalar(pr - h, pz, r, z))
                    / (2.0 * h)
                    * cur;
                dz += (fy_kernel::kernels::mutual_scalar(pr, pz + h, r, z)
                    - fy_kernel::kernels::mutual_scalar(pr, pz - h, r, z))
                    / (2.0 * h)
                    * cur;
            }
            let bz = dr / (TAU * pr);
            let br = -dz / (TAU * pr);
            br * ang.cos() + bz * ang.sin() + probe_coil[i]
        })
        .collect();

    // Build canonical FYO reconstruction input bundle (full-turn Wb + 3-sample time window)
    let times = [1.996, 2.000, 2.004];
    let flux_loops: Vec<Value> = (0..n_loops)
        .map(|i| {
            let full_turn_wb = (loop_plasma[i] + loop_coil[i]) * TAU;
            json!({
                "name": dev_val["magnetics"]["flux_loop"][i]["name"],
                "flux": { "time": times, "data": [full_turn_wb, full_turn_wb, full_turn_wb] },
                "sigma": 0.005
            })
        })
        .collect();
    let probes: Vec<Value> = (0..n_probes)
        .map(|i| {
            let b = probe_field[i];
            json!({
                "name": dev_val["magnetics"]["b_field_pol_probe"][i]["name"],
                "field": { "time": times, "data": [b, b, b] },
                "sigma": 0.002
            })
        })
        .collect();
    let coils: Vec<Value> = (0..n_coils)
        .map(|i| {
            json!({
                "name": dev_val["pf_active"]["coil"][i]["name"],
                "current_unit": "A.turn",
                "current": { "time": times, "data": [aturns[i], aturns[i], aturns[i]] }
            })
        })
        .collect();

    let bundle_path = dir.join("fyo_recon_bundle.json");
    let bundle = json!({
        "schema": "fylite.eq-reconstruct/1",
        "cocos": 17,
        "device": "generic-d",
        "ip_a": 4.5e5,
        "b_tor_t": -2.5,
        "settings": {
            "r_min": 1.20,
            "r_max": 2.50,
            "z_min": -1.10,
            "z_max": 1.10,
            "nw": 33,
            "nh": 33,
            "time_s": 2.000,
            "half_window_s": 0.005,
            "probes": true,
            "npp": 1,
            "nff": 1,
            "max_iter": 400
        },
        "magnetics": {
            "flux_unit": "Wb/full_turn",
            "flux_loop": flux_loops,
            "b_field_pol_probe": probes
        },
        "pf_active": {
            "coil": coils
        }
    });
    fs::write(&bundle_path, serde_json::to_vec_pretty(&bundle).unwrap()).unwrap();

    // 1. Stop after preprocess and inspect channel audit
    let rec_pre = dir.join("rec_pre");
    let pre_out = fy(&[
        "run",
        "eq",
        "reconstruct",
        "--config",
        bundle_path.to_str().unwrap(),
        "--record",
        rec_pre.to_str().unwrap(),
        "--stop-after",
        "preprocess",
        "--json",
    ]);
    assert!(
        pre_out.status.success(),
        "reconstruct --stop-after preprocess failed: {}",
        String::from_utf8_lossy(&pre_out.stderr)
    );
    let pre_m = parse_stdout_json(&pre_out);
    assert_eq!(pre_m["run_state"], "paused");
    assert_eq!(pre_m["stages"][1]["id"], "preprocess");
    assert_eq!(pre_m["stages"][1]["status"], "completed");

    let ch = fy(&[
        "run",
        "eq",
        "inspect",
        "--record",
        rec_pre.to_str().unwrap(),
        "--channel",
        "loops:0",
        "--json",
    ]);
    assert!(ch.status.success(), "{}", String::from_utf8_lossy(&ch.stderr));
    let ch_val = parse_stdout_json(&ch);
    assert_eq!(ch_val["channel"]["kind"], "loops");
    assert_eq!(ch_val["channel"]["samples"], 3);

    // 2. Resume to gate
    let rec_full = dir.join("rec_full");
    let full_out = fy(&[
        "run",
        "eq",
        "reconstruct",
        "--config",
        bundle_path.to_str().unwrap(),
        "--record",
        rec_full.to_str().unwrap(),
        "--resume-from",
        rec_pre.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        full_out.status.success(),
        "reconstruct --resume-from failed: {}",
        String::from_utf8_lossy(&full_out.stderr)
    );
    let full_m = parse_stdout_json(&full_out);
    assert_eq!(full_m["run_state"], "succeeded");
    assert_eq!(full_m["stages"][0]["status"], "reused");
    assert_eq!(full_m["stages"][1]["status"], "reused");
    assert_eq!(full_m["stages"][4]["id"], "gate");
    assert_eq!(full_m["stages"][4]["summary"]["passed"], true);
    assert_eq!(full_m["trust_badge"]["status"], "verified");
    assert!(rec_full.join("equilibrium.fyo.jsonld").is_file());
    assert!(rec_full.join("entry.fyo.jsonld").is_file());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn validate_cert_accepts_valid_and_rejects_malformed() {
    let dir = scratch_dir("cert");
    let good = dir.join("valid_cert.json");
    fs::write(&good, serde_json::to_vec_pretty(&valid_cert_json()).unwrap()).unwrap();
    let ok = fy(&["validate", "--cert", good.to_str().unwrap(), "--json"]);
    assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    let rep = parse_stdout_json(&ok);
    assert_eq!(rep["ok"], true);

    let mut bad_time = valid_cert_json();
    bad_time["time_ns"] = json!(4.42e9);
    let bad_time_p = dir.join("bad_time.json");
    fs::write(&bad_time_p, serde_json::to_vec(&bad_time).unwrap()).unwrap();
    let r1 = fy(&["validate", "--cert", bad_time_p.to_str().unwrap(), "--json"]);
    assert!(!r1.status.success());
    assert_eq!(parse_stdout_json(&r1)["ok"], false);

    let mut non_spd = valid_cert_json();
    non_spd["covariance"] = json!([[1.0, 2.0], [2.0, 1.0]]);
    let non_spd_p = dir.join("non_spd.json");
    fs::write(&non_spd_p, serde_json::to_vec(&non_spd).unwrap()).unwrap();
    let r2 = fy(&["validate", "--cert", non_spd_p.to_str().unwrap(), "--json"]);
    assert!(!r2.status.success());
    assert_eq!(parse_stdout_json(&r2)["ok"], false);

    let mut no_sign = valid_cert_json();
    no_sign["owner_signoff"] = json!("   ");
    let no_sign_p = dir.join("no_sign.json");
    fs::write(&no_sign_p, serde_json::to_vec(&no_sign).unwrap()).unwrap();
    let r3 = fy(&["validate", "--cert", no_sign_p.to_str().unwrap(), "--json"]);
    assert!(!r3.status.success());

    let _ = fs::remove_dir_all(&dir);
}

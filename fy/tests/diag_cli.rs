#![cfg(feature = "cli")]

use std::process::Command;

#[test]
fn temporal_reconstruction_uses_native_transport_and_resumes_blind_forecast() {
    use serde_json::{json, Value};

    // Independent two-volume backward Euler with conductance 1 at the
    // interior and outer faces and capacities [1, 2].
    let step = |old: [f64; 2], dt: f64| {
        let a = 1.0 / dt + 1.0;
        let d = 2.0 / dt + 2.0;
        let p = old[0] / dt + 10.0;
        let q = 2.0 * old[1] / dt - 10.0 + 90.0;
        [(d * p + q) / (a * d - 1.0), (p + a * q) / (a * d - 1.0)]
    };
    let times = [1.0, 1.1, 1.2, 1.3, 1.4];
    let slices: Vec<_> = times.iter().enumerate()
        .map(|(i, time)| json!({"index": i, "time_s": time})).collect();
    let mut truth = vec![[100.0, 120.0]];
    for pair in times.windows(2) {
        truth.push(step(*truth.last().unwrap(), pair[1] - pair[0]));
    }
    let mut observations = Vec::new();
    for k in 0..2 {
        for (state, fraction) in [(0, 0.25), (1, 0.75)] {
            observations.push(json!({
                "channel_id": format!("channel-{state}"),
                "state_index":state, "time_s":times[k] + fraction * (times[k + 1] - times[k]),
                "value": (1.0 - fraction) * truth[k][state] + fraction * truth[k + 1][state],
                "sigma":0.02,
            }));
        }
    }
    observations.push(json!({"channel_id":"elm-spike","state_index":0,"time_s":1.001,"value":500.0,"sigma":0.02}));
    let mut request = json!({
        "schema":"fydida.temporal-reconstruction/1","device":"manufactured","shot":1,
        "model":{
            "kind":"fylite.temperature-fvm/1","rho_faces":[0.0,0.5,1.0],
            "capacity_j_per_ev":[1.0,2.0],"face_metric":[0.0,1.0,1.0],
            "diffusivity":[0.0,0.5,0.25],"edge_temperature_ev":90.0,
        },
        "slices":slices[..3], "controls":[[10.0,-5.0],[10.0,-5.0]],
        "observations":observations, "initial_guess":[[99.0,117.0],[98.0,116.0],[97.0,115.0]],
        "innovation_sigma":[0.05,0.05], "initial_prior":{"mean":truth[0],"sigma":[0.05,0.05]},
        "phase_gate":{"event_times_s":times,"min_phase":0.2,"max_phase":0.8,"min_cycle_duration_s":0.09},
        "solver":{"max_iterations":20,"step_tol":1e-9,"damping":1e-3,"fd_step":1e-5},
        "forecast":{"slices":slices[3..],"controls":[[10.0,-5.0],[10.0,-5.0]],"observed_states":truth[3..]},
    });
    let dir = std::env::temp_dir().join(format!("fy-diag-temporal-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("request.json");
    let run = |request: &Value| {
        std::fs::write(&input, serde_json::to_vec(request).unwrap()).unwrap();
        Command::new(env!("CARGO_BIN_EXE_fy")).args(["run", "diag", "reconstruct-temporal"])
            .arg(&input).output().unwrap()
    };
    let smooth = run(&request);
    assert!(smooth.status.success(), "{}", String::from_utf8_lossy(&smooth.stderr));
    let smooth: Value = serde_json::from_slice(&smooth.stdout).unwrap();
    assert_eq!(smooth["used_observations"], 4);
    assert_eq!(smooth["phase_rejections"], 1);
    assert!(smooth["max_relative_conservation_error"].as_f64().unwrap() < 1e-12);
    assert!(smooth["holdout"]["total_chi2"].as_f64().unwrap() < 1e-12);
    for (prediction, expected) in smooth["forecast"].as_array().unwrap().iter().zip(&truth[2..]) {
        for (i, value) in expected.iter().enumerate() {
            assert!((prediction["state"][i].as_f64().unwrap() - value).abs() < 1e-8);
        }
    }
    let mut resume = json!({
        "schema":request["schema"],"device":request["device"],"shot":request["shot"],
        "model":request["model"],"checkpoint":smooth["checkpoint"],
        "forecast":{"slices":slices[3..],"controls":[[10.0,-5.0],[10.0,-5.0]]},
    });
    let resumed = run(&resume);
    assert!(resumed.status.success(), "{}", String::from_utf8_lossy(&resumed.stderr));
    let resumed: Value = serde_json::from_slice(&resumed.stdout).unwrap();
    assert_eq!(resumed["forecast"], smooth["forecast"]);

    let mut compiled = request.clone();
    compiled["solver"]["backend"] = json!("compiled");
    for (index, sample) in compiled["observations"].as_array_mut().unwrap().iter_mut().enumerate() {
        sample["provenance"] = json!(format!("test:record/{index}"));
        sample["sources"] = json!([format!("test:source/{index}")]);
    }
    let fitted = run(&compiled);
    assert!(fitted.status.success(), "{}", String::from_utf8_lossy(&fitted.stderr));
    let fitted: Value = serde_json::from_slice(&fitted.stdout).unwrap();
    assert_eq!(fitted["execution_plan"]["observations"].as_array().unwrap().len(), 4);
    assert!(fitted["holdout"]["total_chi2"].as_f64().unwrap() < 1e-12);

    resume["model"]["edge_temperature_ev"] = json!(91.0);
    let rejected = run(&resume);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("binding mismatch"));
    let mut incomplete_phase_cycle = request.clone();
    incomplete_phase_cycle["phase_gate"]["event_times_s"] = json!([1.0, 1.1, 1.3]);
    let gated = run(&incomplete_phase_cycle);
    assert!(gated.status.success(), "{}", String::from_utf8_lossy(&gated.stderr));
    let gated: Value = serde_json::from_slice(&gated.stdout).unwrap();
    assert_eq!(gated["used_observations"], 2);
    assert_eq!(gated["phase_rejections"], 3);

    let mut delayed_event = request.clone();
    delayed_event["phase_gate"]["event_times_s"] = json!([1.0, 1.1, 1.15, 1.2, 1.3]);
    delayed_event["phase_gate"]["event_available_times_s"] = json!([1.01, 1.11, 1.21, 1.2, 1.3]);
    let delayed = run(&delayed_event);
    assert!(delayed.status.success(), "{}", String::from_utf8_lossy(&delayed.stderr));
    let delayed: Value = serde_json::from_slice(&delayed.stdout).unwrap();
    assert_eq!(delayed["used_observations"], 2);
    assert_eq!(delayed["phase_gate_audit"]["event_times_s"], json!([1.0, 1.1]));
    assert_eq!(delayed["phase_gate_audit"]["event_available_times_s"], json!([1.01, 1.11]));
    assert_eq!(delayed["forecast"], gated["forecast"]);

    delayed_event["phase_gate"]["event_available_times_s"] = json!([1.01, 1.11, 1.14, 1.2, 1.3]);
    let rejected = run(&delayed_event);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("at or after each event"));

    let mut scoped_gates = request.clone();
    scoped_gates.as_object_mut().unwrap().remove("phase_gate");
    scoped_gates["phase_gates"] = json!([
        {"id":"elm","channel_ids":["elm-spike"],"event_times_s":times,
         "min_phase":0.2,"max_phase":0.8,"min_cycle_duration_s":0.09},
        {"id":"sawtooth","channel_ids":["channel-0"],"event_times_s":[1.0,1.1,1.3],
         "min_phase":0.2,"max_phase":0.8,"min_cycle_duration_s":0.09},
    ]);
    let scoped = run(&scoped_gates);
    assert!(scoped.status.success(), "{}", String::from_utf8_lossy(&scoped.stderr));
    let scoped: Value = serde_json::from_slice(&scoped.stdout).unwrap();
    assert_eq!(scoped["used_observations"], 3);
    assert_eq!(scoped["phase_rejections"], 2);
    assert_eq!(scoped["phase_gates_audit"][0]["matched_observations"], 1);
    assert_eq!(scoped["phase_gates_audit"][1]["matched_observations"], 2);
    assert_eq!(scoped["phase_gates_audit"][1]["accepted_observations"], 1);

    let mut delayed_observation = request.clone();
    delayed_observation["observations"]
        .as_array_mut()
        .unwrap()
        .push(json!({"channel_id":"pending","time_s":1.125,"available_time_s":1.201}));
    let delayed = run(&delayed_observation);
    assert!(delayed.status.success(), "{}", String::from_utf8_lossy(&delayed.stderr));
    let delayed: Value = serde_json::from_slice(&delayed.stdout).unwrap();
    assert_eq!(delayed["observation_availability_audit"]["pending_observations"], 1);
    for field in ["used_observations", "phase_rejections", "trajectory", "checkpoint", "forecast"] {
        assert_eq!(delayed[field], smooth[field], "{field}");
    }

    request["observations"][0]["time_s"] = json!(1.3);
    let rejected = run(&request);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("outside the training time window"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn diag_routes_to_the_shared_frontend_and_dida_is_retired() {
    let fy = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_fy"))
            .args(args)
            .output()
            .expect("run fy")
    };

    let root = fy(&["--help"]);
    assert!(root.status.success());
    let help = String::from_utf8(root.stdout).unwrap();
    for verb in ["run", "data", "list", "validate", "doctor", "serve", "help"] {
        assert!(help.contains(verb), "{help}");
    }
    assert!(!help.contains("dida"), "{help}");

    let run_help = fy(&["run", "--help"]);
    assert!(run_help.status.success());
    let run_help_text = String::from_utf8(run_help.stdout).unwrap();
    assert!(run_help_text.contains("diag"), "{run_help_text}");

    let diag = fy(&["run", "diag", "fit-magnetic", "--help"]);
    assert!(diag.status.success());
    let help = String::from_utf8(diag.stdout).unwrap();
    assert!(help.contains("fy run diag fit-magnetic"), "{help}");

    let reconstruct = fy(&["run", "diag", "reconstruct", "--help"]);
    assert!(reconstruct.status.success());
    let help = String::from_utf8(reconstruct.stdout).unwrap();
    for label in [
        "fy run diag reconstruct",
        "--device",
        "--shot",
        "--time",
        "--model",
    ] {
        assert!(help.contains(label), "{help}");
    }

    let retired = fy(&["dida", "--help"]);
    assert_eq!(retired.status.code(), Some(2));
    let message = String::from_utf8(retired.stderr).unwrap();
    assert!(
        message.contains("`dida` is retired") && message.contains("fy run diag"),
        "{message}"
    );

    let retired_diag = fy(&["diag", "--help"]);
    assert_eq!(retired_diag.status.code(), Some(2));
    let diag_msg = String::from_utf8(retired_diag.stderr).unwrap();
    assert!(
        diag_msg.contains("`diag` is retired") && diag_msg.contains("fy run diag"),
        "{diag_msg}"
    );

    let version = fy(&["run", "diag", "--version"]);
    assert!(version.status.success(), "{version:?}");
    let version_line = String::from_utf8(version.stdout).unwrap();
    assert!(
        version_line.starts_with(&format!("fy run diag {} sp=", fy_dida::VERSION)),
        "unexpected diag --version output: {version_line}"
    );

    let missing_flags = fy(&["run", "diag", "reconstruct"]);
    assert_eq!(missing_flags.status.code(), Some(2), "{missing_flags:?}");
    assert!(
        !String::from_utf8_lossy(&missing_flags.stderr).trim().is_empty(),
        "expected CLI parse error on stderr"
    );
}

#[test]
fn reconstruct_routes_the_model_and_writes_a_typed_rejection_receipt() {
    let directory =
        std::env::temp_dir().join(format!("fy-diag-reconstruct-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let assembly = directory.join("assembly.json");
    let model = directory.join("model.json");
    std::fs::write(
        directory.join("dataset.json"),
        r#"{"_ids":"fylite_reconstruction_model","@type":"fylite:ReconstructionModel","schema":"unknown"}"#,
    )
    .unwrap();
    std::fs::write(
        &assembly,
        r#"{"$source":{"test":"file:dataset.json"},"merge":["test"]}"#,
    )
    .unwrap();
    std::fs::write(
        &model,
        r#"{"schema":"fylite.magnetic-reconstruction/1","device":"other"}"#,
    )
    .unwrap();

    let command = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_fy"));
        command.args([
            "run",
            "diag",
            "reconstruct",
            "--device",
            "synthetic",
            "--shot",
            "1",
            "--time",
            "0.25",
            "--assembly",
        ])
        .arg(&assembly)
        .arg("--out")
        .arg(&directory);
        command
    };
    let routed = command().output().unwrap();
    assert_eq!(routed.status.code(), Some(1), "{routed:?}");
    let routed_receipt = std::fs::read_to_string(directory.join("reconstruction.json")).unwrap();
    let routed_receipt: serde_json::Value = serde_json::from_str(&routed_receipt).unwrap();
    assert_eq!(
        routed_receipt["stages"]["M"]["reason"],
        "unsupported FyLite reconstruction model schema",
    );

    let data_digest = routed_receipt["acquisition_record"]["document_sha256"].as_str().unwrap();
    assert_eq!(data_digest.len(), 64);

    for (fields, expected) in [
        (
            r#""shot":2,"time_ns":250000000"#,
            "native reconstruction model shot 2 differs from requested 1",
        ),
        (
            r#""shot":1,"time_ns":249999999"#,
            "native reconstruction model time_ns 249999999 differs from requested 250000000",
        ),
        (
            r#""shot":1,"time_ns":"250000000""#,
            "native reconstruction model time_ns must be an integer",
        ),
    ] {
        std::fs::write(
            directory.join("dataset.json"),
            format!(r#"{{"_ids":"fylite_reconstruction_model","@type":"fylite:ReconstructionModel",
                "schema":"fylite.magnetic-reconstruction/1","device":"synthetic",{fields}}}"#),
        )
        .unwrap();
        let result = command().output().unwrap();
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        let receipt = std::fs::read_to_string(directory.join("reconstruction.json")).unwrap();
        let receipt: serde_json::Value = serde_json::from_str(&receipt).unwrap();
        assert_eq!(receipt["stages"]["M"]["failure_phase"], "host_input");
        assert_eq!(receipt["stages"]["M"]["reason"], expected);
        let changed_digest = receipt["acquisition_record"]["document_sha256"].as_str().unwrap();
        assert_eq!(changed_digest.len(), 64);
        assert_ne!(changed_digest, data_digest);
    }

    let result = command().arg("--model").arg(&model).output().unwrap();
    assert_eq!(result.status.code(), Some(1), "{result:?}");
    let receipt = std::fs::read_to_string(directory.join("reconstruction.json")).unwrap();
    std::fs::remove_dir_all(directory).unwrap();
    let receipt: serde_json::Value = serde_json::from_str(&receipt).unwrap();
    assert_eq!(receipt["schema"], "fydida.reconstruction/1");
    assert_eq!(receipt["stages"]["M"]["failure_phase"], "host_input");
    assert_eq!(
        receipt["stages"]["M"]["reason"],
        "native reconstruction model device differs from the requested slice"
    );
    assert_eq!(
        receipt["host_model"]["document_sha256"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    assert_eq!(receipt["stages"]["D"]["status"], "blocked");
    assert_eq!(receipt["stages"]["K"]["status"], "blocked");
    let qualification = &receipt["experimental_qualification"];
    assert_eq!(qualification["full_mdk_qualified"], false);
    assert_eq!(qualification["M"]["numerical_status"], "failed");
    assert_eq!(qualification["D"]["blocking_reasons"][0], "blocked by M");
    assert_eq!(qualification["K"]["blocking_reasons"][0], "blocked by D");
}

fn synthetic_dida_request_json() -> serde_json::Value {
    use serde_json::json;
    let nr = 49usize;
    let nz = 49usize;
    let grid_r: Vec<f64> = (0..nr).map(|i| 1.25 + (1.5 / (nr - 1) as f64) * i as f64).collect();
    let grid_z: Vec<f64> = (0..nz).map(|j| -0.75 + (1.5 / (nz - 1) as f64) * j as f64).collect();
    let mut boundary_psi_wb = Vec::with_capacity(nr * nz);
    for &r in &grid_r {
        for &z in &grid_z {
            boundary_psi_wb.push(0.45 * (1.0 - ((r - 2.0).powi(2) + z * z) / (0.62 * 0.62)));
        }
    }
    let wall_rz: Vec<[f64; 2]> = (0..32)
        .map(|k| {
            let th = std::f64::consts::TAU * k as f64 / 32.0;
            [2.0 + 0.62 * th.cos(), 0.62 * th.sin()]
        })
        .collect();
    let rhot = [0.0, 0.25, 0.5, 0.75, 1.0];
    let ne_val = [4.0e19, 3.6e19, 2.9e19, 1.8e19, 5.0e18];
    let te_val = [2400.0, 2100.0, 1450.0, 750.0, 90.0];
    let ti_val = [1800.0, 1550.0, 1100.0, 600.0, 85.0];
    let mut obs = vec![
        json!({"id":"ip","family":"magnetics","role":"fit","measured":3.0e5,"sigma":8e3,"unit":"A","geometry":{"kind":"plasma_current"}}),
        json!({"id":"bp-out","family":"magnetics","role":"fit","measured":-0.08,"sigma":0.02,"unit":"T","geometry":{"kind":"poloidal_probe","r_m":2.58,"z_m":0.0,"angle_rad":1.5707963267948966}}),
        json!({"id":"chord-ne","family":"interferometer","role":"fit","measured":3.4e19,"sigma":2e18,"unit":"m^-2","geometry":{"kind":"chord_density","start_rz_m":[1.30,0.0],"end_rz_m":[2.70,0.0],"subsegments":16,"gauss_order":4}}),
        json!({"id":"chord-pol","family":"polarimeter","role":"fit","measured":-0.03,"sigma":0.015,"unit":"rad","geometry":{"kind":"chord_faraday","start_rz_m":[1.30,0.08],"end_rz_m":[2.70,0.08],"wavelength_m":118.8e-6,"subsegments":16,"gauss_order":4}}),
        json!({"id":"holdout-te-05","family":"thomson_scattering","role":"holdout","measured":1450.0,"sigma":80.0,"unit":"eV","geometry":{"kind":"point_channel","r_m":2.31,"z_m":0.0,"quantity":"te"}}),
    ];
    for (idx, r_frac) in rhot.iter().enumerate() {
        let r_m = 2.0 + r_frac * 0.58;
        obs.push(json!({"id":format!("ts-ne-{idx}"),"family":"thomson_scattering","role":"fit","measured":ne_val[idx],"sigma":ne_val[idx]*0.05,"unit":"m^-3","geometry":{"kind":"point_channel","r_m":r_m,"z_m":0.0,"quantity":"ne"}}));
        obs.push(json!({"id":format!("ts-te-{idx}"),"family":"thomson_scattering","role":"fit","measured":te_val[idx],"sigma":te_val[idx]*0.05,"unit":"eV","geometry":{"kind":"point_channel","r_m":r_m,"z_m":0.0,"quantity":"te"}}));
        obs.push(json!({"id":format!("cxrs-ti-{idx}"),"family":"charge_exchange","role":"fit","measured":ti_val[idx],"sigma":ti_val[idx]*0.06,"unit":"eV","geometry":{"kind":"point_channel","r_m":r_m,"z_m":0.0,"quantity":"ti"}}));
    }
    json!({
        "device": "synthetic-tok",
        "shot": 99001,
        "time_ns": 4_200_000_000i64,
        "equilibrium_id": "eq-synth",
        "model_id": "fydida-universal/1",
        "basis": "mtanh",
        "n_radial_basis": 6,
        "coupled_m_d_k": true,
        "bootstrap_model": "sauter",
        "bootstrap_coupling": "picard",
        "max_iterations": 2,
        "grad_tol": 1e-3,
        "equilibrium": {
            "grid_r_m": grid_r,
            "grid_z_m": grid_z,
            "initial_psi_wb": boundary_psi_wb,
            "signed_b0_t": 1.8,
            "r_geo_m": 2.0,
            "target_ip_a": 3.0e5,
            "f_edge_t_m": 3.6,
            "pressure_edge_pa": 50.0,
            "shape_psi_n": [0.0, 0.5, 1.0],
            "p_shape": [-1.0e5, -0.6e5, 0.0],
            "ff_shape": [-0.15, -0.1, 0.0],
            "axis_window_r": [1.5, 2.5],
            "axis_window_z": [-0.4, 0.4],
            "boundary": {"kind": "dirichlet", "boundary_psi_wb": boundary_psi_wb, "wall_rz_m": wall_rz}
        },
        "priors": {
            "ne": {"active": true, "constant_fallback": 2.5e19, "lower_value": 1e17, "upper_value": 2e20},
            "te": {"active": true, "constant_fallback": 1500.0, "lower_value": 10.0, "upper_value": 1e4},
            "ti": {"active": true, "constant_fallback": 1200.0, "lower_value": 10.0, "upper_value": 1e4}
        },
        "sources": {
            "rho_n": [0.0, 0.25, 0.5, 0.75, 1.0],
            "s_particle_m3_s": [1.2e19, 1.0e19, 0.7e19, 0.4e19, 0.1e19],
            "q_e_w_m3": [1.8e5, 1.4e5, 0.9e5, 0.4e5, 0.1e5],
            "q_i_w_m3": [1.0e5, 0.8e5, 0.5e5, 0.2e5, 0.05e5],
            "j_driven_a_m2": [1.5e5, 1.0e5, 0.5e5, 0.2e5, 0.0],
            "edge_metric_m": 0.45, "edge_ne_m3": 5.0e18, "edge_te_ev": 90.0, "edge_ti_ev": 85.0
        },
        "observations": obs
    })
}

#[test]
fn fy_run_dida_assimilate_and_uq_emit_record_four_ids_and_entry() {
    use serde_json::{json, Value};
    let dir = std::env::temp_dir().join(format!("fy-run-dida-door-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let req = synthetic_dida_request_json();

    for (code, extra_settings, out_name) in [
        ("code/dida_assimilate", json!([]), "rec_assimilate"),
        (
            "code/dida_uq",
            json!([
                {"sets_parameter": {"id": "setting#coupled_m_d_k"}, "literal_value": true},
                {"sets_parameter": {"id": "setting#bootstrap_coupling"}, "literal_value": "post_hoc"},
                {"sets_parameter": {"id": "setting#uq_method"}, "literal_value": "multi_chain_nuts"},
                {"sets_parameter": {"id": "setting#nuts_draws"}, "literal_value": 40},
                {"sets_parameter": {"id": "setting#nuts_warmup"}, "literal_value": 40},
                {"sets_parameter": {"id": "setting#nuts_chains"}, "literal_value": 2}
            ]),
            "rec_uq",
        ),
    ] {
        let plan_path = dir.join(format!("{out_name}_plan.jsonld"));
        let out_dir = dir.join(out_name);
        let plan = json!({
            "@id": format!("plan/{out_name}"),
            "@type": "spo:ComputationPlan",
            "prescribes_code": {"id": code},
            "parameters": extra_settings,
            "inputs": [
                {"binds_port": {"port_name": "request", "port_direction": "input"}, "bound_to": req}
            ]
        });
        std::fs::write(&plan_path, serde_json::to_string_pretty(&plan).unwrap()).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_fy"))
            .args(["run"])
            .arg(&plan_path)
            .arg("-o")
            .arg(&out_dir)
            .output()
            .expect("run fy run");
        assert!(
            output.status.success(),
            "fy run {code} failed: stdout={}\nstderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let rec_text = std::fs::read_to_string(out_dir.join("record.jsonld")).unwrap();
        let rec: Value = serde_json::from_str(&rec_text).unwrap();
        for fname in [
            "record.jsonld",
            "equilibrium.fyo.jsonld",
            "core_profiles.fyo.jsonld",
            "core_transport.fyo.jsonld",
            "core_sources.fyo.jsonld",
            "entry.fyo.jsonld",
        ] {
            assert!(out_dir.join(fname).is_file(), "missing {fname} in {out_name}");
        }
        let eq_doc: Value = serde_json::from_str(
            &std::fs::read_to_string(out_dir.join("equilibrium.fyo.jsonld")).unwrap(),
        )
        .unwrap();
        assert_ne!(eq_doc["time_slice"][0]["profiles_2d"][0]["j_tor"], Value::Null);
        let entry: Value = serde_json::from_str(
            &std::fs::read_to_string(out_dir.join("entry.fyo.jsonld")).unwrap(),
        )
        .unwrap();
        let dr = &entry["record"];
        assert_eq!(dr["@context"], "https://fusion-yun.github.io/fyo/latest/");
        assert_eq!(dr["@type"], "spo:InvocationRecord");
        assert_eq!(dr["mem008_fit_only_locked"], true);
        assert!(dr["fisher_identifiability"]["effective_dof"].as_f64().unwrap() > 0.0);
        assert!(dr["stage_c_closure"]["i_total_a"].as_f64().unwrap().is_finite());
        assert_eq!(rec["run_state"], "succeeded");
        if code == "code/dida_uq" {
            assert!(dr["uq"]["nuts"]["r_hat_max"].as_f64().unwrap().is_finite());
            assert_eq!(dr["multi_model_envelope"]["te"]["epistemic_std"].as_array().map(|a| a.len()), Some(33));
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn fy_diag_assimilate_and_uq_subcommands_run_directly() {
    use serde_json::Value;
    let dir = std::env::temp_dir().join(format!("fy-diag-subcmd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let req_path = dir.join("req.json");
    let mut req = synthetic_dida_request_json();
    req["coupled_m_d_k"] = serde_json::json!(true);
    req["bootstrap_coupling"] = serde_json::json!("post_hoc");
    req["nuts_draws"] = serde_json::json!(40);
    req["nuts_warmup"] = serde_json::json!(40);
    req["nuts_chains"] = serde_json::json!(2);
    std::fs::write(&req_path, serde_json::to_string_pretty(&req).unwrap()).unwrap();

    for sub in ["assimilate", "uq"] {
        let out_dir = dir.join(sub);
        let output = Command::new(env!("CARGO_BIN_EXE_fy"))
            .args(["run", "diag", sub])
            .arg(&req_path)
            .arg("--out")
            .arg(&out_dir)
            .output()
            .expect("run fy diag");
        assert!(output.status.success(), "fy diag {sub}: {}", String::from_utf8_lossy(&output.stderr));
        let rec: Value = serde_json::from_str(
            &std::fs::read_to_string(out_dir.join("record.jsonld")).unwrap(),
        )
        .unwrap();
        assert_eq!(rec["record"]["@context"], "https://fusion-yun.github.io/fyo/latest/");
        assert_eq!(rec["record"]["@type"], "spo:InvocationRecord");
        assert_eq!(rec["facts"]["cocos"]["value"], 17.0);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn cli_diag_inspect_reports_mdk_stages_and_compares_runs() {
    use serde_json::{json, Value};
    let dir = std::env::temp_dir().join(format!("fy_diag_inspect_{}", std::process::id()));
    let run_a = dir.join("run_a");
    let run_b = dir.join("run_b");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&run_a).unwrap();
    std::fs::create_dir_all(&run_b).unwrap();

    let mk_recon = |q0_d: f64, w_d: f64, status_k: &str| {
        json!({
            "status": "converged",
            "complete": true,
            "status_summary": {
                "execution_status": "succeeded",
                "convergence_status": "converged",
                "physics_check_status": "passed"
            },
            "time_alignment_warnings": [
                {
                    "diagnostic": "core_profiles",
                    "requested_time_s": 1.0,
                    "sample_time_s": 0.75,
                    "delta_s": -0.25,
                    "max_skew_s": 0.05
                }
            ],
            "stages": {
                "M": {
                    "status": "converged",
                    "product": {
                        "mhd_scalars": {
                            "ip_a": 420000.0,
                            "q0": 0.95,
                            "q95": 4.2,
                            "beta_poloidal": 0.55,
                            "li_3": 1.05,
                            "chi2_dof": 1.15
                        },
                        "gs_profiles": {
                            "pressure_eq_pa": [1.0e4, 0.5e4, 0.0]
                        },
                        "surface_geometry": {
                            "volume_m3": [0.0, 1.0, 2.0]
                        }
                    }
                },
                "D": {
                    "status": "converged",
                    "product": {
                        "mhd_scalars": {
                            "ip_a": 420000.0,
                            "q0": q0_d,
                            "q95": 4.1,
                            "beta_poloidal": 0.62,
                            "li_3": 1.02,
                            "chi2_dof": 0.98
                        },
                        "gs_profiles": {
                            "pressure_eq_pa": [w_d, 0.5 * w_d, 0.0]
                        },
                        "surface_geometry": {
                            "volume_m3": [0.0, 1.0, 2.0]
                        }
                    }
                },
                "K": {
                    "status": status_k
                }
            }
        })
    };

    std::fs::write(
        run_a.join("reconstruction.json"),
        serde_json::to_string_pretty(&mk_recon(1.05, 1.2e4, "converged")).unwrap(),
    )
    .unwrap();
    std::fs::write(
        run_b.join("reconstruction.json"),
        serde_json::to_string_pretty(&mk_recon(1.25, 1.5e4, "failed")).unwrap(),
    )
    .unwrap();

    let single = Command::new(env!("CARGO_BIN_EXE_fy"))
        .args(["run", "diag", "inspect"])
        .arg(&run_a)
        .output()
        .expect("run fy run diag inspect");
    assert!(single.status.success(), "{}", String::from_utf8_lossy(&single.stderr));
    let single_json: Value = serde_json::from_slice(&single.stdout).unwrap();
    assert_eq!(single_json["stages"]["D"]["metrics"]["q0"].as_f64(), Some(1.05), "{single_json}");
    assert_eq!(single_json["stages"]["K"]["status"].as_str(), Some("converged"), "{single_json}");
    assert_eq!(single_json["time_alignment_warnings"].as_array().map(|a| a.len()), Some(1));

    let compared = Command::new(env!("CARGO_BIN_EXE_fy"))
        .args(["run", "diag", "inspect"])
        .arg(&run_b)
        .args(["--stage", "D", "--compare"])
        .arg(&run_a)
        .output()
        .expect("run fy diag inspect --compare");
    assert!(compared.status.success(), "{}", String::from_utf8_lossy(&compared.stderr));
    let compared_json: Value = serde_json::from_slice(&compared.stdout).unwrap();
    assert!(compared_json["compare"]["stages"]["D"]["q0"]["delta"].is_number(), "{compared_json}");

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn cli_diag_compare_emits_comparison_record_with_six_findings() {
    use serde_json::{json, Value};

    let dir = std::env::temp_dir().join(format!("fy-diag-compare-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let linspace = |start: f64, end: f64, n: usize| -> Vec<f64> {
        (0..n)
            .map(|k| start + (end - start) * k as f64 / (n - 1) as f64)
            .collect()
    };
    let torus = |pressure: f64| -> Value {
        let gr = linspace(1.0, 2.6, 33);
        let gz = linspace(-0.8, 0.8, 33);
        let psi: Vec<f64> = gr
            .iter()
            .flat_map(|r| {
                gz.iter()
                    .map(move |z| ((r - 1.8) / 0.4).powi(2) + (z / 0.4).powi(2))
            })
            .collect();
        let boundary: Vec<f64> = (0..=90)
            .flat_map(|k| {
                let t = 2.0 * std::f64::consts::PI * k as f64 / 90.0;
                [1.8 + 0.4 * t.cos(), 0.4 * t.sin()]
            })
            .collect();
        json!({
            "code": "code/dida_reconstruct",
            "fields": {
                "grid_r": {"data": gr},
                "grid_z": {"data": gz},
                "psi": {"data": psi},
                "boundary": {"data": boundary},
                "psin_1d": {"data": [0.0, 0.5, 1.0]},
                "pres": {"data": [pressure, pressure, pressure]},
                "qpsi": {"data": [0.5, 1.0, 1.5]}
            },
            "facts": {
                "psi_axis": {"value": 0.0},
                "psi_bnd": {"value": 1.0},
                "axis_r": {"value": 1.8},
                "axis_z": {"value": 0.0},
                "ip": {"value": 6e5},
                "bcentr": {"value": 2.0},
                "q0": {"value": 0.5},
                "q95": {"value": 1.45},
                "li3": {"value": 0.8}
            }
        })
    };

    let subj = dir.join("subject.json");
    let refp = dir.join("reference.json");
    let sawtooth = dir.join("sawtooth.json");
    std::fs::write(&subj, serde_json::to_vec(&torus(10000.0)).unwrap()).unwrap();
    std::fs::write(&refp, serde_json::to_vec(&torus(5000.0)).unwrap()).unwrap();
    std::fs::write(
        &sawtooth,
        serde_json::to_vec(&json!({
            "r_lfs": 1.8 + 0.4 * 0.5_f64.sqrt(),
            "z": 0.0,
            "source": "data:synthetic/inversion"
        }))
        .unwrap(),
    )
    .unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_fy"))
        .args(["run", "diag", "compare"])
        .arg(&subj)
        .arg(&refp)
        .args(["--sawtooth"])
        .arg(&sawtooth)
        .output()
        .expect("run fy diag compare");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let parsed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(parsed["@type"], "fyo:ComparisonRecord");
    assert_eq!(parsed["has_finding"].as_array().map(|a| a.len()), Some(6));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn fy_diag_init_request_writes_valid_template_and_refuses_overwrite() {
    use serde_json::Value;
    let dir = std::env::temp_dir().join(format!("fy_diag_init_req_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let req_path = dir.join("diag_req.json");

    let out = Command::new(env!("CARGO_BIN_EXE_fy"))
        .args([
            "run",
            "diag",
            "init-request",
            "--device",
            "generic-d",
            "--shot",
            "1234",
            "--time",
            "2.5",
            "--kind",
            "uq",
            "--out",
        ])
        .arg(&req_path)
        .output()
        .expect("run fy diag init-request");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let receipt: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(receipt["device"], "generic-d");
    assert_eq!(receipt["shot"], 1234);
    assert_eq!(receipt["kind"], "uq");

    let body: Value = serde_json::from_str(&std::fs::read_to_string(&req_path).unwrap()).unwrap();
    assert_eq!(body["cocos"], 17);
    assert_eq!(body["uq_method"], "nuts");

    // Generated template passes `fy validate --observations`
    let val = Command::new(env!("CARGO_BIN_EXE_fy"))
        .args(["validate", "--observations"])
        .arg(&req_path)
        .args(["--json"])
        .output()
        .expect("run fy validate --observations");
    assert!(val.status.success(), "{}", String::from_utf8_lossy(&val.stderr));

    // Refuses overwrite
    let dup = Command::new(env!("CARGO_BIN_EXE_fy"))
        .args(["run", "diag", "init-request", "--device", "generic-d", "--out"])
        .arg(&req_path)
        .output()
        .expect("run duplicate fy diag init-request");
    assert!(!dup.status.success());

    std::fs::remove_dir_all(&dir).unwrap();
}

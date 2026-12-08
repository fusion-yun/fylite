//! Fast pulse plan resolution, native execution and snapshot continuation.

use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

fn scratch_dir(case: &str) -> std::path::PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = std::env::temp_dir().join(format!(
        "fylite-fast-cli-{case}-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&scratch).unwrap();
    scratch
}

fn plan() -> Value {
    let bind = |port: &str, document: Value| json!({"binds_port": {"port_name": port, "port_direction": "input"}, "bound_to": document});
    json!({
        "@id": "plan/synthetic-fast-pulse",
        "@type": "spo:ComputationPlan",
        "prescribes_code": {"id": "code/fast_pulse"},
        "inputs": [
            bind("device", json!({"id":"synthetic-miller"})),
            bind("pulse_schedule", json!({"start_s":0., "end_s":0.01, "channels":{
                "edge": {"kind":"poloidal_flux_boundary", "actuator":"cs", "waveforms":{
                    "edge_flux_rate_wb_s":{"interpolation":"hold",
                        "samples":[[0., 0.05], [0.005, -0.03], [0.01, 0.]]}
                }},
                "rf": {"kind":"icrh_launcher", "actuator":"antenna", "waveforms":{
                    "power_w":{"interpolation":"linear", "samples":[[0., 1e5], [0.01, 3e5]]}
                }},
                "lh": {"kind":"lhcd_launcher", "actuator":"grill", "waveforms":{
                    "power_w":{"interpolation":"hold", "samples":[[0., 4e4], [0.005, 8e4], [0.01, 0.]]}
                }},
                "d": {"kind":"gas", "actuator":"valve", "species":"D", "waveforms":{
                    "particles_per_s":{"interpolation":"linear", "samples":[[0., 0.], [0.01, 2e19]]}
                }}
            }})),
            bind("fast_launch", json!({
                "shape": {"r0_m":3., "z0_m":0., "a_m":1., "elongation":1.5,
                    "delta_upper":0.3, "delta_lower":0.1},
                "face_widths_m": [0., 0.3, 0.7, 1.],
                "profile_widths_m": [0., 0.5, 1.],
                "reference_field_t":5., "angular_points":128,
                "edge_flux_rate_wb_s":0.05, "flux_scale_wb":2.,
                "initial_psi_wb":[0., 0.09, 0.49, 1.],
                "initial_q":(vec![15.7; 4]),
                "initial_nuclei":{
                    "deuterium":(vec![4e19; 3]), "tritium":(vec![3e19; 3]), "helium":(vec![2e18; 3]),
                    "fast_helium":(vec![0.; 3]), "fast_energy":(vec![0.; 3])
                },
                "initial_te_ev":(vec![1e4; 3]), "initial_ti_ev":(vec![8e3; 3]),
                "profile_exponent":2., "density_edge_fraction":0.2,
                "edge_temperature_ev":(vec![100.; 2]),
                "fuel_tau_s":(vec![5.; 2]), "ash_tau_s":10., "heat_tau_s":[2., 3.],
                "fusion_births":false,
                "icrh_heating":{"rf":{"absorbed_fraction":0.75, "electron_fraction":0.4,
                    "shape":[1., 0.5, 0.1]}},
                "lh_heating":{"lh":{"absorbed_fraction":0.5, "electron_fraction":1.,
                    "current_a_per_absorbed_w":-0.1,
                    "shape":[0.1, 1., 0.5]}},
                "stock_scales":[3e22, 3e22, 1.2e21, 2e7, 2e7],
                "coordinate_scales":[3e22, 3e22, 1.2e21, 1e4, 1e4]
            })),
            bind("fast_integration", json!({
                "initial_dt_s":0.005, "minimum_dt_s":1e-5, "maximum_dt_s":0.005,
                "maximum_steps":20, "absolute_tolerance":(vec![1e-12; 15]),
                "relative_tolerance":(vec![0.05; 15]), "event_tolerance_s":1e-9
            }))
        ]
    })
}

fn run(plan: &Path, record: &Path, resume: Option<&Path>) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fy"));
    command.arg("run").arg(plan).arg("--record").arg(record);
    if let Some(path) = resume {
        // Completion must persist even with the default 30-minute cadence.
        command.arg("--resume").arg(path);
    } else {
        command.args(["--snapshot-every", "0.000000001"]);
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stderr).unwrap()
}

fn snapshot_payload(path: &Path) -> Value {
    let envelope: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    serde_json::from_str(envelope["payload"].as_str().unwrap()).unwrap()
}

fn bind_shape_targets(plan: &mut Value) {
    let shape = plan["inputs"][2]["bound_to"]["shape"].clone();
    let hold = |target: Value| {
        json!({"interpolation":"hold",
        "samples":[[0.,target],[0.005,target],[0.01,target]]})
    };
    plan["inputs"][1]["bound_to"]["channels"]["limiter"] = json!({
        "kind":"limiter_shape","actuator":"shape",
        "waveforms":{"r0_m":hold(shape["r0_m"].clone()),"a_m":hold(shape["a_m"].clone())}
    });
    plan["inputs"][1]["bound_to"]["channels"]["axis_flux"] = json!({
        "kind":"isoflux_point","actuator":"axis",
        "waveforms":{"r_m":hold(shape["r0_m"].clone()),"z_m":hold(shape["z0_m"].clone()),
            "psi_wb":hold(json!(0.))}
    });
    plan["inputs"][2]["bound_to"]["shape_target_tolerances"] =
        json!({"r0_m":0.,"a_m":0.,"psi_wb":0.02});
}

fn bind_edge_isoflux(plan: &mut Value) {
    let shape = &plan["inputs"][2]["bound_to"]["shape"];
    let r = shape["r0_m"].as_f64().unwrap() + shape["a_m"].as_f64().unwrap();
    let z = shape["z0_m"].as_f64().unwrap();
    plan["inputs"][1]["bound_to"]["channels"]["edge_target"] = json!({
        "kind":"isoflux_point","actuator":"edge_flux",
        "waveforms":{
            "r_m":{"interpolation":"hold","samples":[[0.,r],[0.01,r]]},
            "z_m":{"interpolation":"hold","samples":[[0.,z],[0.01,z]]},
            "psi_wb":{"interpolation":"linear","samples":[[0.,1.],[0.005,1.0002],[0.01,1.0001]]}
        }
    });
    plan["inputs"][2]["bound_to"]["edge_isoflux_channel"] = json!("edge_target");
}

fn check_resume(case: &str, mut plan: Value) {
    bind_shape_targets(&mut plan);
    if case == "compact" {
        bind_edge_isoflux(&mut plan);
        plan["inputs"][1]["bound_to"]["channels"]
            .as_object_mut()
            .unwrap()
            .remove("edge");
        let height = json!({"interpolation":"linear","samples":[[0.,0.05],[0.005,0.1],[0.01,0.]]});
        let channels = &mut plan["inputs"][1]["bound_to"]["channels"];
        channels["limiter"]["waveforms"]["z0_m"] = height.clone();
        channels["axis_flux"]["waveforms"]["z_m"] = height.clone();
        channels["edge_target"]["waveforms"]["z_m"] = height;
        let radii = |radius: f64| {
            json!({"interpolation":"linear","samples":[
                [0.,radius],[0.005,radius*1.01],[0.008,radius],[0.01,radius]
            ]})
        };
        channels["limiter"]["waveforms"]["r0_m"] = radii(1.8);
        channels["limiter"]["waveforms"]["a_m"] = radii(0.8);
        channels["axis_flux"]["waveforms"]["r_m"] = radii(1.8);
        channels["edge_target"]["waveforms"]["r_m"] = radii(2.6);
        plan["inputs"][2]["bound_to"]["shape_target_tolerances"]["r0_m"] = json!(1e-14);
        plan["inputs"][2]["bound_to"]["shape_target_tolerances"]["a_m"] = json!(1e-14);
        plan["inputs"][2]["bound_to"]["vertical_shape_channel"] = json!("limiter");
        plan["inputs"][2]["bound_to"]["homothetic_shape_channel"] = json!("limiter");
    }
    let scratch = scratch_dir(case);
    let file = scratch.join("plan.jsonld");
    fs::write(&file, serde_json::to_vec(&plan).unwrap()).unwrap();
    let continuous = scratch.join("continuous");
    run(&file, &continuous, None);
    let previous = continuous.join("pulse-snapshot.previous.json");
    let previous_payload = snapshot_payload(&previous);
    let intermediate = previous_payload["window"]["checkpoint"]["time_s"]
        .as_f64()
        .unwrap();
    assert!(intermediate > 0. && intermediate < 0.01);
    let resumed = scratch.join("resumed");
    let log = run(&file, &resumed, Some(&previous));
    let events: Vec<_> = log.lines().filter(|line| line.starts_with("Fast pulse snapshot")).collect();
    let windows = previous_payload["window"]["checkpoint"]["accepted"]["steps"].as_array().unwrap().len();
    assert_eq!(events[0], format!("Fast pulse snapshot restored: time_s={intermediate}, accepted_windows={windows}"));
    assert!(events.last().unwrap().starts_with("Fast pulse snapshot saved: time_s=0.01, "));
    let final_snapshot = continuous.join("pulse-snapshot.json");
    let final_bytes = fs::read(&final_snapshot).unwrap();
    if case == "conventional" {
        let default_cadence = scratch.join("default-cadence");
        let output = Command::new(env!("CARGO_BIN_EXE_fy"))
            .arg("run")
            .arg(&file)
            .arg("--record")
            .arg(&default_cadence)
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        for file in ["pulse-snapshot.json", "pulse-snapshot.previous.json"] {
            assert_eq!(fs::read(default_cadence.join(file)).unwrap(), final_bytes);
        }
        let log = String::from_utf8(output.stderr).unwrap();
        assert_eq!(log.lines().filter(|line| line.starts_with("Fast pulse snapshot saved")).count(), 1);
    }
    let replayed = scratch.join("horizon-replay");
    run(&file, &replayed, Some(&final_snapshot));
    assert_eq!(fs::read(replayed.join("pulse-snapshot.json")).unwrap(), final_bytes);
    if case == "conventional" {
        // A verified previous generation is the recovery baseline after a torn current.
        let backup_bytes = fs::read(&previous).unwrap();
        fs::write(&final_snapshot, b"incomplete snapshot").unwrap();
        run(&file, &continuous, Some(&previous));
        assert_eq!(fs::read(&final_snapshot).unwrap(), final_bytes);
        assert_eq!(fs::read(&previous).unwrap(), backup_bytes);
    }
    let continuous_payload = snapshot_payload(&final_snapshot);
    let resumed_payload = snapshot_payload(&resumed.join("pulse-snapshot.json"));
    assert_eq!(continuous_payload["window"]["checkpoint"]["time_s"], 0.01);
    let edge = continuous_payload["window"]["checkpoint"]["accepted"]["final_state"]["psi_edge"]
        .as_f64()
        .unwrap();
    assert!((edge - 1.0001).abs() < 1e-14);

    assert_eq!(
        snapshot_payload(&resumed.join("pulse-snapshot.previous.json")),
        previous_payload,
    );

    assert_eq!(
        serde_json::to_vec(&continuous_payload).unwrap(),
        serde_json::to_vec(&resumed_payload).unwrap()
    );
    let state = &continuous_payload["window"]["checkpoint"]["accepted"]["final_state"];
    let gas = state["gas_inventory"]["delivered"][0].as_f64().unwrap();
    assert!((gas / 1e17 - 1.).abs() < 1e-14);
    let delivery_time = &state["gas_delivery"];
    let mid = 0.5
        * (delivery_time["t_start_s"].as_f64().unwrap()
            + delivery_time["t_end_s"].as_f64().unwrap());
    let expected_w = 1e5 + 2e7 * mid;
    let accounts = state["source_accounts"].as_array().unwrap();
    let rf = accounts.iter().find(|row| row["name"] == "rf").unwrap();
    let energy = &state["source_energy_j"]["rf"];
    assert!((energy["injected_j"].as_f64().unwrap() - 2000.).abs() < 1e-9);
    assert!((energy["unabsorbed_j"].as_f64().unwrap() - 500.).abs() < 1e-9);

    assert!((rf["injected_w"].as_f64().unwrap() / expected_w - 1.).abs() < 1e-14);
    assert!((rf["unabsorbed_w"].as_f64().unwrap() / expected_w - 0.25).abs() < 1e-14);
    let lh = accounts.iter().find(|row| row["name"] == "lh").unwrap();
    assert_eq!(lh["injected_w"], 8e4);
    assert_eq!(lh["driven_a"], -4000.);
    let lh_energy = &state["source_energy_j"]["lh"];
    assert!((lh_energy["injected_j"].as_f64().unwrap() - 600.).abs() < 1e-9);
    assert!((lh_energy["unabsorbed_j"].as_f64().unwrap() - 300.).abs() < 1e-9);
    for ids in [
        "summary",
        "equilibrium",
        "core_profiles",
        "core_sources",
        "core_transport",
        "pf_active",
        "entry",
    ] {
        let read = |dir: &Path| {
            let mut doc: Value =
                serde_json::from_slice(&fs::read(dir.join(format!("{ids}.fyo.jsonld"))).unwrap())
                    .unwrap();
            doc.as_object_mut().unwrap().remove("@id");
            serde_json::to_vec(&doc).unwrap()
        };
        assert_eq!(read(&continuous), read(&resumed), "{ids}");
        assert_eq!(read(&continuous), read(&replayed), "{ids}");
    }
    let load_ids = |name: &str| -> Value {
        serde_json::from_slice(&fs::read(continuous.join(format!("{name}.fyo.jsonld"))).unwrap())
            .unwrap()
    };
    let equilibrium = load_ids("equilibrium");
    let entry = load_ids("entry");
    if case == "compact" {
        assert_eq!(
            entry["record"]["fylite:shape_control"],
            json!({"scale":"limiter","translation":"limiter","edge_isoflux":"edge_target"})
        );
    } else {
        assert!(entry["record"].get("fylite:shape_control").is_none());
    }
    assert_eq!(
        entry["record"]["fylite:pulse_completion"],
        json!({"reason":"schedule_end","scheduled_end_s":0.01,"accepted_end_s":0.01})
    );
    let channel_bindings = entry["record"]["fylite:pulse_channels"].as_object().unwrap();
    let scheduled = plan["inputs"][1]["bound_to"]["channels"].as_object().unwrap();
    assert_eq!(channel_bindings.len(), scheduled.len());
    for (name, channel) in scheduled {
        let binding = &channel_bindings[name];
        assert_eq!(binding["kind"], channel["kind"]);
        assert_eq!(binding["actuator"], channel["actuator"]);
        assert_eq!(binding.get("species"), channel.get("species"));
    }
    let flux = &entry["record"]["fylite:boundary_flux"];
    assert_eq!(flux["fast_start_s"], 0.);
    assert_eq!(flux["fast_end_s"], 0.01);
    assert_eq!(flux["initial_edge_psi_wb"], 1.);
    assert_eq!(flux["final_edge_psi_wb"], edge);
    assert!((flux["edge_psi_change_wb"].as_f64().unwrap() - 0.0001).abs() < 1e-14);
    assert!(flux.get("burnthrough_flux_consumed_wb").is_none());
    for slice in equilibrium["time_slice"].as_array().unwrap() {
        let t = slice["time"].as_f64().unwrap();
        let expected_change = if case == "conventional" {
            0.05 * t.min(0.005) - 0.03 * (t - 0.005).max(0.)
        } else if t <= 0.005 {
            0.0002 * (t / 0.005)
        } else {
            0.0002 - 0.0001 * ((t - 0.005) / 0.005)
        };
        let psi = slice["profiles_1d"]["psi"].as_array().unwrap();
        let boundary = psi.last().unwrap().as_f64().unwrap();
        assert!((boundary - (1. + expected_change)).abs() < 1e-14, "{case} at {t}");
    }
    let profiles = load_ids("core_profiles");
    let summary = load_ids("summary");
    for ids in ["summary", "equilibrium", "core_profiles", "core_sources", "core_transport", "pf_active"] {
        assert_eq!(
            load_ids(ids)["is_about"],
            json!({"@id": if case == "conventional" { "synthetic-miller" } else { "synthetic-compact" }})
        );
    }
    let count = summary["time"].as_array().unwrap().len();
    let quantities = &summary["global_quantities"];
    let extensions = &entry["record"]["fylite:pulse_summary_extensions"];
    let edge_rate = &extensions["fylite:edge_psi_rate_wb_s"];
    assert_eq!(edge_rate["fylite:time_sample"], "last_substep");
    let rates = edge_rate["value"].as_array().unwrap();
    assert_eq!(rates.len(), count);
    assert!(rates[0].is_null());
    let expected_rate = if case == "conventional" { -0.03 } else { -0.02 };
    let final_rate = rates.last().unwrap().as_f64().unwrap();
    // Isoflux advances divide a difference of two approximately 1 Wb values
    // by the accepted substep size, amplifying endpoint roundoff.
    let substep_s = state["gas_delivery"]["dt_s"].as_f64().unwrap();
    let roundoff = 4. * f64::EPSILON / substep_s;
    assert!((final_rate - expected_rate).abs() <= roundoff);
    assert_eq!(*rates.last().unwrap(), state["edge_rate"]);
    let substeps = &extensions["fylite:last_substep_start_s"];
    assert_eq!(substeps["fylite:time_sample"], "last_substep");
    let starts = substeps["value"].as_array().unwrap();
    assert_eq!(starts.len(), count);
    assert!(starts[0].is_null());
    assert_eq!(*starts.last().unwrap(), state["gas_delivery"]["t_start_s"]);
    for (start, window) in starts[1..].iter().zip(summary["time"].as_array().unwrap().windows(2)) {
        let start = start.as_f64().unwrap();
        assert!(start >= window[0].as_f64().unwrap() && start < window[1].as_f64().unwrap());
    }
    assert_eq!(load_ids("pf_active")["coil"], json!([]));
    for key in [
        "fylite:ne_line_m3",
        "greenwald_fraction",
        "fylite:beta_n_thermal",
    ] {
        let series = if key.starts_with("fylite:") { &extensions[key] } else { &quantities[key] };
        let values = series["value"].as_array().unwrap();
        assert_eq!(values.len(), count);
        assert!(values.iter().all(|value| value.as_f64().unwrap() > 0.));
    }
    assert_eq!(extensions["fylite:power_radiated_time_sample"], "last_substep");
    assert!(quantities["power_radiated"].get("fylite:time_sample").is_none());
    assert_eq!(extensions["fylite:f_radiation"]["fylite:time_sample"], "last_substep");
    for key in ["power_radiated", "fylite:f_radiation"] {
        let series = if key.starts_with("fylite:") { &extensions[key] } else { &quantities[key] };
        let values = series["value"].as_array().unwrap();
        assert_eq!(values.len(), count);
        assert!(values[0].is_null());
        assert!(values.last().unwrap().as_f64().unwrap() >= 0.);
    }
    let sources = load_ids("core_sources");
    let transport = load_ids("core_transport");
    let model = &transport["model"][0];
    assert_eq!(model["identifier"]["name"], "fast_inventory");
    let diagnostics = &entry["record"]["fylite:pulse_transport_diagnostics"][0];
    assert_eq!(diagnostics["identifier"], model["identifier"]);
    let rows = diagnostics["profiles_1d"].as_array().unwrap();
    assert_eq!(rows.len(), count);
    for (row, published) in rows.iter().zip(model["profiles_1d"].as_array().unwrap()) {
        assert_eq!(row["time"], published["time"]);
    }
    let initial_tau = &rows[0]["fylite:thermal_confinement_time"];
    assert!(initial_tau["electron"].is_null() && initial_tau["ion"].is_null());
    let final_tau = &rows.last().unwrap()["fylite:thermal_confinement_time"];
    assert_eq!(final_tau["fylite:time_sample"], "last_substep");
    assert_eq!(final_tau["electron"], state["thermal_confinement_time_s"][0]);
    assert_eq!(final_tau["ion"], state["thermal_confinement_time_s"][1]);
    let loss = &rows.last().unwrap()["fylite:thermal_confinement_loss"];
    assert_eq!(loss["fylite:time_sample"], "last_substep");
    assert!(rows[0]["fylite:thermal_confinement_loss"]["electron"].is_null());
    let mut total_loss = 0.;
    for (i, species) in ["electron", "ion"].into_iter().enumerate() {
        let expected = state["stocks"][i + 3].as_f64().unwrap() / final_tau[species].as_f64().unwrap();
        let measured = loss[species].as_f64().unwrap();
        assert_eq!(loss[species], state["thermal_confinement_loss_w"][i]);
        assert!((measured / expected - 1.).abs() < 1e-14);
        total_loss += measured;
    }
    assert_eq!(state["power_balance"]["confinement_loss_w"], total_loss);
    if case == "conventional" {
        assert_eq!(final_tau["electron"], 2.);
        assert_eq!(final_tau["ion"], 3.);
    }
    if case == "compact" {
        let mid = equilibrium["time_slice"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["time"] == 0.005)
            .unwrap();
        assert!((mid["profiles_1d"]["psi"][3].as_f64().unwrap() - 1.0002).abs() < 1e-14);
        let initial = &equilibrium["time_slice"][0];
        let old_volume = initial["profiles_1d"]["volume"][3].as_f64().unwrap();
        let expanded_volume = mid["profiles_1d"]["volume"][3].as_f64().unwrap();
        assert!((expanded_volume / old_volume - 1.01_f64.powi(3)).abs() < 1e-14);
        assert_eq!(
            initial["profiles_1d"]["rho_tor_norm"],
            mid["profiles_1d"]["rho_tor_norm"]
        );
        assert_eq!(
            extensions["fylite:compression_power_w"]["fylite:time_sample"],
            "last_substep"
        );
        let work = extensions["fylite:compression_power_w"]["value"]
            .as_array()
            .unwrap();
        assert!(work[0].is_null());
        assert!(work.iter().filter_map(Value::as_f64).any(|p| p < 0.));
        assert!(work.iter().filter_map(Value::as_f64).any(|p| p > 0.));
        for (start, middle) in initial["boundary"]["outline"]["z"]
            .as_array()
            .unwrap()
            .iter()
            .zip(mid["boundary"]["outline"]["z"].as_array().unwrap())
        {
            let expected = 0.1 + 1.01 * (start.as_f64().unwrap() - 0.05);
            assert!((middle.as_f64().unwrap() - expected).abs() < 1e-14);
        }
        let rows = profiles["profiles_1d"].as_array().unwrap();
        let volumes = equilibrium["time_slice"][0]["profiles_1d"]["volume"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect::<Vec<_>>();
        for row in rows {
            for (name, density, charge) in [("C", 4e16, 6), ("Ne", 2e16, 10)] {
                let ion = row["ion"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|ion| ion["name"] == name)
                    .unwrap();
                if row["time"] == 0. {
                    assert!(ion["density_thermal"].as_array().unwrap().iter().all(|n| (n
                        .as_f64()
                        .unwrap()
                        / density
                        - 1.)
                        .abs()
                        < 1e-14));
                }
                assert_eq!(ion["element"][0]["z_n"], charge);
            }
        }
        for (name, initial_density, requested) in [("C", 4e16, 1e17), ("Ne", 2e16, 2e17)] {
            let inventory = &state["impurities"][name];
            let injected = inventory["injected"].as_f64().unwrap();
            let exhausted = inventory["exhausted"].as_f64().unwrap();
            let particles = inventory["particles"].as_array().unwrap();
            let stock: f64 = particles.iter().map(|x| x.as_f64().unwrap()).sum();
            assert!((injected / requested - 1.).abs() < 1e-14);
            assert!(exhausted > 0.);
            let initial = initial_density * volumes.last().unwrap();
            assert!(((stock + exhausted) / (initial + injected) - 1.).abs() < 1e-12);
            let decay = (-0.01_f64 / 0.1).exp();
            let exact = initial * decay + (requested / 0.01) * 0.1 * (1. - decay);
            assert!((stock / exact - 1.).abs() < 5e-4);
            let last = rows.last().unwrap()["ion"]
                .as_array()
                .unwrap()
                .iter()
                .find(|ion| ion["name"] == name)
                .unwrap();
            for (cell, (published, faces)) in particles.iter().zip(
                last["density_thermal"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .zip(volumes.windows(2)),
            ) {
                assert!(
                    (published.as_f64().unwrap() * (faces[1] - faces[0]) / cell.as_f64().unwrap()
                        - 1.)
                        .abs()
                        < 1e-14
                );
            }
        }
        assert!(
            quantities["power_radiated"]["value"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .as_f64()
                .unwrap()
                > 0.
        );
        let shear = extensions["fylite:itb_abs_shear"]["value"]
            .as_array()
            .unwrap();
        let target = extensions["fylite:itb_target_fraction"]["value"]
            .as_array()
            .unwrap();
        assert_eq!(shear.len(), count);
        assert_eq!(target.len(), count);
        assert_eq!(shear[0], 0.);
        assert_eq!(target[0], 0.05);
        let applied = &extensions["fylite:itb_applied_fraction"];
        assert_eq!(applied["fylite:time_sample"], "last_substep");
        let weights = applied["value"].as_array().unwrap();
        assert_eq!(weights.len(), count);
        assert!(weights[0].is_null());
        assert!(weights[1..].iter().any(|weight| weight.as_f64().unwrap() > 0.));
        assert_eq!(weights.last().unwrap(), &state["itb_applied_fraction"]);
        for (row, (s, f)) in equilibrium["time_slice"]
            .as_array()
            .unwrap()
            .iter()
            .zip(shear.iter().zip(target))
        {
            let profiles = &row["profiles_1d"];
            let radius: Vec<f64> =
                serde_json::from_value(profiles["rho_tor_norm"].clone()).unwrap();
            let q: Vec<f64> = serde_json::from_value(profiles["q"].clone()).unwrap();
            let left = radius
                .windows(2)
                .position(|r| r[0] <= 0.5 && 0.5 < r[1])
                .unwrap();
            let dq_dr = (q[left + 1] - q[left]) / (radius[left + 1] - radius[left]);
            let expected_s = (0.5 * dq_dr / (q[left] + (0.5 - radius[left]) * dq_dr)).abs();
            let x = ((0.5 - expected_s) / 0.4).clamp(0., 1.);
            assert!((s.as_f64().unwrap() - expected_s).abs() < 1e-14);
            assert!((f.as_f64().unwrap() - 0.05 * x * x * (3. - 2. * x)).abs() < 1e-14);
        }
        let pellets = &entry["record"]["fylite:pellet_accounts"];
        for (channel, isotope, requested, retained) in [
            ("pellet", "T", 1.5e17, 9e16),
            ("pellet_d", "D", 2.5e16, 1.0e16),
        ] {
            let pellet = &pellets[channel];
            assert_eq!(pellet["isotope"], isotope);
            assert!((pellet["requested_particles"].as_f64().unwrap() / requested - 1.).abs() < 1e-14);
            assert!((pellet["retained_particles"].as_f64().unwrap() / retained - 1.).abs() < 1e-14);
        }
        // Integrate the fixture waveforms independently of the solver and receipts.
        let elementary_charge = 1.602_176_634e-19;
        let beam_particles = 0.75 * (500. / 1e5 + (250. / 2.5e4) * 1.5_f64.ln())
            / elementary_charge;
        let initial_volume = equilibrium["time_slice"][0]["profiles_1d"]["volume"]
            .as_array().unwrap().last().unwrap().as_f64().unwrap();
        let expected = [
            initial_volume * 4e19 + 1e17 + 1e16 + beam_particles,
            initial_volume * 3e19 + 9e16,
        ];
        for (isotope, expected) in expected.into_iter().enumerate() {
            let actual = state["stocks"][isotope].as_f64().unwrap();
            assert!(
                (actual / expected - 1.).abs() < 1e-12,
                "isotope {isotope}: expected {expected:.16e}, got {actual:.16e}"
            );
        }
        let ec = sources["source"]
            .as_array()
            .unwrap()
            .iter()
            .find(|source| source["identifier"]["name"] == "ec")
            .unwrap();
        let rows = ec["profiles_1d"].as_array().unwrap();
        let before = rows.iter().find(|row| row["time"] == 0.005).unwrap();
        let after = rows.last().unwrap();
        assert!(before["electrons"]["energy"][0].as_f64().unwrap() > 0.);
        assert_eq!(before["electrons"]["energy"][2], 0.);
        assert_eq!(after["electrons"]["energy"][0], 0.);
        assert!(after["electrons"]["energy"][2].as_f64().unwrap() > 0.);
        assert_eq!(after["j_parallel"][0], 0.);
        assert!(after["j_parallel"][2].as_f64().unwrap() > 0.);
        let ec_energy = &state["source_energy_j"]["ec"];
        assert!((ec_energy["injected_j"].as_f64().unwrap() - 400.).abs() < 1e-9);
        let slab = accounts
            .iter()
            .find(|row| row["name"] == "ec_slab")
            .unwrap();
        let ne = state["electron_density"][2].as_f64().unwrap();
        let te = state["electron_temperature"][2].as_f64().unwrap();
        use fy_kernel::heating::{
            ec_absorbed_fraction, ec_optical_depth, ec_resonance_radius, EcMode,
        };
        let resonance = ec_resonance_radius(110e9, 1, 4., 1.8, 0.8).unwrap();
        let depth = ec_optical_depth(EcMode::O, 1, ne, te, resonance, 110e9).unwrap();
        let expected_absorbed = 4e4 * 0.8 * ec_absorbed_fraction(depth);
        assert!(expected_absorbed > 0. && expected_absorbed < 4e4);
        assert!((slab["electron_w"].as_f64().unwrap() / expected_absorbed - 1.).abs() < 1e-12);
        assert!(
            (slab["driven_a"].as_f64().unwrap() / (0.1 * expected_absorbed) - 1.).abs() < 1e-12
        );
        let missed = accounts
            .iter()
            .find(|row| row["name"] == "ec_off_resonance")
            .unwrap();
        assert_eq!(missed["unabsorbed_w"], missed["injected_w"]);
        assert_eq!(missed["driven_a"], 0.);
        let steered_off = accounts
            .iter()
            .find(|row| row["name"] == "ec_steered_off")
            .unwrap();
        assert_eq!(steered_off["unabsorbed_w"], steered_off["injected_w"]);
        assert_eq!(steered_off["driven_a"], 0.);
        let deposited = state["source_energy_j"]["ec_steered_off"]["electron_j"]
            .as_f64()
            .unwrap();
        assert!(deposited > 0. && deposited < 200.);
        let located = sources["source"]
            .as_array()
            .unwrap()
            .iter()
            .find(|source| source["identifier"]["name"] == "ec_located")
            .unwrap();
        let final_row = located["profiles_1d"].as_array().unwrap().last().unwrap();
        let heating: Vec<f64> =
            serde_json::from_value(final_row["electrons"]["energy"].clone()).unwrap();
        assert!(heating[1] > heating[0] && heating[1] > heating[2] && heating[1] > 0.);
        let integrated_power: f64 = heating
            .iter()
            .zip(volumes.windows(2))
            .map(|(power, faces)| power * (faces[1] - faces[0]))
            .sum();
        let located_account = accounts
            .iter()
            .find(|row| row["name"] == "ec_located")
            .unwrap();
        assert!(
            (integrated_power / located_account["electron_w"].as_f64().unwrap() - 1.).abs() < 1e-12
        );
        let drive = |name| accounts.iter().find(|row| row["name"] == name).unwrap();
        let co = drive("ec_predict_co");
        let counter = drive("ec_predict_counter");
        assert_eq!(co["model"], "ec_efficiency");
        assert_eq!(counter["model"], "ec_efficiency");
        let co_a = co["driven_a"].as_f64().unwrap();
        let counter_a = counter["driven_a"].as_f64().unwrap();
        assert!(co_a.abs() > 1e-9);
        assert!((counter_a / co_a + 1.).abs() < 1e-12);
        for (name, injected) in [("beam/full", 500.), ("beam/half", 250.)] {
            let counts = &entry["record"]["fylite:nbi_particles"][name];
            let expected = if name == "beam/full" {
                500. / 1e5
            } else {
                250. / 2.5e4 * 1.5_f64.ln()
            } / 1.602_176_634e-19;
            assert_eq!(counts["isotope"], "D");
            assert!((counts["incident_particles"].as_f64().unwrap() / expected - 1.).abs() < 1e-14);
            assert!((counts["thermalized_particles"].as_f64().unwrap() / expected - 0.75).abs() < 1e-14);
            let beam = sources["source"]
                .as_array()
                .unwrap()
                .iter()
                .find(|source| source["identifier"]["name"] == name)
                .unwrap();
            let final_row = beam["profiles_1d"].as_array().unwrap().last().unwrap();
            assert!(final_row["electrons"]["energy"][1].as_f64().unwrap() > 0.);
            assert!(final_row["total_ion_energy"][1].as_f64().unwrap() > 0.);
            let current = accounts.iter().find(|row| row["name"] == name).unwrap();
            let final_faces = equilibrium["time_slice"].as_array().unwrap().last().unwrap()
                ["profiles_1d"]["volume"].as_array().unwrap();
            for (profile, key) in [
                (&final_row["electrons"]["energy"], "electron_w"),
                (&final_row["total_ion_energy"], "ion_w"),
            ] {
                let density = profile.as_array().unwrap();
                assert_eq!(density.len() + 1, final_faces.len());
                let radial_power: f64 = density.iter().zip(final_faces.windows(2))
                    .map(|(value, face)| {
                        value.as_f64().unwrap()
                            * (face[1].as_f64().unwrap() - face[0].as_f64().unwrap())
                    })
                    .sum();
                let expected = current[key].as_f64().unwrap();
                assert!((radial_power / expected - 1.).abs() < 1e-13);
            }
            let expected_driven = if name == "beam/full" { 1500. } else { -750. };
            assert_eq!(current["driven_a"], expected_driven);
            assert!(final_row["j_parallel"][1].as_f64().unwrap() * expected_driven > 0.);
            let energy = &state["source_energy_j"][name];
            assert!((energy["injected_j"].as_f64().unwrap() - injected).abs() < 1e-9);
            assert!((energy["unabsorbed_j"].as_f64().unwrap() - 0.25 * injected).abs() < 1e-9);
        }
    }
    let lh_profiles = &sources["source"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["identifier"]["name"] == "lh")
        .unwrap()["profiles_1d"];
    assert!(lh_profiles[0].get("j_parallel").is_none());
    let driven_profile = &lh_profiles.as_array().unwrap().last().unwrap()["j_parallel"];
    assert_eq!(driven_profile.as_array().unwrap().len(), 3);
    assert!(driven_profile
        .as_array()
        .unwrap()
        .iter()
        .all(|cell| cell.as_f64().unwrap() < 0.));
    let physics = &equilibrium["time_slice"][0]["profiles_1d"];
    let thermal = &profiles["profiles_1d"][0]["grid"];
    assert_eq!(physics["rho_tor"].as_array().unwrap().len(), 4);
    assert_eq!(thermal["rho_tor"].as_array().unwrap().len(), 3);
    assert_eq!(physics["rho_tor_norm"][3], 1.);
    assert_eq!(thermal["rho_tor_norm"][2], 1.);
    assert_eq!(physics["volume"][0], 0.);
    assert_eq!(thermal["volume"][2], physics["volume"][3]);
    assert_eq!(
        physics["f"][3],
        if case == "conventional" { 15. } else { 7.2 }
    );
    if case == "conventional" {
        let mut changed = plan.clone();
        changed["inputs"][2]["bound_to"]["reference_field_t"] = json!(4.9);
        let changed_file = scratch.join("changed.jsonld");
        fs::write(&changed_file, serde_json::to_vec(&changed).unwrap()).unwrap();
        let corrupted_file = scratch.join("corrupted.json");
        let mut corrupted: Value = serde_json::from_slice(&fs::read(&previous).unwrap()).unwrap();
        corrupted["payload"] = json!("{}");
        fs::write(&corrupted_file, serde_json::to_vec(&corrupted).unwrap()).unwrap();
        let foreign_file = scratch.join("foreign-kernel.json");
        let mut foreign = previous_payload.clone();
        foreign["kernel_sha256"] = json!("11".repeat(32));
        let payload = foreign.to_string();
        let foreign = json!({
            "sha256": fy_kernel::checksum::sha256_hex(payload.as_bytes()),
            "payload": payload,
        });
        fs::write(&foreign_file, serde_json::to_vec(&foreign).unwrap()).unwrap();
        let wrong_clock_file = scratch.join("wrong-substep-clock.json");
        let mut wrong_clock = previous_payload.clone();
        let rows = wrong_clock["window"]["output_slices"].as_array_mut().unwrap();
        rows.last_mut().unwrap()["summary"]["last_substep_start"] = json!(0.01);
        let payload = wrong_clock.to_string();
        let envelope = json!({
            "sha256": fy_kernel::checksum::sha256_hex(payload.as_bytes()),
            "payload": payload,
        });
        fs::write(&wrong_clock_file, serde_json::to_vec(&envelope).unwrap()).unwrap();
        for (label, input, snapshot, message) in [
            (
                "plan-drift",
                &changed_file,
                &previous,
                "snapshot input plan SHA-256 mismatch",
            ),
            (
                "corrupted",
                &file,
                &corrupted_file,
                "snapshot payload SHA-256 mismatch",
            ),
            (
                "wrong-substep-clock",
                &file,
                &wrong_clock_file,
                "last substep must start within its accepted window",
            ),
            (
                "foreign-kernel",
                &file,
                &foreign_file,
                "snapshot kernel SHA-256 mismatch",
            ),
        ] {
            let dir = scratch.join(label);
            let output = Command::new(env!("CARGO_BIN_EXE_fy"))
                .arg("run")
                .arg(input)
                .arg("--record")
                .arg(&dir)
                .arg("--resume")
                .arg(snapshot)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1));
            let receipt = fs::read_to_string(dir.join("record.jsonld")).unwrap();
            assert!(receipt.contains(message), "{receipt}");
            assert!(!dir.join("pulse-snapshot.json").exists());
        }
    }
    fs::remove_dir_all(scratch).unwrap();
}

fn compact_plan() -> Value {
    let mut compact = plan();
    compact["inputs"][0]["bound_to"] = json!({"@id": "synthetic-compact"});
    let launch = &mut compact["inputs"][2]["bound_to"];
    launch["shape"] = json!({"r0_m":1.8, "z0_m":0.05, "a_m":0.8,
        "elongation":1.7, "delta_upper":0.35, "delta_lower":0.08});
    launch["face_widths_m"] = json!([0., 0.24, 0.56, 0.8]);
    launch["profile_widths_m"] = json!([0., 0.4, 0.8]);
    launch["reference_field_t"] = json!(4.0);
    compact
}

fn compact_steered_plan() -> Value {
    let mut compact = compact_plan();
    // Isolate fueling closure with fusion disabled and negligible residence losses.
    compact["inputs"][2]["bound_to"]["fuel_tau_s"] = json!([1e15, 1e15]);
    compact["inputs"][3]["bound_to"]["impurity_absolute_tolerance_particles"] = json!(1e10);
    compact["inputs"][3]["bound_to"]["impurity_relative_tolerance"] = json!(1e-5);
    compact["inputs"][3]["bound_to"]["maximum_steps"] = json!(100);
    compact["inputs"][2]["bound_to"]["initial_impurity_density_m3"] =
        json!({"C":[4e16,4e16,4e16],"Ne":[2e16,2e16,2e16]});
    for (name, rate) in [("C", 1e19), ("Ne", 2e19)] {
        compact["inputs"][2]["bound_to"]["impurity_feed"][name] =
            json!({"residence_s":0.1,"shape":[0.1,0.5,1.]});
        compact["inputs"][1]["bound_to"]["channels"][name] = json!({
            "kind":"impurity", "actuator":name, "species":name, "waveforms":{
                "particles_per_s":{"interpolation":"hold", "samples":[[0.,rate],[0.01,0.]]}
            }
        });
    }
    compact["inputs"][2]["bound_to"]["loc_soc"] = json!({"transition_density_m3": 3e19});
    compact["inputs"][2]["bound_to"]["internal_transport_barrier"] = json!({
        "rho":0.5, "width_u":0.1, "maximum_fraction":0.05,
        "full_abs_shear":0.1, "off_abs_shear":0.5
    });
    compact["inputs"][2]["bound_to"]["beta_transport_softening"] =
        json!({"start_beta_n":0.5, "full_beta_n":4., "maximum_loss_multiplier":2.});
    compact["inputs"][1]["bound_to"]["channels"]["ec"] = json!({
        "kind":"ec_launcher", "actuator":"mirror", "waveforms":{
            "power_w":{"interpolation":"hold", "samples":[[0., 4e4], [0.01, 4e4]]},
            "poloidal_angle_rad":{"interpolation":"hold", "samples":[[0., 0.], [0.005, 0.3], [0.01, 0.3]]},
            "toroidal_angle_rad":{"interpolation":"hold", "samples":[[0., -0.2], [0.005, 0.2], [0.01, 0.2]]}
        }
    });
    compact["inputs"][2]["bound_to"]["ec_heating"] = json!({"ec":{
        "absorbed_fraction":0.8, "electron_fraction":1., "current_a_per_absorbed_w":0.1,
        "shape":[1.,0.,0.],
        "steering":{"poloidal_rad":[0.,0.3], "toroidal_rad":[-0.2,0.2],
            "high_poloidal_shape":[0.,1.,0.], "high_toroidal_shape":[0.,1.,0.],
            "high_both_shape":[0.,0.,1.]}
    }});
    for (name, frequency) in [("ec_slab", 110e9), ("ec_off_resonance", 20e9)] {
        let mut channel = compact["inputs"][1]["bound_to"]["channels"]["ec"].clone();
        channel["actuator"] = json!(name);
        compact["inputs"][1]["bound_to"]["channels"][name] = channel;
        let mut binding = compact["inputs"][2]["bound_to"]["ec_heating"]["ec"].clone();
        binding["steering"]["optics"] =
            json!({"frequency_hz":frequency,"harmonic":1,"mode":"O","launcher_rz_m":[2.8,0.]});
        compact["inputs"][2]["bound_to"]["ec_heating"][name] = binding;
    }
    let mut steered_off = compact["inputs"][1]["bound_to"]["channels"]["ec_slab"].clone();
    steered_off["actuator"] = json!("ec_steered_off");
    steered_off["waveforms"]["poloidal_angle_rad"]["samples"] =
        json!([[0., 0.], [0.005, 1.4], [0.01, 1.4]]);
    compact["inputs"][1]["bound_to"]["channels"]["ec_steered_off"] = steered_off;
    let mut binding = compact["inputs"][2]["bound_to"]["ec_heating"]["ec_slab"].clone();
    binding["steering"]["poloidal_rad"] = json!([0., 1.4]);
    binding["shape"] = json!([0., 1., 0.]);
    compact["inputs"][2]["bound_to"]["ec_heating"]["ec_steered_off"] = binding;
    let mut located = compact["inputs"][1]["bound_to"]["channels"]["ec_slab"].clone();
    located["actuator"] = json!("ec_located");
    compact["inputs"][1]["bound_to"]["channels"]["ec_located"] = located;
    let mut binding = compact["inputs"][2]["bound_to"]["ec_heating"]["ec_slab"].clone();
    binding["steering"]["optics"]["launcher_rz_m"] = json!([2.8, 0.9]);
    binding["steering"]["optics"]["deposition_width_rho"] = json!(0.12);
    compact["inputs"][2]["bound_to"]["ec_heating"]["ec_located"] = binding;
    for (name, angle) in [("ec_predict_co", 0.4), ("ec_predict_counter", -0.4)] {
        compact["inputs"][1]["bound_to"]["channels"][name] = json!({
            "kind":"ec_launcher", "actuator":name, "waveforms":{
                "power_w":{"interpolation":"hold", "samples":[[0.,0.],[0.0099,1e3],[0.01,1e3]]},
                "poloidal_angle_rad":{"interpolation":"hold", "samples":[[0.,0.3],[0.01,0.3]]},
                "toroidal_angle_rad":{"interpolation":"hold", "samples":[[0.,angle],[0.01,angle]]}
            }
        });
        compact["inputs"][2]["bound_to"]["ec_heating"][name] = json!({
            "absorbed_fraction":0.8,"electron_fraction":1.,"shape":[0.,1.,0.],
            "steering":{"poloidal_rad":[0.,0.4],"toroidal_rad":[-0.5,0.5],
                "high_poloidal_shape":[0.,1.,0.], "high_toroidal_shape":[0.,1.,0.],
                "high_both_shape":[0.,1.,0.],
                "optics":{"frequency_hz":110e9,"harmonic":1,"mode":"O",
                    "launcher_rz_m":[2.8,0.7],"predict_current":true}}
        });
    }
    for (name, power, energy) in [("beam/full", 5e4, 1e5), ("beam/half", 2.5e4, 5e4)] {
        compact["inputs"][1]["bound_to"]["channels"][name] = json!({
            "kind":"nbi_energy_component", "actuator":"beam", "waveforms":{
                "power_w":{"interpolation":"hold", "samples":[[0., power], [0.01, power]]},
                "energy_ev":{"interpolation":"hold", "samples":[[0., energy], [0.01, energy]]}
            }
        });
        compact["inputs"][2]["bound_to"]["nbi_heating"][name] = json!({"isotope":"D", "absorbed_fraction":0.75, "shape":[0.1,1.,0.2],
                "current_a_per_absorbed_w": if name == "beam/full" { 0.04 } else { -0.04 }});
    }
    compact["inputs"][1]["bound_to"]["channels"]["beam/half"]["waveforms"]["energy_ev"] =
        json!({"interpolation":"linear", "samples":[[0., 5e4], [0.01, 7.5e4]]});
    compact["inputs"][1]["bound_to"]["channels"]["pellet"] = json!({
        "kind":"pellet", "actuator":"injector", "species":"T", "waveforms":{
            "particles_per_s":{"interpolation":"hold", "samples":[[0., 0.], [0.005, 3e19], [0.01, 0.]]},
            "speed_m_s":{"interpolation":"hold", "samples":[[0., 600.], [0.01, 600.]]}
        }
    });
    compact["inputs"][2]["bound_to"]["pellet_deposition"]["pellet"] =
        json!({"retained_fraction":0.6, "speed_range_m_s":[400.,800.]});
    compact["inputs"][1]["bound_to"]["channels"]["pellet_d"] = json!({
        "kind":"pellet", "actuator":"injector_d", "species":"D", "waveforms":{
            "particles_per_s":{"interpolation":"linear", "samples":[[0.,0.], [0.0025,1e19], [0.005,0.], [0.01,0.]]},
            "speed_m_s":{"interpolation":"hold", "samples":[[0.,500.], [0.01,500.]]}
        }
    });
    compact["inputs"][2]["bound_to"]["pellet_deposition"]["pellet_d"] =
        json!({"retained_fraction":0.4, "speed_range_m_s":[450.,550.]});
    compact
}

#[test]
fn fast_pulse_cli_resumes_previous_generation_and_reproduces_ids() {
    check_resume("conventional", plan());
    check_resume("compact", compact_steered_plan());
}

#[cfg(feature = "diag")]
#[test]
fn fast_pulse_cli_binds_published_profiles_to_fydida_discharge() {
    use fy_dida::dida::{
        ingest::{
            core_profiles::bind_ion_temperature,
            core_sources::{bind_electron_sources, ElectronSource},
        },
        state::StateIdentity,
    };

    let scratch = scratch_dir("fydida-discharge");
    let file = scratch.join("plan.jsonld");
    let mut input = plan();
    input["about_discharge"] = json!({
        "@id": "synthetic-miller/pulse/42",
        "pulse_number": 42,
        "performed_on": {"@id": "synthetic-miller"}
    });
    fs::write(&file, serde_json::to_vec(&input).unwrap()).unwrap();
    let continuous = scratch.join("continuous");
    run(&file, &continuous, None);
    let previous = continuous.join("pulse-snapshot.previous.json");
    let resumed = scratch.join("resumed");
    run(&file, &resumed, Some(&previous));
    let snapshot = fs::read(continuous.join("pulse-snapshot.json")).unwrap();
    assert_eq!(snapshot, fs::read(resumed.join("pulse-snapshot.json")).unwrap());

    let identity = StateIdentity {
        device: "synthetic-miller".into(),
        shot: 42,
        time_ns: 10_000_000,
        equilibrium_id: "synthetic-miller-equilibrium".into(),
        model_id: "fast-pulse".into(),
        cocos: 17,
        flux_unit: "Wb/full_turn".into(),
        radial_coordinate: "sqrt(Phi_t/Phi_t_edge)".into(),
    };
    for directory in [&continuous, &resumed] {
        let read = |ids| fs::read_to_string(directory.join(format!("{ids}.fyo.jsonld"))).unwrap();
        let profiles = sp_data::json::parse(&read("core_profiles")).unwrap();
        let sources = sp_data::json::parse(&read("core_sources")).unwrap();
        let ion = bind_ion_temperature(&profiles, &identity, "D", 0.01, 0.0).unwrap();
        assert_eq!(ion.profile.unit, "eV");
        assert_eq!(ion.profile.rho_n.first(), Some(&0.));
        assert_eq!(ion.profile.rho_n.last(), Some(&1.));

        let (_, heat) =
            bind_electron_sources(&sources, &identity, &["rf"], 0.01, 0.0, ElectronSource::HeatDensity)
                .unwrap();
        assert_eq!(heat[0].rho, ion.profile.rho_n);
        let equilibrium: Value = serde_json::from_str(&read("equilibrium")).unwrap();
        let frame = equilibrium["time_slice"].as_array().unwrap().last().unwrap();
        let volume = frame["profiles_1d"]["volume"].as_array().unwrap();
        let integrated_w: f64 = heat[0].values.iter().zip(volume.windows(2))
            .map(|(density, faces)| density * (faces[1].as_f64().unwrap() - faces[0].as_f64().unwrap()))
            .sum();
        let mut wrong_shot = identity.clone();
        wrong_shot.shot = 43;
        let err = bind_ion_temperature(&profiles, &wrong_shot, "D", 0.01, 0.0).err().unwrap();
        assert!(err.to_string().contains("pulse 42 != shot 43"));
        let err = bind_electron_sources(
            &sources, &identity, &["rf"], 0.009, 0.0, ElectronSource::HeatDensity,
        )
        .err()
        .unwrap();
        assert!(err.to_string().contains("outside requested time tolerance"));
        let entry: Value = serde_json::from_str(&read("entry")).unwrap();
        let start = entry["record"]["fylite:pulse_summary_extensions"]["fylite:last_substep_start_s"]
            ["value"].as_array().unwrap().last().unwrap().as_f64().unwrap();
        let expected_w = 0.75 * 0.4 * (1e5 + 2e7 * (0.01 + start) / 2.);
        assert!((integrated_w / expected_w - 1.).abs() < 1e-12);
    }

    let reject = |name: &str, plan: &Value, expected: &str| {
        let directory = scratch.join(name);
        fs::write(&file, serde_json::to_vec(plan).unwrap()).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_fy"))
            .arg("run")
            .arg(&file)
            .arg("--record")
            .arg(&directory)
            .arg("--resume")
            .arg(&previous)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let receipt = fs::read_to_string(directory.join("record.jsonld")).unwrap();
        assert!(receipt.contains(expected), "{receipt}");
        assert!(!directory.join("pulse-snapshot.json").exists());
    };
    let conflicting_flag = Command::new(env!("CARGO_BIN_EXE_fy"))
        .arg("run")
        .arg(&file)
        .arg("--record")
        .arg(scratch.join("conflicting-shot-flag"))
        .args(["--shot", "43"])
        .output()
        .unwrap();
    assert_eq!(conflicting_flag.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&conflicting_flag.stderr)
        .contains("--shot differs from about_discharge/pulse_number"));
    input["about_discharge"]["pulse_number"] = json!(43);
    reject("wrong-shot", &input, "snapshot input plan SHA-256 mismatch");
    input["about_discharge"]["performed_on"] = json!({"@id": "other-device"});
    reject("wrong-device", &input, "about_discharge/performed_on");
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn fast_pulse_cli_resumes_refracted_ec_deposition() {
    let mut input = plan();
    input["inputs"][1]["bound_to"]["channels"]["ec_ray"] = json!({
        "kind":"ec_launcher", "actuator":"mirror", "waveforms":{
            "power_w":{"interpolation":"hold","samples":[[0.,1000.],[0.01,1000.]]},
            "poloidal_angle_rad":{"interpolation":"hold","samples":[[0.,0.1],[0.01,0.1]]},
            "toroidal_angle_rad":{"interpolation":"hold","samples":[[0.,0.1],[0.01,0.1]]}
        }
    });
    input["inputs"][2]["bound_to"]["ec_heating"]["ec_ray"] = json!({
        "absorbed_fraction":0.8, "electron_fraction":1., "shape":[0.,0.,1.],
        "steering":{"poloidal_rad":[0.,0.3],"toroidal_rad":[-0.2,0.2],
            "high_poloidal_shape":[0.,0.,1.],"high_toroidal_shape":[0.,0.,1.],
            "high_both_shape":[0.,0.,1.],
            "optics":{"frequency_hz":270e9,"harmonic":2,"mode":"X",
                "launcher_rz_m":[4.15,0.2],"predict_current":true,"ray":{"exterior_width_m":0.3,"sol_width_psin":0.1}}}
    });
    let scratch = scratch_dir("ec-ray");
    let file = scratch.join("plan.jsonld");
    fs::write(&file, serde_json::to_vec(&input).unwrap()).unwrap();
    let continuous = scratch.join("continuous");
    run(&file, &continuous, None);
    let resumed = scratch.join("resumed");
    run(&file, &resumed, Some(&continuous.join("pulse-snapshot.previous.json")));
    let final_path = continuous.join("pulse-snapshot.json");
    assert_eq!(fs::read(&final_path).unwrap(), fs::read(resumed.join("pulse-snapshot.json")).unwrap());
    let payload = snapshot_payload(&final_path);
    let state = &payload["window"]["checkpoint"]["accepted"]["final_state"];
    let account = state["source_accounts"].as_array().unwrap().iter()
        .find(|row| row["name"] == "ec_ray").unwrap();
    assert_eq!(account["model"], "ec_ray");
    let electron = account["electron_w"].as_f64().unwrap();
    assert!(electron > 1. && electron <= 800.);
    assert!((electron + account["unabsorbed_w"].as_f64().unwrap() - 1000.).abs() < 1e-10);
    assert!(account["deposition_shape"][0].as_f64().unwrap() > 0.);
    let load = |dir: &Path, name: &str| -> Value {
        serde_json::from_slice(&fs::read(dir.join(format!("{name}.fyo.jsonld"))).unwrap()).unwrap()
    };
    let sources = load(&continuous, "core_sources");
    assert_eq!(sources["source"], load(&resumed, "core_sources")["source"]);
    let source = sources["source"].as_array().unwrap().iter()
        .find(|row| row["identifier"]["name"] == "ec_ray").unwrap();
    let last = source["profiles_1d"].as_array().unwrap().last().unwrap();
    let heating: Vec<f64> = serde_json::from_value(last["electrons"]["energy"].clone()).unwrap();
    let equilibrium = load(&continuous, "equilibrium");
    let final_equilibrium = equilibrium["time_slice"].as_array().unwrap().last().unwrap();
    let volumes: Vec<f64> = serde_json::from_value(final_equilibrium["profiles_1d"]["volume"].clone()).unwrap();
    let integral: f64 = heating.iter().zip(volumes.windows(2))
        .map(|(density, ends)| density * (ends[1] - ends[0])).sum();
    assert!((integral / electron - 1.).abs() < 1e-12);
    assert!(account["driven_a"].as_f64().unwrap().abs() > 1e-6);
    assert_eq!(last["j_parallel"], account["current_density"]);


}

#[test]
fn fast_pulse_cli_uses_independent_lh_and_icrh_current_shapes() {
    let mut input = plan();
    let launch = &mut input["inputs"][2]["bound_to"];
    launch["lh_heating"]["lh"]["current_shape"] = json!([1., 0., 0.]);
    launch["icrh_heating"]["rf"]["current_shape"] = json!([0., 0., 1.]);
    launch["icrh_heating"]["rf"]["current_a_per_absorbed_w"] = json!(0.01);
    let scratch = scratch_dir("rf-current-shape");
    let file = scratch.join("plan.jsonld");
    fs::write(&file, serde_json::to_vec(&input).unwrap()).unwrap();
    let continuous = scratch.join("continuous");
    run(&file, &continuous, None);
    let resume = scratch.join("resumed");
    run(&file, &resume, Some(&continuous.join("pulse-snapshot.previous.json")));
    let snapshot = continuous.join("pulse-snapshot.json");
    assert_eq!(fs::read(&snapshot).unwrap(), fs::read(resume.join("pulse-snapshot.json")).unwrap());
    let payload = snapshot_payload(&snapshot);
    let state = &payload["window"]["checkpoint"]["accepted"]["final_state"];
    let ids: Value = serde_json::from_slice(&fs::read(continuous.join("core_sources.fyo.jsonld")).unwrap()).unwrap();
    for (name, active, sign) in [("lh", 0, -1.), ("rf", 2, 1.)] {
        let account = state["source_accounts"].as_array().unwrap().iter()
            .find(|row| row["name"] == name).unwrap();
        assert!(account["driven_a"].as_f64().unwrap() * sign > 0.);
        let source = ids["source"].as_array().unwrap().iter()
            .find(|row| row["identifier"]["name"] == name).unwrap();
        let profile = source["profiles_1d"].as_array().unwrap().last().unwrap();
        assert_eq!(profile["j_parallel"], account["current_density"]);
        for (i, value) in profile["j_parallel"].as_array().unwrap().iter().enumerate() {
            let density = value.as_f64().unwrap();
            if i == active {
                assert!(density * sign > 0.);
            } else {
                assert_eq!(density, 0.);
            }
        }
        assert!(profile["electrons"]["energy"][1].as_f64().unwrap() > 0.);
    }
}

#[test]
fn fast_pulse_cli_gates_lh_spectrum_by_thermal_resonance() {
    let mut input = plan();
    let channels = &mut input["inputs"][1]["bound_to"]["channels"];
    channels["lh_miss"] = channels["lh"].clone();
    let bindings = &mut input["inputs"][2]["bound_to"]["lh_heating"];
    for (name, band) in [("lh", [2.5, 3.]), ("lh_miss", [1.05, 1.10])] {
        bindings[name] = json!({
            "absorbed_fraction":0.5,"electron_fraction":1.,"shape":[0.1,1.,0.5],
            "lh_spectrum":{"n_parallel":band,"resonance_multiple":3.,
                "width_psin":0.25,"current_figure_of_merit":-1e19}
        });
    }
    let scratch = scratch_dir("lh-spectrum");
    let file = scratch.join("plan.jsonld");
    fs::write(&file, serde_json::to_vec(&input).unwrap()).unwrap();
    let continuous = scratch.join("continuous");
    run(&file, &continuous, None);
    let resumed = scratch.join("resumed");
    run(&file, &resumed, Some(&continuous.join("pulse-snapshot.previous.json")));
    let final_snapshot = continuous.join("pulse-snapshot.json");
    assert_eq!(fs::read(&final_snapshot).unwrap(), fs::read(resumed.join("pulse-snapshot.json")).unwrap());
    let payload = snapshot_payload(&final_snapshot);
    let accounts = payload["window"]["checkpoint"]["accepted"]["final_state"]["source_accounts"]
        .as_array().unwrap();
    let source = |name| accounts.iter().find(|row| row["name"] == name).unwrap();
    let active = source("lh");
    let miss = source("lh_miss");
    assert_eq!(active["model"], "lh_spectrum");
    assert_eq!(active["injected_w"], 8e4);
    assert!((active["electron_w"].as_f64().unwrap() - 4e4).abs() < 1e-9);
    assert!(active["driven_a"].as_f64().unwrap() < 0.);
    assert_eq!(miss["electron_w"], 0.);
    assert_eq!(miss["driven_a"], 0.);
    assert_eq!(miss["unabsorbed_w"], 8e4);
}

#[test]
fn fast_pulse_cli_partitions_fundamental_icrh_minority_heating() {
    let mut input = plan();
    let channels = &mut input["inputs"][1]["bound_to"]["channels"];
    channels["icrh_miss"] = channels["rf"].clone();
    let bindings = &mut input["inputs"][2]["bound_to"]["icrh_heating"];
    for (name, frequency) in [("rf", 80e6), ("icrh_miss", 10e6)] {
        bindings[name] = json!({
            "absorbed_fraction":0.75,"electron_fraction":1.,"shape":[1.,0.5,0.1],
            "icrh_minority":{"frequency_hz":frequency,"minority_fraction_ne":0.04}
        });
    }
    let scratch = scratch_dir("icrh-minority");
    let file = scratch.join("plan.jsonld");
    fs::write(&file, serde_json::to_vec(&input).unwrap()).unwrap();
    let continuous = scratch.join("continuous");
    run(&file, &continuous, None);
    let resumed = scratch.join("resumed");
    run(&file, &resumed, Some(&continuous.join("pulse-snapshot.previous.json")));
    let snapshot = continuous.join("pulse-snapshot.json");
    assert_eq!(fs::read(&snapshot).unwrap(), fs::read(resumed.join("pulse-snapshot.json")).unwrap());
    let payload = snapshot_payload(&snapshot);
    let accounts = payload["window"]["checkpoint"]["accepted"]["final_state"]["source_accounts"]
        .as_array().unwrap();
    let source = |name| accounts.iter().find(|row| row["name"] == name).unwrap();
    let heated = source("rf");
    let missed = source("icrh_miss");
    assert_eq!(heated["model"], "icrh_minority");
    let electron = heated["electron_w"].as_f64().unwrap();
    let ion = heated["ion_w"].as_f64().unwrap();
    assert!(electron > 0. && ion > 0.);
    assert!(((electron + ion) / heated["injected_w"].as_f64().unwrap() - 0.75).abs() < 1e-14);
    assert_eq!(missed["electron_w"], 0.);
    assert_eq!(missed["ion_w"], 0.);
    assert_eq!(missed["unabsorbed_w"], missed["injected_w"]);
    assert!(heated["deposition_shape"][1].as_f64().unwrap() > 0.);
}

#[test]
fn fast_pulse_cli_resumes_delayed_nbi_after_switch_off() {
    check_delayed_nbi(plan(), 0., 0.);
    check_delayed_nbi(plan(), 20., 0.);
    let conventional_loss = check_delayed_nbi(plan(), 20., 45.);
    let compact_loss = check_delayed_nbi(compact_plan(), 20., 45.);
    assert!((compact_loss - conventional_loss).abs() > 0.1);
}

fn check_delayed_nbi(mut input: Value, radial_diffusivity: f64, edge_loss: f64) -> f64 {
    input["inputs"][3]["bound_to"]["maximum_steps"] = json!(100);
    input["inputs"][1]["bound_to"]["channels"]["nbi"] = json!({
        "kind":"nbi_energy_component", "actuator":"beam", "waveforms":{
            "power_w":{"interpolation":"linear","samples":[[0.,40000.],[0.005,0.],[0.01,0.]]},
            "energy_ev":{"interpolation":"linear","samples":[[0.,100000.],[0.005,200000.],[0.01,200000.]]}
        }
    });
    input["inputs"][2]["bound_to"]["nbi_heating"]["nbi"] = json!({
        "isotope":"D", "absorbed_fraction":0.75, "slowing_time_s":0.01, "radial_diffusivity_m2_s":radial_diffusivity, "edge_loss_speed_m_s":edge_loss, "shape":[0.2,1.,0.1]
    });
    let scratch = scratch_dir("delayed-nbi");
    let file = scratch.join("plan.jsonld");
    fs::write(&file, serde_json::to_vec(&input).unwrap()).unwrap();
    let continuous = scratch.join("continuous");
    run(&file, &continuous, None);
    let record = fs::read_to_string(continuous.join("record.jsonld")).unwrap();
    assert!(record.contains("retain fast ions and deposit heat as they thermalize"));
    let previous = continuous.join("pulse-snapshot.previous.json");
    let resumed = scratch.join("resumed");
    run(&file, &resumed, Some(&previous));
    let final_path = continuous.join("pulse-snapshot.json");
    assert_eq!(fs::read(&final_path).unwrap(), fs::read(resumed.join("pulse-snapshot.json")).unwrap());
    let payload = snapshot_payload(&final_path);
    let accepted = &payload["window"]["checkpoint"]["accepted"];
    if edge_loss > 0. {
        let steps = accepted["steps"].as_array().unwrap();
        assert!(steps.len() > 2);
        assert!(steps.iter().any(|step| step["rejected_trials"].as_u64().unwrap() > 0));
    }
    let state = &accepted["final_state"];
    let account = state["source_accounts"].as_array().unwrap().iter()
        .find(|row| row["name"] == "nbi").unwrap();
    assert_eq!(account["model"], "transient_ion");
    assert_eq!(account["injected_w"], 0.);
    assert!(account["electron_w"].as_f64().unwrap() > 0.);
    assert!(account["ion_w"].as_f64().unwrap() > 0.);
    let history = &state["beam_fast"]["nbi"];
    let energy = &state["source_energy_j"]["nbi"];
    let stock_j = history["retained"]["energy_j"].as_f64().unwrap();
    let deposited_j = energy["electron_j"].as_f64().unwrap() + energy["ion_j"].as_f64().unwrap();
    let lost_j = history["edge_lost"]["energy_j"].as_f64().unwrap_or(0.);
    let lost_particles = history["edge_lost"]["particles"].as_f64().unwrap_or(0.);
    assert!((stock_j + deposited_j + lost_j - 75.).abs() < 1e-11);
    let decay = (-0.5_f64).exp();
    let expected_stock_j = 600. * (1. - 1.5 * decay) * decay;
    if edge_loss == 0. {
        assert!((stock_j - expected_stock_j).abs() < 1e-11);
    } else {
        assert!(lost_j > 0. && lost_particles > 0. && stock_j < expected_stock_j);
    }

    assert!((deposited_j - history["released"]["energy_j"].as_f64().unwrap()).abs() < 1e-11);
    let absorbed_particles = 150. * (2. * 2.0_f64.ln() - 1.) / (1e5 * 1.602_176_634e-19);
    let retained = history["retained"]["particles"].as_f64().unwrap();
    let released = history["released"]["particles"].as_f64().unwrap();
    assert!(((retained + released + lost_particles) / absorbed_particles - 1.).abs() < 1e-12);
    // Independent composite Simpson integral of (1-x)/(1+x) exp(-1+x/2).
    let intervals = 4096;
    let weighted = (0..=intervals).map(|i| {
        let x = f64::from(i) / f64::from(intervals);
        let weight = if i == 0 || i == intervals { 1. } else if i % 2 == 0 { 2. } else { 4. };
        weight * (1. - x) / (1. + x) * (-1. + x / 2.).exp()
    }).sum::<f64>();
    let expected = 150. * weighted / (3. * f64::from(intervals) * 1e5 * 1.602_176_634e-19);
    if edge_loss == 0. {
        assert!((retained / expected - 1.).abs() < 1e-11);
    } else {
        assert!(retained < expected);
    }
    let shells = history["retained_shells"].as_array().unwrap();
    assert_eq!(shells.len(), 3);
    for (field, total) in [("particles", retained), ("energy_j", stock_j)] {
        let shell_total = shells.iter().map(|shell| shell[field].as_f64().unwrap()).sum::<f64>();
        assert!((shell_total / total - 1.).abs() < 1e-14);
    }
    let load = |name: &str| -> Value {
        serde_json::from_slice(&fs::read(continuous.join(format!("{name}.fyo.jsonld"))).unwrap()).unwrap()
    };
    for name in ["summary", "equilibrium", "core_profiles", "core_sources", "core_transport", "pf_active"] {
        let mut original = load(name);
        let mut restarted: Value = serde_json::from_slice(
            &fs::read(resumed.join(format!("{name}.fyo.jsonld"))).unwrap()
        ).unwrap();
        original.as_object_mut().unwrap().remove("@id");
        restarted.as_object_mut().unwrap().remove("@id");
        assert_eq!(original, restarted, "{name}");
    }
    let profiles = load("core_profiles");
    let equilibrium = load("equilibrium");
    assert_eq!(profiles["time"], equilibrium["time"]);
    assert!(profiles["profiles_1d"].as_array().unwrap().iter()
        .all(|slice| slice.get("fylite:nbi_fast_ions").is_none()));
    let entry = load("entry");
    let restart_entry: Value =
        serde_json::from_slice(&fs::read(resumed.join("entry.fyo.jsonld")).unwrap()).unwrap();
    let fast_ions = &entry["record"]["fylite:nbi_fast_ions"];
    assert_eq!(fast_ions, &restart_entry["record"]["fylite:nbi_fast_ions"]);
    let slices = fast_ions.as_array().unwrap();
    assert_eq!(slices.len(), profiles["time"].as_array().unwrap().len());
    let first = &slices[0]["channels"]["nbi"];
    assert_eq!(first["density_m3"], json!([0., 0., 0.]));
    for (time, slice) in profiles["time"].as_array().unwrap().iter().zip(slices) {
        assert_eq!(slice["time"], *time);
        let fraction = (time.as_f64().unwrap() / 0.005).min(1.);
        let budget = &slice["channels"]["nbi"];
        let accounted = |field: &str| {
            ["retained", "thermalized_cumulative", "edge_lost_cumulative"].iter()
                .map(|term| budget[*term][field].as_f64().unwrap()).sum::<f64>()
        };
        let energy = 150. * (fraction - 0.5 * fraction * fraction);
        let particles_scaled = 150. * (2. * fraction.ln_1p() - fraction);
        assert!((accounted("energy_j") - energy).abs() < 1e-11);
        assert!((accounted("particles") * (1e5 * 1.602_176_634e-19) - particles_scaled).abs() < 1e-11);
        assert!(budget["maximum_relative_defect_last_substep"].as_f64().unwrap() < 1e-12);
    }
    let published = &slices.last().unwrap()["channels"]["nbi"];
    assert_eq!(published["isotope"], "D");
    let equilibrium_slices = equilibrium["time_slice"].as_array().unwrap();
    let faces: Vec<f64> = serde_json::from_value(
        equilibrium_slices.last().unwrap()["profiles_1d"]["volume"].clone()
    ).unwrap();
    for (field, profile) in [("particles", "density_m3"), ("energy_j", "energy_density_j_m3")] {
        let density = published[profile].as_array().unwrap();
        assert_eq!(density.len(), shells.len());
        for ((shell, density), ends) in shells.iter().zip(density).zip(faces.windows(2)) {
            let amount = density.as_f64().unwrap() * (ends[1] - ends[0]);
            assert!((amount / shell[field].as_f64().unwrap() - 1.).abs() < 1e-14);
        }
    }
    let shape = account["deposition_shape"].as_array().unwrap();
    assert_eq!(shape.len(), 3);
    let outer_to_middle = shape[2].as_f64().unwrap() / shape[1].as_f64().unwrap();
    if radial_diffusivity == 0. {
        assert!((outer_to_middle - 0.1).abs() < 1e-14);
    } else {
        assert!(outer_to_middle > 0.2);
    }

    assert!(released > 0.);
    lost_j
}

#[test]
fn fast_pulse_cli_resumes_from_expanded_geometry_and_closes_pressure_work() {
    let mut input = plan();
    bind_shape_targets(&mut input);
    let radii = |initial: f64, final_radius: f64| {
        json!({
            "interpolation":"linear","samples":[[0.,initial],[0.01,final_radius]]
        })
    };
    let channels = &mut input["inputs"][1]["bound_to"]["channels"];
    channels["limiter"]["waveforms"]["r0_m"] = radii(3., 3.03);
    channels["limiter"]["waveforms"]["a_m"] = radii(1., 1.01);
    channels["axis_flux"]["waveforms"]["r_m"] = radii(3., 3.03);
    let launch = &mut input["inputs"][2]["bound_to"];
    launch["homothetic_shape_channel"] = json!("limiter");
    launch["shape_target_tolerances"]["r0_m"] = json!(1e-14);
    launch["shape_target_tolerances"]["a_m"] = json!(1e-14);

    let scratch = scratch_dir("expanded-restart");
    let file = scratch.join("plan.jsonld");
    fs::write(&file, serde_json::to_vec(&input).unwrap()).unwrap();
    let continuous = scratch.join("continuous");
    let resumed = scratch.join("resumed");
    run(&file, &continuous, None);
    let previous = continuous.join("pulse-snapshot.previous.json");
    let checkpoint = snapshot_payload(&previous);
    let initial = &checkpoint["window"]["checkpoint"]["accepted"]["final_state"];
    assert!(initial["geometry_scale"].as_f64().unwrap() > 1.);
    run(&file, &resumed, Some(&previous));
    let final_payload = |dir: &Path| snapshot_payload(&dir.join("pulse-snapshot.json"));
    let final_snapshot = final_payload(&continuous);
    assert_eq!(
        serde_json::to_vec(&final_snapshot).unwrap(),
        serde_json::to_vec(&final_payload(&resumed)).unwrap()
    );
    let accepted = &final_snapshot["window"]["checkpoint"]["accepted"];
    let state = &accepted["final_state"];
    let interval = &state["gas_delivery"];
    let start = interval["t_start_s"].as_f64().unwrap();
    let end = interval["t_end_s"].as_f64().unwrap();
    let dt = interval["dt_s"].as_f64().unwrap();
    assert_eq!(end, 0.01);
    let ratio = ((1. + start) / (1. + end)).powi(3);
    let relative_volume_rate = (1. - ratio) / dt;
    for (component, stock) in [3, 4].into_iter().enumerate() {
        let energy = state["stocks"][stock].as_f64().unwrap();
        let expected_work = -(2. / 3.) * energy * relative_volume_rate;
        let actual = state["compression_power_w"][component].as_f64().unwrap();
        assert!(actual < 0.);
        assert!((actual / expected_work - 1.).abs() < 1e-10);
    }
    assert!(
        accepted["ledger"]["max_equation_budget_ratio"]
            .as_f64()
            .unwrap()
            < 1.
    );
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn fast_pulse_cli_resumes_with_independent_miller_shape_targets() {
    let mut input = plan();
    bind_shape_targets(&mut input);
    let ramp = |initial: f64, end: f64| {
        json!({"interpolation":"linear", "samples":[[0.,initial],[0.01,end]]})
    };
    let channels = &mut input["inputs"][1]["bound_to"]["channels"];
    channels["axis_flux"]["waveforms"]["r_m"] = ramp(3., 3.03);
    let limiter = &mut channels["limiter"]["waveforms"];
    limiter["a_m"] = ramp(1., 1.);
    limiter["r0_m"] = ramp(3., 3.03);
    limiter["elongation"] = ramp(1.5, 1.52);
    limiter["delta_upper"] = ramp(0.3, 0.32);
    limiter["delta_lower"] = ramp(0.1, 0.09);
    input["inputs"][2]["bound_to"]["deforming_shape_channel"] = json!("limiter");

    let scratch = scratch_dir("deformed-restart");
    let file = scratch.join("plan.jsonld");
    fs::write(&file, serde_json::to_vec(&input).unwrap()).unwrap();
    let continuous = scratch.join("continuous");
    let resumed = scratch.join("resumed");
    run(&file, &continuous, None);
    let previous = continuous.join("pulse-snapshot.previous.json");
    let checkpoint = snapshot_payload(&previous);
    let accepted = |payload: &Value| payload["window"]["checkpoint"]["accepted"].clone();
    let earlier = accepted(&checkpoint);
    assert!(earlier["final_state"]["geometry_shape"]["r0_m"].as_f64().unwrap() > 3.);
    run(&file, &resumed, Some(&previous));
    let final_snapshot = snapshot_payload(&continuous.join("pulse-snapshot.json"));
    assert_eq!(
        serde_json::to_vec(&final_snapshot).unwrap(),
        serde_json::to_vec(&snapshot_payload(&resumed.join("pulse-snapshot.json"))).unwrap()
    );
    let final_accepted = accepted(&final_snapshot);
    let state = &final_accepted["final_state"];
    assert_eq!(
        state["geometry_shape"],
        json!({"r0_m":3.03, "a_m":1., "z0_m":0., "elongation":1.52,
            "delta_upper":0.32, "delta_lower":0.09})
    );
    assert!(state["compression_power_w"][0].as_f64().unwrap() < 0.);
    assert!(state["compression_power_w"][1].as_f64().unwrap() < 0.);
    assert!(final_accepted["ledger"]["max_equation_budget_ratio"].as_f64().unwrap() < 1.);
    let load = |dir: &Path, ids: &str| -> Value {
        let file = dir.join(format!("{ids}.fyo.jsonld"));
        let mut doc: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        doc.as_object_mut().unwrap().remove("@id");
        doc
    };
    for ids in [
        "summary", "equilibrium", "core_profiles", "core_sources", "core_transport", "pf_active",
    ] {
        assert_eq!(load(&continuous, ids), load(&resumed, ids), "{ids}");
    }
    for dir in [&continuous, &resumed] {
        let entry = load(dir, "entry");
        assert_eq!(entry["record"]["fylite:shape_control"], json!({"deformation":"limiter"}));
    }
    let equilibrium = load(&continuous, "equilibrium");
    let slices = equilibrium["time_slice"].as_array().unwrap();
    let initial = &slices[0]["profiles_1d"];
    let last = slices.last().unwrap();
    assert_eq!(last["time"], 0.01);
    let final_profiles = &last["profiles_1d"];
    assert_eq!(initial["rho_tor_norm"], final_profiles["rho_tor_norm"]);
    assert!(final_profiles["volume"][3].as_f64().unwrap() > initial["volume"][3].as_f64().unwrap());
    let extent = |axis: &str| {
        last["boundary"]["outline"][axis]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_f64().unwrap())
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)))
    };
    let ((r_min, r_max), (z_min, z_max)) = (extent("r"), extent("z"));
    for (actual, expected) in [(r_min, 2.03), (r_max, 4.03), (z_min, -1.52), (z_max, 1.52)] {
        assert!((actual - expected).abs() < 1e-14);
    }
    let outline = &last["boundary"]["outline"];
    let r = outline["r"].as_array().unwrap();
    let z = outline["z"].as_array().unwrap();
    for (height, triangularity) in [(z_max, 0.32), (z_min, 0.09)] {
        let index = z.iter().position(|point| point.as_f64() == Some(height)).unwrap();
        assert!((r[index].as_f64().unwrap() - (3.03 - triangularity)).abs() < 1e-14);
    }
    fs::remove_dir_all(scratch).unwrap();
}

fn configure_startup(launch: &mut serde_json::Map<String, Value>, ion_edge_ev: f64) {
    for key in [
        "initial_nuclei",
        "initial_psi_wb",
        "initial_q",
        "initial_te_ev",
        "initial_ti_ev",
        "icrh_heating",
        "lh_heating",
    ] {
        launch.remove(key);
    }
    launch.insert("edge_temperature_ev".into(), json!([1., ion_edge_ev]));
    launch.insert("edge_flux_rate_wb_s".into(), json!(-15.));
    launch.insert("termination_current_a".into(), json!(1000.));
    launch.insert(
        "burnthrough_startup".into(),
        json!({
            "r0": launch["shape"]["r0_m"], "a": launch["shape"]["a_m"],
            "kappa": launch["shape"]["elongation"], "b_tor": launch["reference_field_t"],
            "b_stray": 1e-4,
            "v_loop": 15., "p_prefill_pa": 1.5e-3, "p_ec_assist_w": 1.5e6,
            "impurity_species": "C", "impurity_fraction": 0., "li": 0.5,
            "t_end": 0.3, "dt": 1e-4
        }),
    );
}

fn check_startup_termination(
    case: &str,
    mut input: Value,
    ion_edge_ev: f64,
    terminal_beta: Option<f64>,
) {
    let scratch = scratch_dir(&format!("startup-{case}"));
    let schedule = &mut input["inputs"][1]["bound_to"];
    schedule["end_s"] = json!(0.6);
    schedule["channels"] = json!({
        "pellet": {"kind":"pellet", "actuator":"injector", "species":"D", "waveforms":{
            "particles_per_s":{"interpolation":"hold", "samples":[[0., 0.], [0.3, 2e18], [0.6, 0.]]},
            "speed_m_s":{"interpolation":"hold", "samples":[[0., 600.], [0.6, 600.]]}
        }}
    });
    let feeds = [("C", 1e18), ("Ne", 2e18)];
    if terminal_beta.is_some() {
        for (name, rate) in feeds {
            schedule["channels"][name] = json!({
                "kind":"impurity", "actuator":name, "species":name, "waveforms":{
                    "particles_per_s":{"interpolation":"hold", "samples":[[0.,0.],[0.3,rate],[0.6,0.]]}
                }
            });
        }
    }
    let launch = input["inputs"][2]["bound_to"].as_object_mut().unwrap();
    configure_startup(launch, ion_edge_ev);
    if let Some(limit) = terminal_beta {
        launch.insert(
            "impurity_feed".into(),
            json!({
                "C":{"residence_s":0.1, "shape":[0.1,0.5,1.]},
                "Ne":{"residence_s":0.2, "shape":[1.,0.5,0.1]}
            }),
        );
        launch.insert(
            "beta_transport_softening".into(),
            json!({
                "start_beta_n":0.01, "full_beta_n":0.05, "maximum_loss_multiplier":1.2,
                "termination_beta_n":limit
            }),
        );
    }
    launch.insert(
        "pellet_deposition".into(),
        json!({"pellet":{"retained_fraction":0.6,"speed_range_m_s":[400.,800.]}}),
    );
    if case == "compact" {
        let startup = launch["burnthrough_startup"].as_object_mut().unwrap();
        for key in ["r0", "a", "kappa", "b_tor"] {
            startup.remove(key);
        }
    }
    if case == "compact" {
        input["inputs"][0]["bound_to"]["fylite:pulse_limits"] = json!({
            "r0_m":{"minimum":1.8,"maximum":1.8},
            "a_m":{"minimum":0.8,"maximum":0.8},
            "elongation":{"minimum":1.7,"maximum":1.7},
        });
    }
    let deform = case == "conventional";
    if deform {
        let shape = input["inputs"][2]["bound_to"]["shape"].clone();
        let trajectory = |from: f64, to: f64| {
            json!({"interpolation":"linear", "samples":[[0.,from],[0.3,from],[0.6,to]]})
        };
        input["inputs"][1]["bound_to"]["channels"]["limiter"] = json!({
            "kind":"limiter_shape", "actuator":"shape",
            "waveforms":{
                "r0_m":trajectory(3., 3.03),
                "a_m":trajectory(1., 1.),
                "elongation":trajectory(1.5, 1.53),
                "delta_upper":trajectory(shape["delta_upper"].as_f64().unwrap(), 0.33)
            }
        });
        let launch = &mut input["inputs"][2]["bound_to"];
        launch["deforming_shape_channel"] = json!("limiter");
        launch["shape_target_tolerances"] = json!({"r0_m":0., "a_m":0., "psi_wb":0.});
    }
    input["inputs"][3]["bound_to"]["maximum_steps"] = json!(150);
    let file = scratch.join("plan.jsonld");
    fs::write(&file, serde_json::to_vec(&input).unwrap()).unwrap();
    if deform {
        let mut early_deformation = input.clone();
        early_deformation["inputs"][1]["bound_to"]["channels"]["limiter"]["waveforms"]["r0_m"]
            ["samples"] = json!([[0., 3.], [0.15, 3.01], [0.3, 3.], [0.6, 3.03]]);
        let mut limit_breach = input.clone();
        limit_breach["inputs"][0]["bound_to"]["fylite:pulse_limits"] = json!({
            "ip_a":{"minimum":1e9, "start_s":0.150001, "end_s":0.150002}
        });
        let mut geometry_breach = input.clone();
        geometry_breach["inputs"][0]["bound_to"]["fylite:pulse_limits"] = json!({
            "elongation":{"maximum":1.49,"start_s":0.150001,"end_s":0.150002}
        });
        for (label, plan, expected) in [
            ("startup-geometry-limit", geometry_breach, "AboveMaximum"),
            ("early-deformation", early_deformation, "inputs/pulse_schedule/channels/limiter/waveforms/r0_m"),
            ("startup-limit", limit_breach, "DeviceLimits"),
        ] {
            let bad_plan = scratch.join(format!("{label}.jsonld"));
            fs::write(&bad_plan, serde_json::to_vec(&plan).unwrap()).unwrap();
            let rejected = scratch.join(label);
            let output = Command::new(env!("CARGO_BIN_EXE_fy"))
                .arg("run")
                .arg(&bad_plan)
                .arg("--record")
                .arg(&rejected)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1));
            let receipt = fs::read_to_string(rejected.join("record.jsonld")).unwrap();
            assert!(receipt.contains(expected), "{receipt}");
            if label == "startup-limit" {
                assert!(receipt.contains("ip_a"));
                assert!(receipt.contains("0.150001"));
            } else if label == "startup-geometry-limit" {
                assert!(receipt.contains("elongation"));
                assert!(receipt.contains("0.150001"));
            }
            assert!(!rejected.join("pulse-snapshot.json").exists());
        }
    }
    let continuous = scratch.join("continuous");
    run(&file, &continuous, None);
    let resumed = scratch.join("resumed");
    let previous = continuous.join("pulse-snapshot.previous.json");
    let previous_payload = snapshot_payload(&previous);
    let previous_checkpoint = &previous_payload["window"]["checkpoint"];
    assert!(previous_checkpoint["time_s"].as_f64().unwrap() > 0.3);
    assert!(previous_checkpoint["accepted"]["events"]
        .as_array()
        .unwrap()
        .is_empty());
    run(&file, &resumed, Some(&previous));
    let payload = |dir: &Path| snapshot_payload(&dir.join("pulse-snapshot.json"));
    let state = payload(&continuous);
    assert_eq!(
        serde_json::to_vec(&state).unwrap(),
        serde_json::to_vec(&payload(&resumed)).unwrap()
    );
    let replayed = scratch.join("terminal-replay");
    let terminal_snapshot = continuous.join("pulse-snapshot.json");
    run(&file, &replayed, Some(&terminal_snapshot));
    assert_eq!(payload(&replayed), state);
    let original_backup = fs::read(&previous).unwrap();
    run(&file, &continuous, Some(&terminal_snapshot));
    assert_eq!(payload(&continuous), state);
    assert_eq!(fs::read(&previous).unwrap(), original_backup);
    let checkpoint = &state["window"]["checkpoint"];
    let end_s = checkpoint["time_s"].as_f64().unwrap();
    assert!(end_s > 0.3 && end_s < 0.6);
    assert!(end_s > previous_checkpoint["time_s"].as_f64().unwrap());
    let event = &checkpoint["accepted"]["events"][0];
    assert_eq!(
        event["event_name"],
        if terminal_beta.is_some() {
            "thermal beta_N threshold reached"
        } else {
            "plasma current threshold reached"
        }
    );
    assert!(event["bracket_width_s"].as_f64().unwrap() <= 1e-9);
    let ledger = &checkpoint["accepted"]["ledger"];
    assert!(ledger["max_inventory_conservation_rel"].as_f64().unwrap() < 1e-12);
    assert!(ledger["max_equation_budget_ratio"].as_f64().unwrap() < 1.);
    let accepted = &checkpoint["accepted"];
    let mut previous_end = 0.3;
    let mut maximum_flux: f64 = 0.;
    for step in accepted["steps"].as_array().unwrap() {
        assert_eq!(step["t_start_s"], previous_end);
        previous_end = step["t_end_s"].as_f64().unwrap();
        let budget = &step["budget"];
        let inventory = budget["inventory_conservation_rel"].as_f64().unwrap();
        let equation_ratio = budget["max_equation_budget_ratio"].as_f64().unwrap();
        let flux = budget["flux_conservation_rel"].as_f64().unwrap();
        assert!((0. ..1e-12).contains(&flux));
        maximum_flux = maximum_flux.max(flux);
        assert!((0. ..1e-12).contains(&inventory));
        assert!((0. ..1.).contains(&equation_ratio));
    }
    assert_eq!(previous_end, end_s);
    assert_eq!(ledger["max_flux_conservation_rel"], maximum_flux);
    let final_state = &accepted["final_state"];
    for defect in ["inventory_defect", "flux_defect"] {
        assert!((0. ..1e-12).contains(&final_state[defect].as_f64().unwrap()));
    }
    if deform {
        let expected_radius = 3. + (end_s - 0.3) * 0.1;
        let accepted_radius = final_state["geometry_shape"]["r0_m"].as_f64().unwrap();
        assert!((accepted_radius - expected_radius).abs() < 1e-14);
    }
    let startup = &final_state["startup_trace"];
    assert_eq!(startup["t"][0], 0.);
    assert_eq!(
        startup["t"].as_array().unwrap().last().unwrap(),
        &json!(0.3)
    );
    for dir in [&continuous, &resumed] {
        let record = fs::read_to_string(dir.join("record.jsonld")).unwrap();
        assert!(record.contains("fylite:pulse_history"));
        let entry: Value =
            serde_json::from_slice(&fs::read(dir.join("entry.fyo.jsonld")).unwrap()).unwrap();
        assert_eq!(
            entry["record"]["fylite:pulse_events"],
            checkpoint["accepted"]["events"]
        );
        assert_eq!(entry["record"]["fylite:pulse_budget"], *ledger);
        assert_eq!(
            entry["record"]["fylite:pulse_completion"],
            json!({"reason":"terminal_event","scheduled_end_s":0.6,
                "accepted_end_s":end_s,"event_name":event["event_name"]})
        );
        if case == "compact" {
            assert_eq!(
                entry["record"]["fylite:burnthrough_inherited_geometry"],
                json!({"r0":1.8,"a":0.8,"kappa":1.7,"b_tor":4.})
            );
        }
        let flux = &entry["record"]["fylite:boundary_flux"];
        assert_eq!(flux["fast_start_s"], 0.3);
        assert_eq!(flux["fast_end_s"], end_s);
        assert_eq!(flux["burnthrough_flux_consumed_wb"], startup["flux_consumed_wb"]);
        assert!((flux["edge_psi_change_wb"].as_f64().unwrap() + 15. * (end_s - 0.3)).abs() < 1e-12);
        let history = &entry["record"]["fylite:pulse_history"]["time_s"];
        assert_eq!(history[0], 0.);
        assert_eq!(history.as_array().unwrap().last().unwrap(), &json!(end_s));
        let pellet = &entry["record"]["fylite:pellet_accounts"]["pellet"];
        assert_eq!(pellet["isotope"], "D");
        let requested = pellet["requested_particles"].as_f64().unwrap();
        let retained = pellet["retained_particles"].as_f64().unwrap();
        assert!((requested / (2e18 * (end_s - 0.3)) - 1.).abs() < 1e-14);
        assert!((retained / (0.6 * requested) - 1.).abs() < 1e-14);
        assert!(requested < 2e18 * (0.6 - 0.3));
        let summary: Value =
            serde_json::from_slice(&fs::read(dir.join("summary.fyo.jsonld")).unwrap()).unwrap();
        let ip = &summary["global_quantities"]["ip"]["value"];
        let full_history = &entry["record"]["fylite:pulse_history"];
        assert_eq!(summary["time"], full_history["time_s"]);
        assert_eq!(*ip, full_history["ip_a"]);
        assert_eq!(summary["global_quantities"]["energy_thermal"]["value"], full_history["energy_thermal_j"]);
        let handoff = history.as_array().unwrap().iter().position(|t| *t == json!(0.3)).unwrap();
        assert_eq!(handoff + 1, startup["t"].as_array().unwrap().len());
        assert!(ip[handoff].as_f64().unwrap() > 7e5);
        for ids in ["equilibrium", "core_profiles", "core_sources", "core_transport", "pf_active"] {
            let document: Value = serde_json::from_slice(
                &fs::read(dir.join(format!("{ids}.fyo.jsonld"))).unwrap()
            ).unwrap();
            assert_eq!(document["time"], summary["time"], "{ids}");
            if ids == "equilibrium" {
                assert_eq!(document["time_slice"][0],
                    json!({"time": 0., "global_quantities": {"ip": ip[0]}}));
                assert_eq!(document["time_slice"][handoff]["time"], 0.3);
                assert!(document["time_slice"][handoff]["profiles_1d"]["psi"].is_array());
            }
            if ids == "core_profiles" {
                assert_eq!(document["profiles_1d"][0], json!({"time": 0.}));
                assert!(document["profiles_1d"][handoff]["electrons"].is_object());
            }
        }
        let terminal_ip = ip.as_array().unwrap().last().unwrap().as_f64().unwrap();
        if let Some(limit) = terminal_beta {
            let impurities = &entry["record"]["fylite:impurity_inventory"];
            for (name, rate) in feeds {
                let row = &impurities[name];
                let stock: f64 = row["particles"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|n| n.as_f64().unwrap())
                    .sum();
                let injected = row["injected"].as_f64().unwrap();
                let exhausted = row["exhausted"].as_f64().unwrap();
                let cell_defect = row["maximum_relative_defect"].as_f64().unwrap();
                let pulse_defect = ledger["max_inventory_conservation_rel"].as_f64().unwrap();
                assert!((0. ..1e-12).contains(&cell_defect));
                assert!(pulse_defect >= cell_defect);
                assert!((injected / (rate * (end_s - 0.3)) - 1.).abs() < 1e-14);
                assert!(((stock + exhausted) / injected - 1.).abs() < 1e-12);
            }
            let beta = entry["record"]["fylite:pulse_summary_extensions"]["fylite:beta_n_thermal"]["value"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .as_f64()
                .unwrap();
            assert!((limit..=limit + 1e-6).contains(&beta));
            assert!(terminal_ip > 1000.);
        } else {
            assert!((999. ..=1000.).contains(&terminal_ip));
        }
    }
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn fast_pulse_cli_resumes_burnthrough_to_low_current_termination() {
    check_startup_termination("conventional", plan(), 1e-5, None);
    // The compact startup endpoint has a smaller ion energy than the
    // conventional fixture. Set an admissible edge temperature for its handoff.
    check_startup_termination("compact", compact_plan(), 1e-6, None);
}

#[test]
fn fast_pulse_cli_resumes_to_terminal_beta_limit() {
    check_startup_termination("terminal-beta", plan(), 1e-5, Some(0.1));
}

#[test]
fn fast_pulse_cli_completes_both_confinement_transitions() {
    let scratch = scratch_dir("lh-dwell");
    let fixture = include_str!("fixtures/fast_pulse/lh_dwell.jsonld");
    let mut input: Value = serde_json::from_str(fixture).unwrap();
    let launch = &mut input["inputs"][2]["bound_to"];
    let mut waveforms = serde_json::Map::new();
    for (name, change) in [
        ("r0_m", 0.004),
        ("a_m", 0.003),
        ("elongation", 0.006),
        ("delta_upper", 0.004),
    ] {
        let initial = launch["shape"][name].as_f64().unwrap();
        let final_shape = initial + change;
        waveforms.insert(name.into(), json!({"interpolation":"linear",
            "samples":[[0.,initial],[0.3,initial],[0.9,final_shape],[3.,final_shape]]
        }));
    }
    launch["termination_current_a"] = json!(1.);
    launch["deforming_shape_channel"] = json!("shape");
    launch["shape_target_tolerances"] = json!({"r0_m":0., "a_m":0., "psi_wb":0.});
    input["inputs"][1]["bound_to"]["channels"]["shape"] =
        json!({"kind":"limiter_shape","actuator":"shape","waveforms":waveforms});
    input["inputs"][3]["bound_to"]["minimum_dt_s"] = json!(1e-8);
    input["inputs"][3]["bound_to"]["event_tolerance_s"] = json!(1e-11);
    let plan = scratch.join("plan.jsonld");
    fs::write(&plan, serde_json::to_vec(&input).unwrap()).unwrap();
    let record = scratch.join("run");
    run(&plan, &record, None);
    let final_snapshot = record.join("pulse-snapshot.json");
    let previous = record.join("pulse-snapshot.previous.json");
    let resumed = scratch.join("resumed");
    run(&plan, &resumed, Some(&previous));
    assert_eq!(
        fs::read(&final_snapshot).unwrap(),
        fs::read(resumed.join("pulse-snapshot.json")).unwrap()
    );
    let summary: Value =
        serde_json::from_slice(&fs::read(resumed.join("summary.fyo.jsonld")).unwrap()).unwrap();
    let terminal_ip = summary["global_quantities"]["ip"]["value"].as_array().unwrap()
        .last().unwrap().as_f64().unwrap();
    assert!((0.9998..=1.).contains(&terminal_ip));
    let payload = snapshot_payload(&final_snapshot);
    let end = &payload["window"]["checkpoint"];
    let accepted = &end["accepted"];
    let events = accepted["events"].as_array().unwrap();
    assert_eq!(events.len(), 3);
    assert!(events.iter().all(|event| {
        (0. ..=1e-11).contains(&event["bracket_width_s"].as_f64().unwrap())
    }));
    assert_eq!(events[0]["event_name"], "L to H confinement transition");
    assert_eq!(events[1]["event_name"], "H to L confinement transition");
    assert_eq!(events[2]["event_name"], "plasma current threshold reached");
    let enter = events[0]["after_time_s"].as_f64().unwrap();
    let leave = events[1]["after_time_s"].as_f64().unwrap();
    assert!(leave - enter >= 0.05);
    assert!((0.3..0.9).contains(&enter) && (0.3..0.9).contains(&leave));
    let slices = payload["window"]["output_slices"].as_array().unwrap();
    let initial = &slices[0]["equilibrium"]["profiles_1d"];
    let entry: Value =
        serde_json::from_slice(&fs::read(record.join("entry.fyo.jsonld")).unwrap()).unwrap();
    let rows = entry["record"]["fylite:pulse_transport_diagnostics"][0]["profiles_1d"]
        .as_array().unwrap();
    let resumed_entry: Value =
        serde_json::from_slice(&fs::read(resumed.join("entry.fyo.jsonld")).unwrap()).unwrap();
    let extensions = &entry["record"]["fylite:pulse_summary_extensions"];
    let series = |key: &str| {
        assert_eq!(
            extensions[key],
            resumed_entry["record"]["fylite:pulse_summary_extensions"][key],
        );
        assert_eq!(extensions[key]["fylite:time_sample"], "last_substep");
        let values = extensions[key]["value"].as_array().unwrap();
        assert_eq!(values.len(), rows.len());
        values
    };
    let threshold = series("fylite:confinement_switch_threshold_w");
    let test_power = series("fylite:confinement_switch_test_w");
    let retention = series("fylite:confinement_switch_retention_w");
    for (index, row) in rows.iter().enumerate() {
        if row["time"] == enter {
            assert!(test_power[index].as_f64().unwrap() >= threshold[index].as_f64().unwrap());
        } else if row["time"] == leave {
            assert!(test_power[index].as_f64().unwrap() < threshold[index].as_f64().unwrap());
            assert!(retention[index].as_f64().unwrap() < threshold[index].as_f64().unwrap());
        } else {
            assert!(threshold[index].is_null() && test_power[index].is_null() && retention[index].is_null());
        }
    }
    let confinement_time = |index: usize| {
        let row = &rows[index]["fylite:thermal_confinement_time"];
        assert_eq!(row["fylite:time_sample"], "last_substep");
        [row["electron"].as_f64().unwrap(), row["ion"].as_f64().unwrap()]
    };
    for (time, before, after) in [(enter, [2., 3.], [3., 4.5]), (leave, [3., 4.5], [2., 3.])] {
        let index = slices.iter().position(|slice| slice["time_s"] == time).unwrap();
        let published_index = rows.iter().position(|row| row["time"] == time).unwrap();
        assert_eq!(confinement_time(published_index), before);
        assert_eq!(confinement_time(published_index + 1), after);
        let metrics = &slices[index]["equilibrium"]["profiles_1d"];
        assert_eq!(metrics["rho_tor_norm"], initial["rho_tor_norm"]);
        assert!(metrics["volume"][3].as_f64().unwrap() > initial["volume"][3].as_f64().unwrap());
    }
    assert_eq!(accepted["final_state"]["last_confinement_switch_s"], leave);
    let terminal_time = end["time_s"].as_f64().unwrap();
    assert!((0.7..3.).contains(&terminal_time));
    for (name, power, energy_ev) in [("full", 1e4, 8e4), ("half", 5e3, 4e4)] {
        let expected_j = power * (0.7 - 0.3) + 0.5 * power * (terminal_time - 0.7);
        let expected_particles = expected_j / (energy_ev * 1.602_176_634e-19);
        let energy = &entry["record"]["fylite:hcd_energy"][name];
        let booked_j = energy["injected_j"].as_f64().unwrap();
        assert!((booked_j / expected_j - 1.).abs() < 1e-13);
        let accounted_j: f64 = ["unabsorbed_j", "electron_j", "ion_j"]
            .iter().map(|key| energy[*key].as_f64().unwrap()).sum();
        assert!((accounted_j / booked_j - 1.).abs() < 1e-13);
        let particles = &entry["record"]["fylite:nbi_particles"][name];
        assert!((particles["incident_particles"].as_f64().unwrap() / expected_particles - 1.).abs() < 1e-13);
        assert!((particles["thermalized_particles"].as_f64().unwrap() / expected_particles - 0.75).abs() < 1e-13);
    }
    let mut inconsistent = payload.clone();
    inconsistent["window"]["checkpoint"]["accepted"]["final_state"]["last_confinement_switch_s"] =
        json!(enter);
    let payload = inconsistent.to_string();
    let envelope = json!({
        "sha256": fy_kernel::checksum::sha256_hex(payload.as_bytes()),
        "payload": payload
    });
    let forged = scratch.join("inconsistent.json");
    fs::write(&forged, serde_json::to_vec(&envelope).unwrap()).unwrap();
    let rejected = scratch.join("rejected");
    let output = Command::new(env!("CARGO_BIN_EXE_fy"))
        .arg("run")
        .arg(&plan)
        .arg("--record")
        .arg(&rejected)
        .arg("--resume")
        .arg(&forged)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let receipt = fs::read_to_string(rejected.join("record.jsonld")).unwrap();
    assert!(receipt.contains("snapshot confinement switch clock differs from event history"));
    assert!(!rejected.join("pulse-snapshot.json").exists());
    assert_eq!(events[2]["after_time_s"], end["time_s"]);
    assert!(accepted["ledger"]["max_equation_budget_ratio"].as_f64().unwrap() < 1.);
    for key in ["max_inventory_conservation_rel", "max_flux_conservation_rel"] {
        assert!((0. ..1e-12).contains(&accepted["ledger"][key].as_f64().unwrap()));
    }
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn fast_pulse_cli_limits_gas_delivery_by_greenwald_fraction() {
    let scratch = scratch_dir("greenwald-taper");
    let mut input = plan();
    let file = scratch.join("plan.jsonld");
    fs::write(&file, serde_json::to_vec(&input).unwrap()).unwrap();
    let baseline = scratch.join("baseline");
    run(&file, &baseline, None);
    let summary: Value =
        serde_json::from_slice(&fs::read(baseline.join("summary.fyo.jsonld")).unwrap()).unwrap();
    let initial_fraction = summary["global_quantities"]["greenwald_fraction"]["value"][0]
        .as_f64().unwrap();
    assert!(initial_fraction > 0.);
    input["inputs"][2]["bound_to"]["greenwald_fuel_taper"] =
        json!({"start_fraction":0., "stop_fraction":2. * initial_fraction});
    fs::write(&file, serde_json::to_vec(&input).unwrap()).unwrap();

    let continuous = scratch.join("continuous");
    run(&file, &continuous, None);
    let previous = continuous.join("pulse-snapshot.previous.json");
    let resumed = scratch.join("resumed");
    run(&file, &resumed, Some(&previous));
    let snapshot = continuous.join("pulse-snapshot.json");
    assert_eq!(
        fs::read(&snapshot).unwrap(),
        fs::read(resumed.join("pulse-snapshot.json")).unwrap()
    );
    let payload = snapshot_payload(&snapshot);
    let accepted = &payload["window"]["checkpoint"]["accepted"];
    let gas = &accepted["final_state"]["gas_inventory"];
    let requested = gas["requested"][0].as_f64().unwrap();
    let delivered = gas["delivered"][0].as_f64().unwrap();
    assert!((requested / 1e17 - 1.).abs() < 1e-14);
    assert!((0. ..requested).contains(&delivered) && delivered > 0.);
    assert!(accepted["ledger"]["max_inventory_conservation_rel"].as_f64().unwrap() < 1e-12);
    let baseline = snapshot_payload(&baseline.join("pulse-snapshot.json"));
    let nuclei = |payload: &Value| {
        payload["window"]["checkpoint"]["accepted"]["final_state"]["stocks"][0]
            .as_f64().unwrap()
    };
    assert!(nuclei(&payload) < nuclei(&baseline));
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn fast_pulse_cli_resumes_to_one_ampere() {
    check_low_current("conventional", plan(), 1e-5, 1., 1e-8, 1e-9);
    check_low_current("compact", compact_plan(), 1e-6, 1., 1e-8, 1e-9);
}

fn load_external_device_card(slug: &str) -> Option<String> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let roots: Vec<std::path::PathBuf> = match std::env::var("FY_FACTS_PATH") {
        Ok(v) if !v.trim().is_empty() => std::env::split_paths(&v).collect(),
        _ => vec![
            manifest_dir.join("../../fyFACTS/sources"),
            manifest_dir.join("../../fyKernel/facts"),
        ],
    };
    for root in roots {
        for candidate in [
            root.join("device").join(slug).join("device.jsonld"),
            root.join(slug).join("device.jsonld"),
        ] {
            if candidate.is_file() {
                return Some(fs::read_to_string(&candidate).unwrap_or_else(|e| {
                    panic!("failed to read {}: {e}", candidate.display())
                }));
            }
        }
    }
    None
}

#[test]
fn fast_pulse_cli_resumes_device_card_geometry_to_ten_milliamperes() {
    // Geometry and field magnitude come from the external fyKernel/facts cards when present.
    // The startup and edge temperatures are synthetic, including the cold SPARC and MAST-U edges.
    for (name, slug, minor_radius, ion_edge_ev) in [
        ("jt60sa", "jt60sa-5p5ma", 1.18, 1e-5),
        ("sparc", "sparc-12t", 0.57, 2.08e-6),
        ("mast-u", "mast-u-st", 0.65, 3.81e-7),
    ] {
        let Some(device_json) = load_external_device_card(slug) else {
            eprintln!("skipping {name} ({slug}): external device card not found");
            continue;
        };
        let device: Value = serde_json::from_str(&device_json).unwrap();
        let major_radius = device["tf"]["r0"].as_f64().unwrap();
        let vacuum_field_times_radius = device["tf"]["b_field_phi_vacuum_r"]["data"][0]
            .as_f64().unwrap();
        let mut input = plan();
        input["inputs"][0]["bound_to"] = device;
        let launch = &mut input["inputs"][2]["bound_to"];
        launch["shape"]["r0_m"] = json!(major_radius);
        launch["shape"]["a_m"] = json!(minor_radius);
        launch["reference_field_t"] = json!(vacuum_field_times_radius.abs() / major_radius);
        launch["face_widths_m"] = json!([0., 0.3 * minor_radius, 0.7 * minor_radius, minor_radius]);
        launch["profile_widths_m"] = json!([0., 0.5 * minor_radius, minor_radius]);
        check_low_current(name, input, ion_edge_ev, 0.01, 1e-12, 1e-13);
    }
}

fn check_low_current(
    case: &str,
    mut input: Value,
    ion_edge_ev: f64,
    termination_current_a: f64,
    minimum_dt_s: f64,
    event_tolerance_s: f64,
) {
    let scratch = scratch_dir(&format!("low-current-{case}"));
    input["inputs"][1]["bound_to"] = json!({"start_s":0., "end_s":0.6, "channels":{}});
    let launch = input["inputs"][2]["bound_to"].as_object_mut().unwrap();
    configure_startup(launch, ion_edge_ev);
    launch.insert("termination_current_a".into(), json!(termination_current_a));
    input["inputs"][3]["bound_to"]["minimum_dt_s"] = json!(minimum_dt_s);
    input["inputs"][3]["bound_to"]["maximum_steps"] = json!(500);
    input["inputs"][3]["bound_to"]["event_tolerance_s"] = json!(event_tolerance_s);
    let file = scratch.join("plan.jsonld");
    fs::write(&file, serde_json::to_vec(&input).unwrap()).unwrap();

    let continuous = scratch.join("continuous");
    run(&file, &continuous, None);
    let snapshot = continuous.join("pulse-snapshot.json");
    let previous = continuous.join("pulse-snapshot.previous.json");
    let resumed = scratch.join("resumed");
    run(&file, &resumed, Some(&previous));
    assert_eq!(
        fs::read(&snapshot).unwrap(),
        fs::read(resumed.join("pulse-snapshot.json")).unwrap()
    );
    let payload = snapshot_payload(&snapshot);
    let accepted = &payload["window"]["checkpoint"]["accepted"];
    let events = accepted["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["event_name"], "plasma current threshold reached");
    assert!(events[0]["bracket_width_s"].as_f64().unwrap() <= event_tolerance_s);
    let ledger = &accepted["ledger"];
    for residual in ["max_flux_conservation_rel", "max_inventory_conservation_rel"] {
        assert!((0. ..1e-12).contains(&ledger[residual].as_f64().unwrap()));
    }
    let entry: Value =
        serde_json::from_slice(&fs::read(resumed.join("entry.fyo.jsonld")).unwrap()).unwrap();
    let control = &entry["record"]["fylite:pulse_time_control"];
    let steps = accepted["steps"].as_array().unwrap();
    assert_eq!(accepted["final_state"]["startup_trace"]["t"][0], 0.);
    let startup = &accepted["final_state"]["startup"];
    assert!((0. ..1e-12).contains(&startup["energy_closure_relative"].as_f64().unwrap()));
    assert!((0. ..1e-12).contains(&startup["handoff_defect_relative"].as_f64().unwrap()));
    let mut previous_end = startup["handoff_time_s"].as_f64().unwrap();
    for step in steps {
        assert_eq!(step["t_start_s"], previous_end, "{case}");
        previous_end = step["t_end_s"].as_f64().unwrap();
    }
    assert_eq!(accepted["final_state"]["time_s"], previous_end);
    for (field, aggregate, threshold) in [
        ("inventory_conservation_rel", "max_inventory_conservation_rel", 1e-12),
        ("flux_conservation_rel", "max_flux_conservation_rel", 1e-12),
        ("max_equation_budget_ratio", "max_equation_budget_ratio", 1.),
    ] {
        let maximum = steps.iter().map(|step| {
            let value = step["budget"][field].as_f64().unwrap();
            assert!((0. ..threshold).contains(&value), "{case}: {field}={value}");
            value
        }).fold(0., f64::max);
        assert_eq!(ledger[aggregate], maximum);
    }
    assert_eq!(entry["record"]["fylite:pulse_budget"], *ledger);
    let range = steps.iter().map(|step| step["dt_s"].as_f64().unwrap()).fold(
        [f64::INFINITY, 0.],
        |[min, max], dt| [min.min(dt), max.max(dt)],
    );
    assert_eq!(
        *control,
        json!({"minimum_dt_s":minimum_dt_s,"maximum_dt_s":0.005,"event_tolerance_s":event_tolerance_s,
            "accepted_dt_range_s":range})
    );
    let device = &input["inputs"][0]["bound_to"];
    let device_id = device["@id"].as_str().or_else(|| device["id"].as_str()).unwrap();
    let read_ids = |directory: &Path, ids: &str| -> Value {
        let path = directory.join(format!("{ids}.fyo.jsonld"));
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    };
    let summary = read_ids(&resumed, "summary");
    for ids in ["summary", "equilibrium", "core_profiles", "core_sources", "core_transport", "pf_active"] {
        let mut uninterrupted = read_ids(&continuous, ids);
        let mut restarted = read_ids(&resumed, ids);
        for document in [&mut uninterrupted, &mut restarted] {
            let fields = document.as_object_mut().unwrap();
            let id = fields.remove("@id").unwrap();
            assert!(id.as_str().unwrap().ends_with(&format!("/{ids}")));
            assert_eq!(fields["is_about"], json!({"@id": device_id}));
            assert_eq!(fields["time"], summary["time"]);
        }
        assert_eq!(uninterrupted, restarted, "{case}: {ids}");
    }
    let current = summary["global_quantities"]["ip"]["value"]
        .as_array().unwrap().last().unwrap().as_f64().unwrap();
    assert!((0.99 * termination_current_a..=termination_current_a).contains(&current));
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn fast_pulse_cli_resumes_to_radiation_limit() {
    let mut input = plan();
    input["inputs"][1]["bound_to"] = json!({"start_s":0., "end_s":0.6, "channels":{}});
    let launch = input["inputs"][2]["bound_to"].as_object_mut().unwrap();
    configure_startup(launch, 1e-5);
    launch.insert(
        "radiation_termination".into(),
        json!({"minimum_radiation_w":31., "radiation_fraction":0.00015}),
    );
    input["inputs"][3]["bound_to"]["maximum_steps"] = json!(150);

    let scratch = scratch_dir("radiation-limit");
    let file = scratch.join("plan.jsonld");
    fs::write(&file, serde_json::to_vec(&input).unwrap()).unwrap();
    let continuous = scratch.join("continuous");
    run(&file, &continuous, None);
    let previous = continuous.join("pulse-snapshot.previous.json");
    let final_snapshot = continuous.join("pulse-snapshot.json");
    let resumed = scratch.join("resumed");
    run(&file, &resumed, Some(&previous));
    assert_eq!(
        fs::read(&final_snapshot).unwrap(),
        fs::read(resumed.join("pulse-snapshot.json")).unwrap()
    );
    let payload = snapshot_payload(&final_snapshot);
    let accepted = &payload["window"]["checkpoint"]["accepted"];
    let events = accepted["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!(event["event_name"], "radiation collapse threshold reached");
    assert!(event["bracket_width_s"].as_f64().unwrap() <= 1e-9);
    assert!(accepted["ledger"]["max_equation_budget_ratio"].as_f64().unwrap() < 1.);
    let summary: Value =
        serde_json::from_slice(&fs::read(resumed.join("summary.fyo.jsonld")).unwrap()).unwrap();
    let final_value = |key: &str| {
        summary["global_quantities"][key]["value"]
            .as_array().unwrap().last().unwrap().as_f64().unwrap()
    };
    assert!(final_value("power_radiated") >= 31.);
    let entry: Value =
        serde_json::from_slice(&fs::read(resumed.join("entry.fyo.jsonld")).unwrap()).unwrap();
    let radiation = &entry["record"]["fylite:pulse_summary_extensions"]["fylite:f_radiation"]["value"];
    assert!(radiation.as_array().unwrap().last().unwrap().as_f64().unwrap() >= 0.00015);
    assert!(final_value("ip") > 1000.);
    for (case, minimum_radiation_w, radiation_fraction) in [
        ("power-gate", 1e9, 0.00015),
        ("fraction-gate", 31., 1e9),
    ] {
        input["inputs"][2]["bound_to"]["radiation_termination"] = json!({
            "minimum_radiation_w": minimum_radiation_w,
            "radiation_fraction": radiation_fraction,
        });
        fs::write(&file, serde_json::to_vec(&input).unwrap()).unwrap();
        let output = scratch.join(case);
        run(&file, &output, None);
        let snapshot = snapshot_payload(&output.join("pulse-snapshot.json"));
        let events = snapshot["window"]["checkpoint"]["accepted"]["events"].as_array().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["event_name"], "plasma current threshold reached", "{case}");
        assert!(events[0]["after_time_s"].as_f64().unwrap() > event["after_time_s"].as_f64().unwrap());
    }
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn fast_pulse_cli_rejects_invalid_actuators_and_named_device_limits() {
    let scratch = scratch_dir("refusals");
    let file = scratch.join("plan.jsonld");
    let reject = |name: &str, plan: &Value, expected: &str| {
        let record = scratch.join(name);
        fs::write(&file, serde_json::to_vec(plan).unwrap()).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_fy"))
            .arg("run")
            .arg(&file)
            .arg("--record")
            .arg(&record)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1));
        let receipt = fs::read_to_string(record.join("record.jsonld")).unwrap();
        assert!(receipt.contains(expected), "{receipt}");
        assert!(!record.join("pulse-snapshot.json").exists());
    };
    let mut anonymous_device = plan();
    anonymous_device["inputs"][0]["bound_to"] = json!({"id": " ", "name": "unidentified"});
    reject(
        "anonymous-device",
        &anonymous_device,
        "inputs/device requires a nonempty @id or id",
    );

    let mut malformed_rf = plan();
    malformed_rf["inputs"][2]["bound_to"]["lh_heating"]["lh"]["current_shape"] = json!([0., 0., 0.]);
    reject("lh-current-shape", &malformed_rf, "inputs/fast_launch/lh_heating/lh/current_shape");


    let mut unknown = plan();
    unknown["inputs"][1]["bound_to"]["channels"]["rf"]["waveforms"]["power_mw"] =
        json!({"interpolation":"hold", "samples":[[0., 0.], [0.01, 0.]]});
    reject(
        "unknown-wave",
        &unknown,
        "inputs/pulse_schedule/channels/rf/waveforms/power_mw",
    );

    let mut invalid_geometry = plan();
    bind_shape_targets(&mut invalid_geometry);
    let limiter = &mut invalid_geometry["inputs"][1]["bound_to"]["channels"]["limiter"]["waveforms"];
    limiter["r0_m"]["samples"] = json!([[0.,3.],[0.005,0.9],[0.01,3.]]);
    reject(
        "crossed-shape-radii",
        &invalid_geometry,
        "Miller major radius must exceed minor radius throughout the schedule",
    );
    let mut invalid_triangle = plan();
    bind_shape_targets(&mut invalid_triangle);
    invalid_triangle["inputs"][1]["bound_to"]["channels"]["limiter"]["waveforms"]["delta_upper"] =
        json!({"interpolation":"linear","samples":[[0.,0.3],[0.01,1.]]});
    reject(
        "invalid-triangularity",
        &invalid_triangle,
        "inputs/pulse_schedule/channels/limiter/waveforms/delta_upper/samples/1/1",
    );

    let mut duplicate_height = plan();
    bind_shape_targets(&mut duplicate_height);
    let channels = &mut duplicate_height["inputs"][1]["bound_to"]["channels"];
    channels["limiter"]["waveforms"]["z0_m"] =
        json!({"interpolation":"linear","samples":[[0.,0.],[0.01,0.01]]});
    channels["translation"] = channels["limiter"].clone();
    channels["translation"]["actuator"] = json!("vertical");
    let launch = &mut duplicate_height["inputs"][2]["bound_to"];
    launch["deforming_shape_channel"] = json!("limiter");
    launch["vertical_shape_channel"] = json!("translation");
    reject(
        "duplicate-height",
        &duplicate_height,
        "multiple channels prescribe the Miller axis height",
    );

    let mut uncalibrated_ec = compact_steered_plan();
    let binding = uncalibrated_ec["inputs"][2]["bound_to"]["ec_heating"]["ec"]
        .as_object_mut().unwrap();
    binding.remove("steering");
    reject(
        "missing-ec-calibration",
        &uncalibrated_ec,
        "EC launcher requires a steering calibration",
    );

    let mut outside_ec = compact_steered_plan();
    outside_ec["inputs"][1]["bound_to"]["channels"]["ec"]["waveforms"]["poloidal_angle_rad"]
        ["samples"][1][1] = json!(0.31);
    reject(
        "outside-ec-calibration",
        &outside_ec,
        "inputs/pulse_schedule/channels/ec/waveforms/poloidal_angle_rad",
    );

    let mut wrong_width = plan();
    wrong_width["inputs"][3]["bound_to"]["absolute_tolerance"] = json!([1e-12]);
    reject("integration-width", &wrong_width, "absolute_tolerance");

    let mut invalid_lh = plan();
    invalid_lh["inputs"][2]["bound_to"]["lh_transition"] = json!({
        "pedestal_position": 0.8, "pedestal_width": 0.1, "pedestal_fraction": 0.2,
        "heat_tau_high_s": [3., 4.], "limiter_multiplier": 1.,
        "hysteresis": 1.1, "threshold_offset_w": 0.
    });
    reject(
        "invalid-lh-policy",
        &invalid_lh,
        "invalid lh_transition policy",
    );
    let mut invalid_density = plan();
    invalid_density["inputs"][2]["bound_to"]["loc_soc"] = json!({"transition_density_m3": 0.});
    reject(
        "invalid-loc-soc-density",
        &invalid_density,
        "loc_soc transition_density_m3",
    );
    let mut unknown_impurity = plan();
    unknown_impurity["inputs"][2]["bound_to"]["initial_impurity_density_m3"] =
        json!({"Neon":[2e16,2e16,2e16]});
    reject(
        "unknown-impurity",
        &unknown_impurity,
        "invalid initial_impurity_density_m3",
    );
    let mut invalid_itb = plan();
    invalid_itb["inputs"][2]["bound_to"]["internal_transport_barrier"] = json!({
        "rho":0.5, "width_u":0.1, "maximum_fraction":0.05,
        "full_abs_shear":0.5, "off_abs_shear":0.1
    });
    reject(
        "invalid-itb",
        &invalid_itb,
        "invalid internal_transport_barrier policy",
    );
    let mut invalid_beta = plan();
    invalid_beta["inputs"][2]["bound_to"]["beta_transport_softening"] =
        json!({"start_beta_n":4., "full_beta_n":0.5, "maximum_loss_multiplier":2.});
    reject(
        "invalid-beta-softening",
        &invalid_beta,
        "invalid beta_transport_softening policy",
    );

    let mut over_limit = plan();
    over_limit["inputs"][0]["bound_to"]["fylite:pulse_limits"] = json!({"ip_a":{"maximum": 1.}});
    reject("device-limit", &over_limit, "ip_a");

    let mut geometry_limit = plan();
    bind_shape_targets(&mut geometry_limit);
    geometry_limit["inputs"][1]["bound_to"]["channels"]["limiter"]["waveforms"]["z0_m"] =
        json!({"interpolation":"linear","samples":[[0.,0.],[0.01,0.02]]});
    geometry_limit["inputs"][2]["bound_to"]["vertical_shape_channel"] = json!("limiter");
    geometry_limit["inputs"][0]["bound_to"]["fylite:pulse_limits"] =
        json!({"z0_m":{"maximum":0.009,"start_s":0.005}});
    reject("translated-axis-limit", &geometry_limit, "AboveMaximum");

    let mut flux_limit = plan();
    flux_limit["inputs"][0]["bound_to"]["fylite:pulse_limits"] =
        json!({"psi_edge_wb":{"maximum":1.0002,"start_s":0.005,"end_s":0.005}});
    reject("edge-flux-limit", &flux_limit, "AboveMaximum");

    let mut transport_limit = plan();
    transport_limit["inputs"][0]["bound_to"]["fylite:pulse_limits"] =
        json!({"p_e_confinement_loss_w":{"maximum":0.,"start_s":0.005,"end_s":0.005}});
    reject("electron-confinement-loss-limit", &transport_limit, "AboveMaximum");

    let mut late_limit = plan();
    late_limit["inputs"][0]["bound_to"]["fylite:pulse_limits"] =
        json!({"ip_a":{"maximum":1., "start_s":0.0075, "end_s":0.008}});
    fs::write(&file, serde_json::to_vec(&late_limit).unwrap()).unwrap();
    let record = scratch.join("late-device-limit");
    let snapshot = record.join("pulse-snapshot.json");
    let invoke = |resume: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_fy"));
        command.arg("run").arg(&file).arg("--record").arg(&record);
        if resume {
            command.arg("--resume").arg(&snapshot);
        } else {
            command.args(["--snapshot-every", "0.000000001"]);
        }
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        let receipt = fs::read_to_string(record.join("record.jsonld")).unwrap();
        assert!(receipt.contains("DeviceLimits") && receipt.contains("ip_a"), "{receipt}");
        assert!(receipt.contains("0.0075"), "{receipt}");
    };
    invoke(false);
    let current = fs::read(&snapshot).unwrap();
    let previous = record.join("pulse-snapshot.previous.json");
    let backup = fs::read(&previous).unwrap();
    assert_eq!(snapshot_payload(&snapshot)["window"]["checkpoint"]["time_s"], 0.005);
    invoke(true);
    assert_eq!(fs::read(&snapshot).unwrap(), current);
    assert_eq!(fs::read(&previous).unwrap(), backup);

    let mut shape_mismatch = plan();
    bind_shape_targets(&mut shape_mismatch);
    shape_mismatch["inputs"][1]["bound_to"]["channels"]["limiter"]["waveforms"]["a_m"]["samples"]
        [1][1] = json!(0.9);
    reject(
        "late-limiter-shape",
        &shape_mismatch,
        "inputs/pulse_schedule/channels/limiter/waveforms/a_m",
    );

    let mut flux_mismatch = plan();
    bind_shape_targets(&mut flux_mismatch);
    flux_mismatch["inputs"][1]["bound_to"]["channels"]["axis_flux"]["waveforms"]["psi_wb"]
        ["samples"][0][1] = json!(10.);
    reject(
        "axis-isoflux",
        &flux_mismatch,
        "inputs/pulse_schedule/channels/axis_flux/waveforms/psi_wb",
    );
    let mut conflicting_edge = plan();
    bind_shape_targets(&mut conflicting_edge);
    bind_edge_isoflux(&mut conflicting_edge);
    reject(
        "conflicting-flux-drive",
        &conflicting_edge,
        "edge isoflux and prescribed flux rate cannot both drive the boundary",
    );
    let mut interior_edge = plan();
    bind_shape_targets(&mut interior_edge);
    bind_edge_isoflux(&mut interior_edge);
    let channels = interior_edge["inputs"][1]["bound_to"]["channels"]
        .as_object_mut()
        .unwrap();
    channels.remove("edge");
    channels.get_mut("edge_target").unwrap()["waveforms"]["r_m"] =
        json!({"interpolation":"linear","samples":[[0.,4.],[0.01,3.9]]});
    reject(
        "interior-edge-flux-drive",
        &interior_edge,
        "edge isoflux drive must lie on the fixed-frame boundary at the substep clock",
    );

    let mut outside_calibration = compact_steered_plan();
    outside_calibration["inputs"][1]["bound_to"]["channels"]["ec"]["waveforms"]
        ["toroidal_angle_rad"]["samples"][1][1] = json!(0.21);
    reject(
        "unqualified-steering",
        &outside_calibration,
        "inputs/pulse_schedule/channels/ec/waveforms/toroidal_angle_rad",
    );

    let mut outside_speed = compact_steered_plan();
    outside_speed["inputs"][2]["bound_to"]["pellet_deposition"]["pellet"]["speed_range_m_s"] =
        json!([400., 500.]);
    reject(
        "unqualified-pellet",
        &outside_speed,
        "inputs/fast_launch/pellet_deposition/pellet",
    );
    fs::remove_dir_all(scratch).unwrap();
}

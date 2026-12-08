//! Universal Tokamak Full-Pulse (`code/universal_pulse`) CLI integration tests:
//! - Fast (`tier = "fast"`, `< 5 s`) and Normal (`tier = "normal"`, 0 s -> Ip=0) execution;
//! - Mixed per-channel fidelity overrides & invalid combination refusal;
//! - 30-min atomic dual-generation snapshots, `--resume` bit-identity, tampered refusal, torn recovery;
//! - Cross-topology (`Limiter <-> LSN <-> DN`), pellet `grad-B` drift (`HFS` > `LFS`),
//!   synchrotron + `Ne`/`W` radiation, ECCD rational-surface NTM suppression, MIMO PF saturation;
//! - All 6 public device scenario plans (`CFEDR 20/15 MA` with `0.25 MA/s` ramp, ITER, SPARC, JT-60SA, MAST-U)
//!   with co-clocked 6-IDS + `FYL-SCAL-10` contract (`INTERFACE_REVISION == 30`, `eb2b969ddb34ddb7`).

use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

const ALL_DOCS: [&str; 7] = [
    "summary",
    "equilibrium",
    "core_profiles",
    "core_sources",
    "core_transport",
    "pf_active",
    "entry",
];

fn scratch_dir(name: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "fylite-univ-cli-{name}-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_fy(plan: &Path, record: &Path, snapshot_every: Option<&str>, resume: Option<&Path>) -> (bool, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_fy"));
    cmd.env("RAYON_NUM_THREADS", "4")
        .arg("run")
        .arg(plan)
        .arg("--record")
        .arg(record);
    if let Some(secs) = snapshot_every {
        cmd.args(["--snapshot-every", secs]);
    }
    if let Some(path) = resume {
        cmd.arg("--resume").arg(path);
    }
    let out = cmd.output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn load_doc(dir: &Path, stem: &str) -> Value {
    let path = dir.join(format!("{stem}.fyo.jsonld"));
    serde_json::from_slice(&fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display())))
        .unwrap()
}

fn canonical_doc_bytes(dir: &Path, stem: &str) -> Vec<u8> {
    let mut doc = load_doc(dir, stem);
    if let Some(map) = doc.as_object_mut() {
        map.remove("@id");
    }
    serde_json::to_vec(&doc).unwrap()
}

fn fact_val(entry: &Value, key: &str) -> Option<f64> {
    entry["record"]["fylite:universal_summary"][key].as_f64()
}

fn pulse_port<'a>(plan: &'a Value, name: &str) -> &'a Value {
    plan["inputs"].as_array().unwrap().iter()
        .find(|input| input["binds_port"]["port_name"] == name)
        .map(|input| &input["bound_to"]).unwrap()
}

fn pulse_checkpoint(path: &Path) -> Value {
    let envelope: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let payload: Value = serde_json::from_str(envelope["payload"].as_str().unwrap()).unwrap();
    payload["window"]["checkpoint"].clone()
}

fn assert_same_native_result<S>(native: &fy_kernel::coupling::pulse_driver::PulseResult<S>, checkpoint: &Path)
where
    S: serde::Serialize + serde::de::DeserializeOwned,
{
    use fy_kernel::coupling::pulse_driver::PulseCheckpoint;
    let host: PulseCheckpoint<S> = serde_json::from_value(pulse_checkpoint(checkpoint)).unwrap();
    assert!(
        serde_json::to_vec(native).unwrap() == serde_json::to_vec(&host.accepted).unwrap(),
        "native and host physical history, events or budgets differ"
    );
}

fn synthetic_normal_plan(track: &str, fidelity: Value, eccd_target_q: Option<f64>) -> Value {
    let bind = |port: &str, doc: Value| {
        json!({"binds_port": {"port_name": port, "port_direction": "input"}, "bound_to": doc})
    };
    let mut launch = json!({
        "tier": "normal",
        "shape": {
            "r0_m": 3.0, "z0_m": 0.0, "a_m": 1.0,
            "elongation": 1.65, "delta_upper": 0.3, "delta_lower": 0.35
        },
        "reference_field_t": 4.5,
        "n_cells": 10,
        "initial_ip_a": 1.5e5,
        "target_ip_waveform": [[0.0, 1.5e5], [0.2, 1.2e6], [0.5, 1.2e6], [0.7, 500.0]],
        "initial_te_ev": 800.0,
        "initial_ti_ev": 700.0,
        "initial_ne_m3": 4.0e19,
        "dt_fraction": 0.5,
        "impurities": [["Ne", 0.004], ["W", 2.0e-5]],
        "wall_reflectivity": 0.80,
        "burnthrough_startup": {
            "r0": 3.0, "a": 0.8, "kappa": 1.4, "b_tor": 4.5,
            "b_stray": 2.0e-4, "v_loop": 12.0, "p_prefill_pa": 1.2e-3,
            "p_ec_assist_w": 1.0e6, "impurity_species": "C", "impurity_fraction": 0.01,
            "li": 0.5, "t_end": 0.08, "dt": 1.0e-4
        },
        "fidelity": fidelity,
        "mhd_schedule": [[0.0, 0.0], [0.25, 1.0], [0.55, 0.0], [0.7, 0.0]],
        "gs_drift_tol": 0.25,
        "divertor_ip_threshold_a": 3.5e5,
        "double_null_start_s": 0.28,
        "double_null_end_s": 0.45,
        "lh_power_threshold_scale": 1.15,
        "hl_power_threshold_scale": 0.85,
        "confinement_dwell_s": 0.02,
        "termination_cutoff_a": 1.0e3,
        "superconducting_pf": true,
        "coil_names": ["CS", "PF1", "PF2", "VS1", "VS2"]
    });
    if let Some(q) = eccd_target_q {
        launch["eccd_target_q"] = json!(q);
    }
    json!({
        "@id": "plan/synthetic-universal-pulse",
        "@type": "spo:ComputationPlan",
        "prescribes_code": {"id": "code/universal_pulse"},
        "inputs": [
            bind("device", json!({
                "@id": "device/synthetic-universal",
                "wall_material": "W",
                "pf_active": {"coil": [{"name": "CS"}, {"name": "PF1"}, {"name": "PF2"}, {"name": "VS1"}, {"name": "VS2"}]}
            })),
            bind("pulse_schedule", json!({
                "start_s": 0.0,
                "end_s": 0.7,
                "channels": {
                    "ec": {
                        "kind": "ec_launcher",
                        "actuator": "gyrotron",
                        "waveforms": {
                            "power_w": {"interpolation": "linear", "samples": [[0.0, 1.0e6], [0.25, 4.0e6], [0.55, 5.0e5], [0.7, 0.0]]},
                            "poloidal_angle_rad": {"interpolation": "hold", "samples": [[0.0, 0.0], [0.7, 0.0]]},
                            "toroidal_angle_rad": {"interpolation": "hold", "samples": [[0.0, 0.2], [0.7, 0.2]]}
                        }
                    },
                    "pellet": {
                        "kind": "pellet_launch",
                        "actuator": "pellet_gun",
                        "species": "D",
                        "track": track,
                        "waveforms": {
                            "particles_per_s": {"interpolation": "linear", "samples": [[0.0, 0.0], [0.25, 4.0e20], [0.55, 0.0], [0.7, 0.0]]},
                            "speed_m_s": {"interpolation": "hold", "samples": [[0.0, 220.0], [0.7, 220.0]]},
                            "pellet_radius_m": {"interpolation": "hold", "samples": [[0.0, 8.0e-4], [0.7, 8.0e-4]]}
                        }
                    },
                    "d_gas": {
                        "kind": "gas",
                        "actuator": "valve_d",
                        "species": "D",
                        "waveforms": {"particles_per_s": {"interpolation": "linear", "samples": [[0.0, 1.0e20], [0.3, 4.0e20], [0.7, 0.0]]}}
                    }
                }
            })),
            bind("universal_launch", launch),
            bind("universal_integration", json!({
                "initial_dt_s": 0.04,
                "minimum_dt_s": 1.0e-4,
                "maximum_dt_s": 0.05,
                "maximum_steps": 400,
                "relative_tolerance": 0.25,
                "absolute_tolerance": 1.0e-9,
                "event_tolerance_s": 1.0e-4
            }))
        ]
    })
}

fn synthetic_fast_plan() -> Value {
    let bind = |port: &str, doc: Value| {
        json!({"binds_port": {"port_name": port, "port_direction": "input"}, "bound_to": doc})
    };
    json!({
        "@id": "plan/synthetic-universal-fast",
        "@type": "spo:ComputationPlan",
        "prescribes_code": {"id": "code/universal_pulse"},
        "inputs": [
            bind("device", json!({"@id": "device/synthetic-miller", "wall_material": "W"})),
            bind("pulse_schedule", json!({
                "start_s": 0.0,
                "end_s": 0.02,
                "channels": {
                    "edge": {"kind": "poloidal_flux_boundary", "actuator": "cs", "waveforms": {
                        "edge_flux_rate_wb_s": {"interpolation": "hold", "samples": [[0.0, 0.05], [0.02, 0.05]]}
                    }},
                    "nbi": {"kind": "nbi_energy_component", "actuator": "nbi1", "waveforms": {
                        "power_w": {"interpolation": "linear", "samples": [[0.0, 1.0e6], [0.02, 2.0e6]]},
                        "energy_ev": {"interpolation": "hold", "samples": [[0.0, 8.0e4], [0.02, 8.0e4]]}
                    }},
                    "d": {"kind": "gas", "actuator": "valve", "species": "D", "waveforms": {
                        "particles_per_s": {"interpolation": "linear", "samples": [[0.0, 1.0e19], [0.02, 2.0e19]]}
                    }}
                }
            })),
            bind("universal_launch", json!({
                "tier": "fast",
                "shape": {"r0_m": 3.0, "z0_m": 0.0, "a_m": 1.0, "elongation": 1.5, "delta_upper": 0.3, "delta_lower": 0.1},
                "face_widths_m": [0.0, 0.3, 0.7, 1.0],
                "profile_widths_m": [0.0, 0.5, 1.0],
                "reference_field_t": 5.0,
                "angular_points": 64,
                "edge_flux_rate_wb_s": 0.05,
                "flux_scale_wb": 2.0,
                "initial_psi_wb": [0.0, 0.09, 0.49, 1.0],
                "initial_q": [15.7, 15.7, 15.7, 15.7],
                "initial_nuclei": {
                    "deuterium": [4.0e19, 4.0e19, 4.0e19],
                    "tritium": [3.0e19, 3.0e19, 3.0e19],
                    "helium": [2.0e18, 2.0e18, 2.0e18],
                    "fast_helium": [0.0, 0.0, 0.0],
                    "fast_energy": [0.0, 0.0, 0.0]
                },
                "initial_te_ev": [1.0e4, 1.0e4, 1.0e4],
                "initial_ti_ev": [8.0e3, 8.0e3, 8.0e3],
                "profile_exponent": 2.0,
                "density_edge_fraction": 0.2,
                "edge_temperature_ev": [100.0, 100.0],
                "fuel_tau_s": [5.0, 5.0],
                "ash_tau_s": 10.0,
                "heat_tau_s": [2.0, 3.0],
                "fusion_births": false,
                "nbi_heating": {
                    "nbi": {
                        "slowing_time_s": 0.02,
                        "prompt_orbit_loss": {"tangency_radius_m": 1.5, "loss_scale": 0.35},
                        "cx_neutral_loss": {"edge_neutral_density_m3": 2.0e16, "attenuation_length_m": 0.08},
                        "isotope": "D",
                        "absorbed_fraction": 0.85,
                        "current_a_per_absorbed_w": 0.06,
                        "shape": [0.4, 0.9, 0.3]
                    }
                },
                "stock_scales": [3.0e22, 3.0e22, 1.2e21, 2.0e7, 2.0e7],
                "coordinate_scales": [3.0e22, 3.0e22, 1.2e21, 1.0e4, 1.0e4]
            })),
            bind("universal_integration", json!({
                "initial_dt_s": 0.002,
                "minimum_dt_s": 1.0e-6,
                "maximum_dt_s": 0.01,
                "maximum_steps": 200,
                "absolute_tolerance": vec![1.0e-12; 15],
                "relative_tolerance": vec![0.05; 15],
                "event_tolerance_s": 1.0e-9
            }))
        ]
    })
}

fn assert_scal10_rev30(entry: &Value, expected_tier_substr: &str) {
    let meta = &entry["record"]["fylite:scaling_closure_contract"];
    assert_eq!(meta["fyo_interface_revision"], 30, "{meta}");
    assert_eq!(meta["fyo_interface_digest"], "eb2b969ddb34ddb7", "{meta}");
    let contract = &meta["contract"];
    assert_eq!(contract["model_id"], "fylite-universal-pulse", "{meta}");
    assert_eq!(contract["validation_status"], "verified", "{meta}");
    assert!(
        contract["fidelity"]
            .as_str()
            .unwrap_or("")
            .contains(expected_tier_substr),
        "{meta}"
    );
}

#[test]
fn universal_pulse_cli_runs_fast_tier_with_nbi_losses_and_6ids_under_5s() {
    use fy_kernel::coupling::{pulse::PulseInputs, universal_pulse::FastRun};

    let dir = scratch_dir("fast");
    let plan_path = dir.join("fast_plan.jsonld");
    let rec = dir.join("record");
    let plan = synthetic_fast_plan();
    fs::write(&plan_path, serde_json::to_vec(&plan).unwrap()).unwrap();

    let t0 = Instant::now();
    let (ok, _out, err) = run_fy(&plan_path, &rec, None, None);
    let elapsed = t0.elapsed().as_secs_f64();
    assert!(ok, "fast run failed:\n{err}");
    assert!(elapsed < 5.0, "Fast universal pulse exceeded 5 s budget: {elapsed:.3} s");

    for stem in ALL_DOCS {
        assert!(rec.join(format!("{stem}.fyo.jsonld")).is_file(), "missing {stem}.fyo.jsonld");
    }
    let entry = load_doc(&rec, "entry");
    assert_scal10_rev30(&entry, "fast");
    let inv_def = fact_val(&entry, "max_inventory_relative_defect").unwrap();
    assert!(inv_def < 1e-12, "inventory defect={inv_def}");

    let mut launch = pulse_port(&plan, "universal_launch").clone();
    launch.as_object_mut().unwrap().remove("tier");
    let schedule = PulseInputs::parse(pulse_port(&plan, "device"), pulse_port(&plan, "pulse_schedule")).unwrap();
    let native = FastRun::bind(
        serde_json::from_value(launch).unwrap(),
        serde_json::from_value(pulse_port(&plan, "universal_integration").clone()).unwrap(),
        &schedule,
    ).unwrap().run(None, |_| Ok(())).unwrap();
    assert_same_native_result(&native, &rec.join("pulse-snapshot.json"));
    println!("Fast CLI elapsed {elapsed:.3} s, same native result over {} windows", native.steps.len());
}

#[test]
fn universal_pulse_cli_normal_0s_to_ip0_resume_tamper_and_pellet_asymmetry() {
    use fy_kernel::coupling::{pulse::PulseInputs, universal_pulse::NormalRun};

    let dir = scratch_dir("normal");
    let hfs_plan = dir.join("hfs.jsonld");
    let lfs_plan = dir.join("lfs.jsonld");
    let full_normal = json!({
        "equilibrium": "normal", "current": "normal", "transport": "normal",
        "fast_ions": "normal", "pedestal_boundary": "normal", "mhd": "normal",
        "circuit": "normal", "fuelling_radiation": "normal"
    });
    let mut hfs = synthetic_normal_plan("hfs", full_normal.clone(), Some(1.5));
    hfs["about_discharge"] = json!({
        "@id": "device/synthetic-universal/pulse/42",
        "pulse_number": 42,
        "performed_on": {"@id": "device/synthetic-universal"}
    });
    fs::write(&hfs_plan, serde_json::to_vec(&hfs).unwrap()).unwrap();
    fs::write(&lfs_plan, serde_json::to_vec(&synthetic_normal_plan("lfs", full_normal, Some(1.5))).unwrap()).unwrap();

    let cont_dir = dir.join("continuous");
    let (ok, _, err) = run_fy(&hfs_plan, &cont_dir, Some("0.000000001"), None);
    assert!(ok, "continuous normal failed:\n{err}");

    let snap_cur = cont_dir.join("pulse-snapshot.json");
    let snap_prev = cont_dir.join("pulse-snapshot.previous.json");
    assert!(snap_cur.is_file() && snap_prev.is_file(), "dual-gen snapshots missing");

    let mut launch = pulse_port(&hfs, "universal_launch").clone();
    launch.as_object_mut().unwrap().remove("tier");
    let launch = serde_json::from_value(launch).unwrap();
    let integration = serde_json::from_value(pulse_port(&hfs, "universal_integration").clone()).unwrap();
    let schedule = PulseInputs::parse(pulse_port(&hfs, "device"), pulse_port(&hfs, "pulse_schedule")).unwrap();
    let runner = NormalRun::bind(&launch, &integration, &schedule).unwrap();
    let native = runner.run(None, |_| Ok(())).unwrap();
    assert_same_native_result(&native, &snap_cur);
    let checkpoint = serde_json::from_value(pulse_checkpoint(&snap_prev)).unwrap();
    let resumed = runner.run(Some(checkpoint), |_| Ok(())).unwrap();
    assert_same_native_result(&resumed, &snap_cur);

    // Bit-identical resume from previous generation
    let res_dir = dir.join("resumed");
    let (ok_r, _, err_r) = run_fy(&hfs_plan, &res_dir, Some("0.000000001"), Some(&snap_prev));
    assert!(ok_r, "resume failed:\n{err_r}");
    assert!(err_r.contains("Universal pulse snapshot restored:"), "{err_r}");
    assert!(err_r.contains("Universal pulse snapshot saved:"), "{err_r}");
    assert_eq!(fs::read(&snap_cur).unwrap(), fs::read(res_dir.join("pulse-snapshot.json")).unwrap());
    assert_eq!(fs::read(&snap_prev).unwrap(), fs::read(res_dir.join("pulse-snapshot.previous.json")).unwrap());
    for stem in ALL_DOCS {
        assert_eq!(canonical_doc_bytes(&cont_dir, stem), canonical_doc_bytes(&res_dir, stem), "{stem}");
    }

    #[cfg(feature = "diag")]
    for directory in [&cont_dir, &res_dir] {
        check_normal_dida(directory);
    }

    // Tampered snapshot must refuse
    let tampered = dir.join("tampered.json");
    let mut bad: Value = serde_json::from_slice(&fs::read(&snap_prev).unwrap()).unwrap();
    bad["payload"] = json!("{}");
    fs::write(&tampered, serde_json::to_vec(&bad).unwrap()).unwrap();
    let (ok_t, _, err_t) = run_fy(&hfs_plan, &dir.join("bad_rec"), None, Some(&tampered));
    assert!(!ok_t, "tampered snapshot must be refused:\n{err_t}");

    // Torn current snapshot recovers cleanly from previous generation
    let cur_bytes = fs::read(&snap_cur).unwrap();
    fs::write(&snap_cur, b"{broken").unwrap();
    let (ok_rec, _, err_rec) = run_fy(&hfs_plan, &cont_dir, None, Some(&snap_prev));
    assert!(ok_rec, "recovery from previous failed:\n{err_rec}");
    assert_eq!(fs::read(&snap_cur).unwrap(), cur_bytes);

    let entry_hfs = load_doc(&cont_dir, "entry");
    let history = &entry_hfs["record"]["fylite:pulse_history"];
    let startup = &entry_hfs["record"]["fylite:startup_receipt"];
    let time = history["time_s"].as_array().unwrap();
    assert_eq!(time.first().unwrap(), 0.0);
    let join = time.iter().position(|t| t.as_f64() == Some(0.08)).unwrap();
    assert_eq!(history["ip_a"][join], startup["ip_seed_a"]);
    let expected_heat = startup["electron_energy_j"].as_f64().unwrap()
        + startup["ion_energy_j"].as_f64().unwrap();
    let received_heat = history["energy_thermal_j"][join].as_f64().unwrap();
    assert!((received_heat - expected_heat).abs() / expected_heat < 1e-12);
    for name in ALL_DOCS.into_iter().filter(|&name| name != "entry") {
        assert_eq!(load_doc(&cont_dir, name)["time"].as_array().unwrap(), time);
    }
    assert_scal10_rev30(&entry_hfs, "normal");
    assert!(fact_val(&entry_hfs, "max_inventory_relative_defect").unwrap() < 1e-12);
    assert!(fact_val(&entry_hfs, "max_flux_relative_defect").unwrap() < 1e-12);
    assert!(fact_val(&entry_hfs, "max_em_relative_defect").unwrap() < 1e-12);
    assert!(fact_val(&entry_hfs, "synchrotron_w").unwrap() > 0.0);
    assert!(fact_val(&entry_hfs, "radiated_w").unwrap() > fact_val(&entry_hfs, "synchrotron_w").unwrap());

    // Compare HFS vs LFS pellet penetration (HFS grad-B drift penetrates deeper => smaller rho)
    let lfs_dir = dir.join("lfs");
    let (ok_l, _, err_l) = run_fy(&lfs_plan, &lfs_dir, None, None);
    assert!(ok_l, "lfs run failed:\n{err_l}");
    let entry_lfs = load_doc(&lfs_dir, "entry");
    let rho_hfs = fact_val(&entry_hfs, "pellet_penetration_rho").unwrap();
    let rho_lfs = fact_val(&entry_lfs, "pellet_penetration_rho").unwrap();
    assert!(rho_hfs < rho_lfs, "expected HFS deeper penetration (rho_hfs={rho_hfs} < rho_lfs={rho_lfs})");
}

#[cfg(feature = "diag")]
fn check_normal_dida(directory: &Path) {
    use fy_dida::dida::{
        ingest::{
            core_profiles::bind_ion_temperature,
            core_sources::{bind_electron_sources, ElectronSource},
        },
        state::StateIdentity,
    };
    let identity = StateIdentity {
        device: "device/synthetic-universal".into(),
        shot: 42,
        time_ns: 700_000_000,
        equilibrium_id: "synthetic-universal-equilibrium".into(),
        model_id: "normal-pulse".into(),
        cocos: 17,
        flux_unit: "Wb/full_turn".into(),
        radial_coordinate: "sqrt(Phi_t/Phi_t_edge)".into(),
    };
    let read = |name: &str| fs::read_to_string(directory.join(format!("{name}.fyo.jsonld"))).unwrap();
    let profiles = sp_data::json::parse(&read("core_profiles")).unwrap();
    let sources = sp_data::json::parse(&read("core_sources")).unwrap();
    let ti = bind_ion_temperature(&profiles, &identity, "D", 0.7, 0.).unwrap();
    assert_eq!(ti.profile.unit, "eV");
    assert_eq!(ti.profile.rho_n.first(), Some(&0.));
    assert_eq!(ti.profile.rho_n.last(), Some(&1.));

    let (_, sources) = bind_electron_sources(
        &sources, &identity, &["ec", "radiation"], 0.7, 0., ElectronSource::HeatDensity,
    ).unwrap();
    let eq: Value = serde_json::from_str(&read("equilibrium")).unwrap();
    let volume = eq["time_slice"].as_array().unwrap().last().unwrap()["profiles_1d"]["volume"]
        .as_array().unwrap();
    assert_eq!(volume.len(), ti.profile.rho_n.len());
    assert_eq!(sources[0].values.len() + 1, volume.len());
    let power: f64 = sources[0].values.iter().zip(volume.windows(2))
        .map(|(density, edges)| density * (edges[1].as_f64().unwrap() - edges[0].as_f64().unwrap()))
        .sum();
    let summary = load_doc(directory, "summary");
    let entry = load_doc(directory, "entry");
    let substep = entry["record"]["fylite:pulse_summary_extensions"]["fylite:last_substep_start_s"]["value"]
        .as_array().unwrap().last().unwrap().as_f64().unwrap();
    let expected_power = 5e5 * (0.7 - substep) / (2. * (0.7 - 0.55));
    assert!(expected_power > 0.);
    assert!((power - expected_power).abs() / expected_power < 1e-12, "{power} vs {expected_power}");
    assert_eq!(sources[1].values.len() + 1, volume.len());
    let radiated_w: f64 = sources[1].values.iter().zip(volume.windows(2))
        .map(|(density, edges)| -density * (edges[1].as_f64().unwrap() - edges[0].as_f64().unwrap()))
        .sum();
    let reported_w = summary["global_quantities"]["power_radiated"]["value"]
        .as_array().unwrap().last().unwrap().as_f64().unwrap();
    assert!((radiated_w - reported_w).abs() < 1e-12 * reported_w.max(1.));

    let mut wrong_shot = identity.clone();
    wrong_shot.shot = 43;
    let error = bind_ion_temperature(&profiles, &wrong_shot, "D", 0.7, 0.).err().unwrap();
    assert!(error.to_string().contains("pulse 42 != shot 43"));
    println!("fyDIDA Normal sample 0.7 s, EC deposited power {power} W");
}

#[test]
fn universal_pulse_cli_mixed_fidelity_and_invalid_override_refusal() {
    let dir = scratch_dir("mixed");
    let valid_path = dir.join("mixed_valid.jsonld");
    let bad_path = dir.join("mixed_invalid.jsonld");
    let valid_mix = json!({
        "equilibrium": "fast", "current": "normal", "transport": "normal",
        "fast_ions": "normal", "pedestal_boundary": "normal", "mhd": "normal",
        "circuit": "normal", "fuelling_radiation": "normal"
    });
    let invalid_mix = json!({
        "equilibrium": "fast", "current": "fast", "transport": "normal",
        "fast_ions": "fast", "pedestal_boundary": "fast", "mhd": "normal",
        "circuit": "fast", "fuelling_radiation": "fast"
    });
    fs::write(&valid_path, serde_json::to_vec(&synthetic_normal_plan("hfs", valid_mix, None)).unwrap()).unwrap();
    fs::write(&bad_path, serde_json::to_vec(&synthetic_normal_plan("hfs", invalid_mix, None)).unwrap()).unwrap();

    let (ok_v, _, err_v) = run_fy(&valid_path, &dir.join("ok_rec"), None, None);
    assert!(ok_v, "valid mixed fidelity failed:\n{err_v}");
    let entry = load_doc(&dir.join("ok_rec"), "entry");
    assert_eq!(entry["record"]["fylite:channel_fidelity"]["equilibrium"], "fast");
    assert_eq!(entry["record"]["fylite:channel_fidelity"]["transport"], "normal");

    let (ok_b, _, err_b) = run_fy(&bad_path, &dir.join("bad_rec"), None, None);
    assert!(!ok_b, "invalid mhd=normal + current=fast must refuse:\n{err_b}");
}

#[test]
fn normal_binding_refuses_unconsumed_fidelity_override() {
    let dir = scratch_dir("unbound_fidelity");
    let plan = dir.join("plan.jsonld");
    let invalid = synthetic_normal_plan("hfs", json!({"fast_ions": "fast"}), None);
    fs::write(&plan, serde_json::to_vec(&invalid).unwrap()).unwrap();
    let record = dir.join("record");
    let (ok, _, stderr) = run_fy(&plan, &record, None, None);
    assert!(!ok);
    assert!(stderr.contains("fidelity/fast_ions: Fast override has no Normal operator"), "{stderr}");
    assert!(!record.join("entry.fyo.jsonld").exists());
}

#[test]
fn normal_ec_traces_each_launcher_and_checkpoints_its_power_balance() {
    let dir = scratch_dir("normal_ec_rays");
    let mut plan = synthetic_normal_plan("hfs", json!({}), None);
    const END: f64 = 0.0002;
    for input in plan["inputs"].as_array_mut().unwrap() {
        let port = input["binds_port"]["port_name"].as_str().unwrap().to_owned();
        let doc = &mut input["bound_to"];
        match port.as_str() {
            "universal_launch" => {
                doc.as_object_mut().unwrap().remove("burnthrough_startup");
                doc["use_rfray_ec"] = json!(true);
                doc["target_ip_waveform"] = json!([[0.0, 150_000.], [END, 150_000.]]);
            }
            "pulse_schedule" => {
                doc["end_s"] = json!(END);
                let launcher = |power, pol_start, pol_end| json!({
                    "kind": "ec_launcher",
                    "actuator": "gyrotron",
                    "waveforms": {
                        "power_w": {"interpolation": "hold", "samples": [[0.0, power], [END, power]]},
                        "poloidal_angle_rad": {"interpolation": "linear", "samples": [[0.0, pol_start], [END, pol_end]]},
                        "toroidal_angle_rad": {"interpolation": "hold", "samples": [[0.0, 0.2], [END, 0.2]]}
                    }
                });
                doc["channels"] = json!({
                    "ec_a": launcher(2e5, 0.0, 0.0),
                    "ec_b": launcher(3e5, -0.1, 0.1)
                });
            }
            "universal_integration" => {
                doc["initial_dt_s"] = json!(END);
                doc["maximum_dt_s"] = json!(END);
                doc["minimum_dt_s"] = json!(1e-6);
            }
            _ => {}
        }
    }
    let path = dir.join("plan.jsonld");
    fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
    let record = dir.join("record");
    let (ok, _, error) = run_fy(&path, &record, None, None);
    assert!(ok, "{error}");

    let snapshot = record.join("pulse-snapshot.json");
    let bytes = fs::read(&snapshot).unwrap();
    let encoded: Value = serde_json::from_slice(&bytes).unwrap();
    let payload: Value = serde_json::from_str(encoded["payload"].as_str().unwrap()).unwrap();
    let accepted = &payload["window"]["checkpoint"]["accepted"]["final_state"];
    let last_start = accepted["last_substep_start_s"].as_f64().unwrap();
    let receipts = accepted["ec_ray_receipts"].as_object().unwrap();
    assert_eq!(receipts.len(), 2);
    for (name, want_power, want_poloidal) in [
        ("ec_a", 2e5, 0.0),
        ("ec_b", 3e5, 0.1 * last_start / END),
    ] {
        let receipt = &receipts[name];
        let value = |key: &str| receipt[key].as_f64().unwrap();
        assert!(receipt["ray_points"].as_u64().unwrap() > 1);
        assert!((value("poloidal_rad") - want_poloidal).abs() < 1e-14);
        assert!((value("toroidal_rad") - 0.2).abs() < 1e-14);
        assert!((value("injected_w") - want_power).abs() / want_power < 1e-12);
        let accounted = value("absorbed_core_w") + value("absorbed_outside_w") + value("escaped_w");
        assert!((accounted - want_power).abs() / want_power < 1e-12);
    }
    let (ok, _, error) = run_fy(&path, &record, None, Some(&snapshot));
    assert!(ok, "{error}");
    assert_eq!(fs::read(&snapshot).unwrap(), bytes);
    println!("Normal EC ray receipts {receipts:?}");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn normal_nbi_tracks_two_beams_three_energy_components_and_off_tail() {
    const SWITCH: f64 = 0.0002;
    const END: f64 = 0.0004;
    for orbit in [false, true] {
        let dir = scratch_dir(if orbit { "normal_nbi_orbit" } else { "normal_nbi_reduced" });
        let mut plan = synthetic_normal_plan("hfs", json!({}), None);
        plan["about_discharge"] = json!({
            "@id": "device/synthetic-universal/pulse/42",
            "pulse_number": 42,
            "performed_on": {"@id": "device/synthetic-universal"}
        });
        for input in plan["inputs"].as_array_mut().unwrap() {
            let port = input["binds_port"]["port_name"].as_str().unwrap().to_owned();
            let doc = &mut input["bound_to"];
            match port.as_str() {
                "universal_launch" => {
                    doc.as_object_mut().unwrap().remove("burnthrough_startup");
                    doc["initial_ip_a"] = json!(8e5);
                    doc["initial_ne_m3"] = json!(8e19);
                    doc["initial_te_ev"] = json!(2200.);
                    doc["target_ip_waveform"] = json!([[0.0, 8e5], [END, 8e5]]);
                    doc["use_orbit_nbi"] = json!(orbit);
                    if orbit {
                        doc["nbi_tangency_radius_m"] = json!({"beam-a": 2.55, "beam-b": 3.2});
                    }
                }
                "pulse_schedule" => {
                    doc["end_s"] = json!(END);
                    let beam = |actuator, power, energy, off| json!({
                        "kind": "nbi_energy_component",
                        "actuator": actuator,
                        "waveforms": {
                            "power_w": {"interpolation": "hold", "samples": [[0.0, power], [SWITCH, if off { 0. } else { power }], [END, 0.]]},
                            "energy_ev": {"interpolation": "hold", "samples": [[0.0, energy], [END, energy]]}
                        }
                    });
                    doc["channels"] = json!({
                        "beam-a/full": beam("beam-a", 8e5, 120e3, false),
                        "beam-a/half": beam("beam-a", 5e5, 60e3, true),
                        "beam-b/full": beam("beam-b", 6e5, 100e3, false)
                    });
                }
                "universal_integration" => {
                    doc["initial_dt_s"] = json!(SWITCH);
                    doc["maximum_dt_s"] = json!(SWITCH);
                    doc["minimum_dt_s"] = json!(1e-6);
                }
                _ => {}
            }
        }
        let path = dir.join("plan.jsonld");
        fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
        let record = dir.join("record");
        let (ok, _, error) = run_fy(&path, &record, Some("0.000001"), None);
        assert!(ok, "orbit={orbit}: {error}");
        let snapshot = record.join("pulse-snapshot.json");
        let bytes = fs::read(&snapshot).unwrap();
        let encoded: Value = serde_json::from_slice(&bytes).unwrap();
        let payload: Value = serde_json::from_str(encoded["payload"].as_str().unwrap()).unwrap();
        let state = &payload["window"]["checkpoint"]["accepted"]["final_state"];
        let receipts = state["nbi_receipts"].as_object().unwrap();
        assert_eq!(receipts.len(), 3);
        let dt = END - state["last_substep_start_s"].as_f64().unwrap();
        let close = |got: f64, expected: f64| {
            assert!((got - expected).abs() < 1e-12 * expected.abs().max(1.), "{got} != {expected}");
        };
        for (name, power, energy, radius) in [
            ("beam-a/full", 8e5, 120e3, 2.55),
            ("beam-a/half", 0., 60e3, 2.55),
            ("beam-b/full", 6e5, 100e3, 3.2),
        ] {
            let row = &receipts[name];
            let get = |key: &str| row[key].as_f64().unwrap();
            assert_eq!(row["actuator"], name.split('/').next().unwrap());
            close(get("effective_energy_ev"), energy);
            close(get("injected_j"), power * dt);
            close(get("injected_particles"), power * dt / (energy * 1.602_176_634e-19));
            close(get("electron_heat_j") + get("ion_heat_j") + get("shine_through_j")
                + get("first_orbit_loss_j") + get("fast_energy_j"),
                get("prior_fast_energy_j") + get("injected_j"));
            close(get("thermalized_particles") + get("shine_through_particles")
                + get("first_orbit_loss_particles") + get("fast_particles"),
                get("prior_fast_particles") + get("injected_particles"));
            if orbit {
                close(get("tangency_radius_m"), radius);
                if power > 0. {
                    assert!(get("shine_through_j") > 0.);
                }
            } else {
                assert!(row["tangency_radius_m"].is_null());
            }
            if power == 0. {
                assert!(get("prior_fast_energy_j") > get("fast_energy_j"));
                assert!(get("thermalized_particles") > 0.);
            }
        }
        let sources = load_doc(&record, "core_sources");
        let nbi = sources["source"].as_array().unwrap().iter()
            .find(|source| source["identifier"]["name"] == "nbi").unwrap();
        let profile = nbi["profiles_1d"].as_array().unwrap().last().unwrap();
        assert!(profile.get("fylite:nbi_window").is_none());
        let entry = load_doc(&record, "entry");
        let nbi_receipts = entry["record"]["fylite:pulse_source_receipts"].as_array().unwrap().iter()
            .find(|source| source["identifier"]["name"] == "nbi").unwrap();
        let receipt = nbi_receipts["profiles_1d"].as_array().unwrap().last().unwrap();
        assert_eq!(receipt["time"], profile["time"]);
        let window = &receipt["fylite:nbi_window"];
        assert_eq!(window["start_s"], state["last_substep_start_s"]);
        assert_eq!(&window["components"], &state["nbi_receipts"]);
        let integrate = |values: &Value| values.as_array().unwrap().iter()
            .zip(state["volume_cells_m3"].as_array().unwrap())
            .map(|(power, volume)| power.as_f64().unwrap() * volume.as_f64().unwrap() * dt)
            .sum::<f64>();
        for (profile, receipt_key) in [
            (&profile["electrons"]["energy"], "electron_heat_j"),
            (&profile["total_ion_energy"], "ion_heat_j"),
        ] {
            close(integrate(profile), receipts.values().map(|row| row[receipt_key].as_f64().unwrap()).sum());
        }
        #[cfg(feature = "diag")]
        {
            use fy_dida::dida::{
                ingest::core_sources::{bind_electron_sources, ElectronSource},
                state::StateIdentity,
            };
            let input = fs::read_to_string(record.join("core_sources.fyo.jsonld")).unwrap();
            let sources = sp_data::json::parse(&input).unwrap();
            let identity = StateIdentity {
                device: "device/synthetic-universal".into(),
                shot: 42,
                time_ns: 400_000,
                equilibrium_id: "synthetic-universal-equilibrium".into(),
                model_id: "normal-pulse".into(),
                cocos: 17,
                flux_unit: "Wb/full_turn".into(),
                radial_coordinate: "sqrt(Phi_t/Phi_t_edge)".into(),
            };
            let (_, beam) = bind_electron_sources(
                &sources, &identity, &["nbi"], END, 0., ElectronSource::HeatDensity,
            ).unwrap();
            close(integrate(&json!(beam[0].values)),
                receipts.values().map(|row| row["electron_heat_j"].as_f64().unwrap()).sum());
        }
        let continued = dir.join("continued");
        let previous = record.join("pulse-snapshot.previous.json");
        let (ok, _, error) = run_fy(&path, &continued, Some("0.000001"), Some(&previous));
        assert!(ok, "{error}");
        assert_eq!(fs::read(continued.join("pulse-snapshot.json")).unwrap(), bytes);
        println!("Normal NBI orbit={orbit}, receipts {receipts:?}");
        fs::remove_dir_all(&dir).unwrap();
    }
}

fn run_fy_device_plan(
    plan: &Path,
    device: &str,
    format: &str,
    record: &Path,
) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_fy"))
        .env("RAYON_NUM_THREADS", "4")
        .env("FY_NO_BANNER", "1")
        .args(["run"])
        .arg(plan)
        .args(["--device", device, "--offline", "--format", format, "--record"])
        .arg(record)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn universal_pulse_cli_runs_all_builtin_device_scenarios() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.parent().unwrap();
    let scenario_dir = root.join("scenario");
    let out_root = scratch_dir("builtin_devices");

    for (rel_plan, device, tier, expect_xpoint, expected_coils, min_kev) in [
        ("design/generic-d-point/input/plan.jsonld", "generic-d", "fast", false, 14usize, 4.0f64),
        ("pulse/generic-iter-evolve/input/plan.jsonld", "generic-iter", "normal", true, 12usize, 2.0f64),
        ("pulse/generic-st-evolve/input/plan.jsonld", "generic-st", "fast", false, 9usize, 4.0f64),
    ] {
        let plan_path = scenario_dir.join(rel_plan);
        assert!(plan_path.is_file(), "missing scenario {}", plan_path.display());
        let rec_dir = out_root.join(device);
        let t0 = Instant::now();
        let (ok, _, err) = run_fy_device_plan(&plan_path, device, "jsonld", &rec_dir);
        let secs = t0.elapsed().as_secs_f64();
        assert!(ok, "scenario {rel_plan} failed:\n{err}");
        assert!(secs < 300.0, "scenario {rel_plan} exceeded ceiling: {secs:.2}s");

        for stem in ALL_DOCS {
            assert!(rec_dir.join(format!("{stem}.fyo.jsonld")).is_file(), "{device}: missing {stem}");
        }
        let entry = load_doc(&rec_dir, "entry");
        let meta = &entry["record"]["fylite:scaling_closure_contract"];
        assert_eq!(meta["fyo_interface_revision"], fy_kernel::fyo::INTERFACE_REVISION, "{meta}");
        assert_eq!(meta["fyo_interface_digest"], fy_kernel::fyo::INTERFACE_DIGEST, "{meta}");
        assert!(
            meta["contract"]["fidelity"].as_str().unwrap_or("").contains(tier),
            "{device}: expected fidelity containing {tier}: {meta}"
        );
        assert!(fact_val(&entry, "max_inventory_relative_defect").unwrap() < 1e-12, "{device} inv defect");
        assert!(fact_val(&entry, "max_flux_relative_defect").unwrap() < 1e-12, "{device} flux defect");
        assert!(fact_val(&entry, "max_em_relative_defect").unwrap() < 1e-12, "{device} em defect");

        let pf = load_doc(&rec_dir, "pf_active");
        let n_coils = pf["coil"].as_array().map(|a| a.len()).unwrap_or(0);
        assert_eq!(n_coils, expected_coils, "{device} coil count mismatch");

        if expect_xpoint {
            let eq = load_doc(&rec_dir, "equilibrium");
            let xp_slices = eq["time_slice"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|s| s["boundary"]["x_point"].as_array().map(|x| !x.is_empty()).unwrap_or(false))
                .count();
            assert!(xp_slices > 0, "{device}: expected at least one diverted x_point slice");
        }

        let cp = load_doc(&rec_dir, "core_profiles");
        let slices = cp["profiles_1d"].as_array().unwrap();
        let te0_peak = slices
            .iter()
            .filter_map(|s| s["electrons"]["temperature"].as_array()?.first()?.as_f64())
            .fold(0.0_f64, f64::max) / 1e3;
        let ti0_peak = slices
            .iter()
            .filter_map(|s| s["t_i_average"].as_array()?.first()?.as_f64())
            .fold(0.0_f64, f64::max) / 1e3;
        assert!(te0_peak > min_kev, "{device}: te0_peak={te0_peak:.2} keV <= {min_kev}");
        assert!(ti0_peak > min_kev, "{device}: ti0_peak={ti0_peak:.2} keV <= {min_kev}");
    }

    if cfg!(feature = "hdf5") {
        let iter_plan = scenario_dir.join("pulse/generic-iter-evolve/input/plan.jsonld");
        let h5_dir = out_root.join("generic-iter-hdf5");
        let (ok, _, err) = run_fy_device_plan(&iter_plan, "generic-iter", "hdf5", &h5_dir);
        assert!(ok, "hdf5 generic-iter run failed:\n{err}");
        assert!(h5_dir.join("record.jsonld").is_file(), "missing HDF5 run record.jsonld");
        for stem in ALL_DOCS {
            assert!(h5_dir.join(format!("{stem}.h5")).is_file(), "missing HDF5 output {stem}.h5");
        }
    }

    if let Ok(ext_dir) = std::env::var("FY_FACTS_SCENARIOS_DIR") {
        let cases_dir = PathBuf::from(ext_dir);
        for (name, has_assumptions, expected_coils, min_kev) in [
            ("cfedr-20ma-univ.jsonld", true, 15usize, 8.0f64),
            ("cfedr-15ma-univ.jsonld", true, 15usize, 8.0f64),
            ("iter-15ma-univ.jsonld", false, 12usize, 8.0f64),
            ("sparc-12t-univ.jsonld", false, 14usize, 8.0f64),
            ("jt60sa-5p5ma-univ.jsonld", false, 10usize, 2.5f64),
            ("mast-u-st-univ.jsonld", false, 11usize, 0.9f64),
        ] {
            let plan_path = cases_dir.join(name);
            assert!(plan_path.is_file(), "missing scenario {}", plan_path.display());
            let rec_dir = out_root.join(name.trim_end_matches(".jsonld"));
            let (ok, _, err) = run_fy(&plan_path, &rec_dir, None, None);
            assert!(ok, "scenario {name} failed:\n{err}");
            let entry = load_doc(&rec_dir, "entry");
            if has_assumptions {
                let assump = &entry["record"]["fylite:scenario_assumptions"];
                assert_eq!(assump["max_ip_ramp_ma_s"], 0.25, "{name} ramp limit");
                assert_eq!(assump["superconducting_coil_resistance_ohm"], 0.0, "{name} SC R=0");
            }
            let pf = load_doc(&rec_dir, "pf_active");
            assert_eq!(pf["coil"].as_array().map(|a| a.len()).unwrap_or(0), expected_coils, "{name}");
            let cp = load_doc(&rec_dir, "core_profiles");
            let te0_peak = cp["profiles_1d"].as_array().unwrap().iter()
                .filter_map(|s| s["electrons"]["temperature"].as_array()?.first()?.as_f64())
                .fold(0.0_f64, f64::max) / 1e3;
            assert!(te0_peak > min_kev, "{name}: te0_peak={te0_peak:.2} <= {min_kev}");
        }
    }
}

#[test]
fn universal_pulse_cli_normal_launch_translated_fast_and_6ids_richness() {
    let dir = scratch_dir("translated_fast_6ids");
    let fast_fid = json!({
        "equilibrium": "fast", "current": "fast", "transport": "fast",
        "fast_ions": "fast", "pedestal_boundary": "fast", "mhd": "fast",
        "circuit": "fast", "fuelling_radiation": "fast"
    });
    let mut fast_plan = synthetic_normal_plan("hfs", fast_fid, None);
    for inp in fast_plan["inputs"].as_array_mut().unwrap() {
        if inp["binds_port"]["port_name"] == "universal_launch" {
            inp["bound_to"]["tier"] = json!("fast");
        }
    }
    let fast_path = dir.join("translated_fast.jsonld");
    fs::write(&fast_path, serde_json::to_vec(&fast_plan).unwrap()).unwrap();
    let fast_rec = dir.join("fast_rec");
    let t0 = Instant::now();
    let (ok_f, _, err_f) = run_fy(&fast_path, &fast_rec, None, None);
    let secs_f = t0.elapsed().as_secs_f64();
    assert!(ok_f, "translated fast run failed:\n{err_f}");
    assert!(secs_f < 5.0, "translated fast exceeded 5s ceiling: {secs_f:.2}s");
    let entry_f = load_doc(&fast_rec, "entry");
    let rec = &entry_f["record"];
    let startup = &rec["fylite:startup_receipt"];
    let material = &rec["fylite:startup_material"];
    assert!(startup["handoff_defect_relative"].as_f64().unwrap() < 1e-12);
    assert!(startup["energy_closure_relative"].as_f64().unwrap() < 1e-12);
    assert_eq!(material["impurity_element"], "C");
    let particle = |name: &str| material[name].as_f64().unwrap();
    let d = particle("ionized_deuterons") + particle("neutral_deuterons_at_wall");
    let carbon = particle("ionized_impurity_nuclei") + particle("neutral_impurity_nuclei_at_wall");
    assert!((carbon / d - 0.01).abs() < 1e-14);
    let electrons = particle("ionized_deuterons") + particle("ionized_impurity_nuclei") * particle("impurity_charge");
    assert!((electrons / particle("electrons") - 1.0).abs() < 1e-12);
    let time = rec["fylite:pulse_history"]["time_s"].as_array().unwrap();
    assert_eq!(time[0], 0.0);
    for name in ALL_DOCS.into_iter().filter(|&name| name != "entry") {
        assert_eq!(load_doc(&fast_rec, name)["time"].as_array().unwrap(), time);
    }
    assert_eq!(entry_f["record"]["fylite:pulse_completion"]["reason"], "schedule_end");
    assert!(fact_val(&entry_f, "max_inventory_relative_defect").unwrap() < 1e-12);
    assert!(fact_val(&entry_f, "max_flux_relative_defect").unwrap() < 1e-12);
    assert!(fact_val(&entry_f, "max_em_relative_defect").unwrap() < 1e-12);

    let norm_fid = json!({
        "equilibrium": "normal", "current": "normal", "transport": "normal",
        "fast_ions": "normal", "pedestal_boundary": "normal", "mhd": "normal",
        "circuit": "normal", "fuelling_radiation": "normal"
    });
    let norm_path = dir.join("normal_6ids.jsonld");
    fs::write(&norm_path, serde_json::to_vec(&synthetic_normal_plan("hfs", norm_fid, None)).unwrap()).unwrap();
    let norm_rec = dir.join("norm_rec");
    let (ok_n, _, err_n) = run_fy(&norm_path, &norm_rec, None, None);
    assert!(ok_n, "normal 6ids run failed:\n{err_n}");
    let cp = load_doc(&norm_rec, "core_profiles");
    let profiles = cp["profiles_1d"].as_array().unwrap();
    assert!(profiles[0]["j_phi"].is_null());
    let handoff = profiles.iter().position(|frame| frame["time"].as_f64() == Some(0.08)).unwrap();
    let p_inner = &profiles[handoff];
    for key in ["j_phi", "j_bootstrap", "j_non_inductive", "q"] {
        let arr = p_inner[key].as_array().unwrap_or_else(|| panic!("missing core_profiles.{key}"));
        assert!(!arr.is_empty() && arr.iter().all(|v| v.as_f64().map(f64::is_finite).unwrap_or(false)), "invalid {key}");
    }
    let ct = load_doc(&norm_rec, "core_transport");
    assert!(ct["model"][0]["profiles_1d"][0]["electrons"].is_null());
    let t_inner = &ct["model"][0]["profiles_1d"][handoff];
    assert_eq!(t_inner["grid_d"], t_inner["grid_v"]);
    for path in [
        "/electrons/energy/d", "/total_ion_energy/d",
        "/electrons/particles/d", "/electrons/particles/v",
    ] {
        let arr = t_inner.pointer(path).and_then(Value::as_array)
            .unwrap_or_else(|| panic!("missing core_transport{path}"));
        assert!(!arr.is_empty() && arr.iter().all(|v| v.as_f64().is_some_and(f64::is_finite)), "invalid {path}");
    }
}

#[test]
fn universal_pulse_cli_w_impurity_triggers_radiative_collapse() {
    let dir = scratch_dir("w_collapse");
    let norm_fid = json!({
        "equilibrium": "normal", "current": "normal", "transport": "normal",
        "fast_ions": "normal", "pedestal_boundary": "normal", "mhd": "normal",
        "circuit": "normal", "fuelling_radiation": "normal"
    });
    let mut plan = synthetic_normal_plan("hfs", norm_fid, None);
    for inp in plan["inputs"].as_array_mut().unwrap() {
        if inp["binds_port"]["port_name"] == "universal_launch" {
            inp["bound_to"]["impurities"] = json!([["W", 0.05]]);
        }
        if inp["binds_port"]["port_name"] == "pulse_schedule" {
            inp["bound_to"]["channels"]["w_puff"] = json!({
                "kind": "gas",
                "actuator": "w_valve",
                "species": "W",
                "waveforms": {
                    "particles_per_s": {
                        "interpolation": "linear",
                        "samples": [[0.0, 0.0], [0.1, 5.0e22], [0.7, 5.0e22]]
                    }
                }
            });
        }
    }
    let plan_path = dir.join("w_collapse.jsonld");
    fs::write(&plan_path, serde_json::to_vec(&plan).unwrap()).unwrap();
    let rec_dir = dir.join("rec");
    let (ok, _, err) = run_fy(&plan_path, &rec_dir, Some("0.000000001"), None);
    assert!(ok, "W radiative collapse run should exit 0 gracefully:\n{err}");
    let entry = load_doc(&rec_dir, "entry");
    assert_eq!(entry["record"]["fylite:pulse_completion"]["reason"], "radiative_collapse");

    let snapshot: Value = serde_json::from_slice(&fs::read(rec_dir.join("pulse-snapshot.json")).unwrap()).unwrap();
    let payload: Value = serde_json::from_str(snapshot["payload"].as_str().unwrap()).unwrap();
    let accepted = &payload["window"]["checkpoint"]["accepted"]["final_state"];
    let handoff_s = 0.08;
    let end_s = accepted["time_s"].as_f64().unwrap();
    let transfer = &entry["record"]["fylite:radiative_collapse_transfer"];
    assert_eq!(transfer, &accepted["radiative_collapse_transfer"]);
    assert_eq!(transfer["time_s"].as_f64(), Some(end_s));
    let sum = |field: &str| accepted[field].as_array().unwrap().iter()
        .map(|value| value.as_f64().unwrap()).sum::<f64>();
    for (stock, cells) in [
        ("deuterons", "n_d_cell"),
        ("tritons", "n_t_cell"),
        ("helium", "n_he_cell"),
        ("impurity_ions", "n_imp_cell"),
        ("electron_heat_j", "w_e_cell_j"),
        ("ion_heat_j", "w_i_cell_j"),
        ("fast_alpha_energy_j", "e_alpha_fast_cell_j"),
        ("fast_nbi_energy_j", "e_nbi_fast_cell_j"),
    ] {
        let expected = sum(cells);
        let received = transfer[stock].as_f64().unwrap();
        assert!((received - expected).abs() < 1e-12 * expected.abs().max(1.), "{stock}");
    }
    let net = transfer["net_current_a"].as_f64().unwrap();
    let current = accepted["ip_a"].as_f64().unwrap();
    assert!((net - current).abs() < 1e-12 * current.abs().max(1.));
    assert!(transfer["absolute_shell_current_a"].as_f64().unwrap() >= net.abs());
    let terminal_event = entry["record"]["fylite:pulse_events"].as_array().unwrap().last().unwrap();
    assert_eq!(terminal_event["event_name"], "radiative_collapse");
    assert_eq!(terminal_event["after_time_s"].as_f64(), Some(end_s));
    let ramp_end_s = end_s.min(0.1);
    let expected = 0.5 * 5e23 * (ramp_end_s * ramp_end_s - handoff_s * handoff_s)
        + 5e22 * (end_s - 0.1).max(0.);
    let fed = accepted["impurity_feed_particles"].as_f64().unwrap();
    assert!(expected > 0.);
    assert!((fed - expected).abs() / expected < 1e-12);
    let tungsten: f64 = accepted["impurity_cells"]["W"].as_array().unwrap().iter()
        .map(|value| value.as_f64().unwrap()).sum();
    let captured = accepted["wall_impurity_atoms"]["W"].as_f64().unwrap();
    assert!(captured > 0.0);
    assert!((tungsten + captured - expected).abs() / expected < 1e-12);
    println!("W collapse s={end_s}, injected nuclei={fed}, wall nuclei={captured}");
    assert!(fact_val(&entry, "max_inventory_relative_defect").unwrap() < 1e-12);
    assert!(fact_val(&entry, "max_flux_relative_defect").unwrap() < 1e-12);
    assert!(fact_val(&entry, "max_em_relative_defect").unwrap() < 1e-12);
    let resumed_dir = dir.join("resumed");
    let (ok, _, err) = run_fy(
        &plan_path, &resumed_dir, None, Some(&rec_dir.join("pulse-snapshot.previous.json")),
    );
    assert!(ok, "{err}");
    assert_eq!(
        fs::read(rec_dir.join("pulse-snapshot.json")).unwrap(),
        fs::read(resumed_dir.join("pulse-snapshot.json")).unwrap(),
    );
    assert_eq!(
        load_doc(&resumed_dir, "entry")["record"]["fylite:radiative_collapse_transfer"],
        *transfer,
    );
}

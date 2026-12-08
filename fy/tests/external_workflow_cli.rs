#![cfg(feature = "cli_core")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn scratch_dir(name: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "fy-ext-cli-{name}-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn python_bin() -> String {
    if let Ok(home) = std::env::var("HOME") {
        let p314 = PathBuf::from(home).join(".local/bin/python3.14");
        if p314.is_file() {
            return p314.display().to_string();
        }
    }
    "python3".to_string()
}

fn fy_with_pythonpath(args: &[&str]) -> Output {
    let py_src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("python");
    Command::new(env!("CARGO_BIN_EXE_fy"))
        .env("FY_NO_BANNER", "1")
        .env("PYTHONPATH", py_src)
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

fn write_mock_plugin(dir: &Path) -> PathBuf {
    let script = dir.join("mock_gs.py");
    fs::write(
        &script,
        r#"from fylite import external

def solve(plan: external.ExternalPlan) -> dict:
    eq = dict(plan.inputs["equilibrium"])
    eq["fylite:external_tag"] = "v1"
    return {"equilibrium": eq}

if __name__ == "__main__":
    raise SystemExit(
        external.run_cli(
            solve,
            {
                "id": "ext/test/mock_gs",
                "name": "mock-gs",
                "version": "0.1.0",
            },
        )
    )
"#,
    )
    .unwrap();

    let py = python_bin();
    let manifest = dir.join("mock_gs.op.jsonld");
    let manifest_json = serde_json::json!({
        "@context": {
            "@vocab": "https://fusion-yun.github.io/fyo/latest/",
            "fyo": "https://fusion-yun.github.io/fyo/latest/",
            "spo": "https://fusion-yun.github.io/spo/latest/"
        },
        "@type": "spo:CapabilityDeclaration",
        "capability_id": "ext/test/mock_gs",
        "capability_version": "0.1.0",
        "declared_by_code": {
            "@type": "spo:Code",
            "id": "ext/test/mock_gs",
            "name": "mock-gs",
            "version": "0.1.0",
            "license": "Apache-2.0"
        },
        "exposed_port": [
            {
                "@type": "spo:PortDefinition",
                "port_name": "equilibrium",
                "port_direction": "input",
                "expects_kind": "fyo:equilibrium",
                "required": true
            },
            {
                "@type": "spo:PortDefinition",
                "port_name": "equilibrium",
                "port_direction": "output",
                "expects_kind": "fyo:equilibrium",
                "required": true
            }
        ],
        "exposed_parameter": [
            {
                "@type": "spo:ParameterDefinition",
                "parameter_name": "nr",
                "value_type": "integer",
                "default_value": "33",
                "has_unit": "1"
            }
        ],
        "execution": {
            "transport": "cli",
            "command": [py, "mock_gs.py"],
            "timeout_s": 30,
            "deterministic": true,
            "digest_files": ["mock_gs.py"]
        }
    });
    fs::write(&manifest, serde_json::to_string_pretty(&manifest_json).unwrap()).unwrap();
    script
}

#[test]
fn external_operator_discovery_builtin_replacement_and_resume_work_end_to_end() {
    let tmp = scratch_dir("e2e");
    let plugin_dir = tmp.join("plugin");
    fs::create_dir_all(&plugin_dir).unwrap();
    let script_path = write_mock_plugin(&plugin_dir);
    let plugin_arg = plugin_dir.to_str().unwrap();

    // 1. Discover external operator via `fy list ops --plugin <dir> --json`
    let ops_out = fy_with_pythonpath(&["list", "ops", "--plugin", plugin_arg, "--json"]);
    assert!(
        ops_out.status.success(),
        "workflow ops failed: {}",
        String::from_utf8_lossy(&ops_out.stderr)
    );
    let ops_doc = parse_stdout_json(&ops_out);
    let has_mock = ops_doc["modules"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["code"] == "ext/test/mock_gs" && m["tier"] == "external");
    assert!(has_mock, "expected ext/test/mock_gs in {ops_doc}");

    // 2. Plan `builtin:eq/solve-and-analyze` with `--replace-op step_1=ext/test/mock_gs`
    let plan_out = fy_with_pythonpath(&[
        "run",
        "plan",
        "builtin:eq/solve-and-analyze",
        "--plugin",
        plugin_arg,
        "--replace-op",
        "step_1=ext/test/mock_gs",
        "--json",
    ]);
    assert!(
        plan_out.status.success(),
        "workflow plan failed: stdout={} stderr={}",
        String::from_utf8_lossy(&plan_out.stdout),
        String::from_utf8_lossy(&plan_out.stderr)
    );
    let plan_doc = parse_stdout_json(&plan_out);
    assert_eq!(plan_doc["ok"], true);
    assert_eq!(plan_doc["steps"][0]["code"], "ext/test/mock_gs");
    assert_eq!(plan_doc["steps"][1]["code"], "code/equilibrium_analyze");

    // 3. Run multi-step `builtin:eq/solve-and-analyze` (external step_1 -> internal step_2)
    let rec_dir = tmp.join("rec1");
    let run_out = fy_with_pythonpath(&[
        "run",
        "builtin:eq/solve-and-analyze",
        "--plugin",
        plugin_arg,
        "--replace-op",
        "step_1=ext/test/mock_gs",
        "--bind",
        "step_1.equilibrium=seed:solovev-eq",
        "-o",
        rec_dir.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        run_out.status.success(),
        "workflow run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&run_out.stdout),
        String::from_utf8_lossy(&run_out.stderr)
    );
    let run_doc = parse_stdout_json(&run_out);
    assert_eq!(run_doc["run_state"], "succeeded");
    assert_eq!(run_doc["steps"]["step_1"]["operator"], "ext/test/mock_gs");
    assert_eq!(run_doc["steps"]["step_2"]["operator"], "code/equilibrium_analyze");
    assert_eq!(
        run_doc["steps"]["step_1"]["outputs"]["equilibrium"]["fylite:external_tag"],
        "v1"
    );
    assert!(
        run_doc["steps"]["step_2"]["outputs"]["li3"]["numeric_value"].is_number()
            || run_doc["steps"]["step_2"]["outputs"]["li3"].is_number(),
        "expected li3 in step_2 outputs: {}",
        run_doc["steps"]["step_2"]["outputs"]
    );
    assert!(
        run_doc["steps"]["step_2"]["outputs"]["r0"]["numeric_value"].is_number()
            || run_doc["steps"]["step_2"]["outputs"]["r0"].is_number(),
        "expected r0 in step_2 outputs: {}",
        run_doc["steps"]["step_2"]["outputs"]
    );

    // 4. Resume unchanged -> both steps reused
    let rec_dir2 = tmp.join("rec2");
    let resume_out = fy_with_pythonpath(&[
        "run",
        "resume",
        "--plugin",
        plugin_arg,
        "--resume-from",
        rec_dir.to_str().unwrap(),
        "-o",
        rec_dir2.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        resume_out.status.success(),
        "workflow resume failed: {}",
        String::from_utf8_lossy(&resume_out.stderr)
    );
    let resume_doc = parse_stdout_json(&resume_out);
    assert_eq!(resume_doc["reused_steps"], 2);

    // 5. Modify mock script -> fingerprint invalidates step_1 (and output change invalidates step_2)
    let updated_script = fs::read_to_string(&script_path)
        .unwrap()
        .replace("\"v1\"", "\"v2\"");
    fs::write(&script_path, updated_script).unwrap();
    let rec_dir3 = tmp.join("rec3");
    let resume_out2 = fy_with_pythonpath(&[
        "run",
        "resume",
        "--plugin",
        plugin_arg,
        "--resume-from",
        rec_dir.to_str().unwrap(),
        "-o",
        rec_dir3.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        resume_out2.status.success(),
        "workflow resume after edit failed: {}",
        String::from_utf8_lossy(&resume_out2.stderr)
    );
    let resume_doc2 = parse_stdout_json(&resume_out2);
    assert_eq!(resume_doc2["reused_steps"], 0);
    assert_eq!(
        resume_doc2["steps"]["step_1"]["outputs"]["equilibrium"]["fylite:external_tag"],
        "v2"
    );

    // 6. Single-step builtin replacement (`builtin:eq/solve`)
    let single_out = fy_with_pythonpath(&[
        "run",
        "builtin:eq/solve",
        "--plugin",
        plugin_arg,
        "--replace-op",
        "ext/test/mock_gs",
        "--bind",
        "equilibrium=seed:solovev-eq",
        "--json",
    ]);
    assert!(
        single_out.status.success(),
        "single-step builtin replace failed: stdout={} stderr={}",
        String::from_utf8_lossy(&single_out.stdout),
        String::from_utf8_lossy(&single_out.stderr)
    );
    let single_rec = parse_stdout_json(&single_out);
    assert_eq!(single_rec["run_state"], "succeeded");
    assert_eq!(single_rec["executed_code"]["id"], "ext/test/mock_gs");

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn official_solovev_shm_plugin_runs_and_reuses_resident_pid_in_cli_core() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf();
    let plugin_dir = repo_root.join("examples/plugins/solovev_shm");
    let workflow_path = plugin_dir.join("workflow.jsonld");
    let plugin_arg = plugin_dir.to_str().unwrap();

    // 1. Discover official `ext/examples/solovev_shm` plugin without `PYTHONPATH`.
    let ops_out = Command::new(env!("CARGO_BIN_EXE_fy"))
        .env("FY_NO_BANNER", "1")
        .args(["--nobanner", "list", "ops", "--plugin", plugin_arg, "--domain", "external", "--json"])
        .output()
        .unwrap();
    assert!(
        ops_out.status.success(),
        "workflow ops failed: {}",
        String::from_utf8_lossy(&ops_out.stderr)
    );
    let ops_doc = parse_stdout_json(&ops_out);
    assert!(
        ops_doc["modules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["code"] == "ext/examples/solovev_shm"),
        "expected ext/examples/solovev_shm in {ops_doc}"
    );

    // 2. Execute end-to-end 2-step workflow (`solovev_shm` -> `code/spdata_convert`) under `cli_core`.
    let tmp = scratch_dir("official_solovev_shm");
    let rec_dir = tmp.join("wf_rec");
    let run_out = Command::new(env!("CARGO_BIN_EXE_fy"))
        .env("FY_NO_BANNER", "1")
        .args([
            "--nobanner",
            "run",
            workflow_path.to_str().unwrap(),
            "--plugin",
            plugin_arg,
            "--offline",
            "-o",
            rec_dir.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "official solovev_shm workflow failed: stdout={} stderr={}",
        String::from_utf8_lossy(&run_out.stdout),
        String::from_utf8_lossy(&run_out.stderr)
    );
    let run_doc = parse_stdout_json(&run_out);
    assert_eq!(run_doc["run_state"], "succeeded");
    assert_eq!(run_doc["steps"]["step_1"]["operator"], "ext/examples/solovev_shm");
    assert_eq!(run_doc["steps"]["step_2"]["operator"], "code/spdata_convert");
    let eq_out = &run_doc["steps"]["step_1"]["outputs"]["equilibrium"];
    assert_eq!(eq_out["fylite:psi_convention"], 17);
    assert_eq!(eq_out["time_slice"][0]["global_quantities"]["ip"], 1_000_000.0);

    // 3. Parameter sweep across 3 plasma currents reuses the same resident worker PID.
    let sweep_dir = tmp.join("sweep_rec");
    let sweep_out = Command::new(env!("CARGO_BIN_EXE_fy"))
        .env("FY_NO_BANNER", "1")
        .args([
            "--nobanner",
            "run",
            "-c",
            "operator: ext/examples/solovev_shm",
            "--plugin",
            plugin_arg,
            "--param",
            "ip_a=800000,1000000,1200000",
            "--offline",
            "-o",
            sweep_dir.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        sweep_out.status.success(),
        "solovev_shm sweep failed: stdout={} stderr={}",
        String::from_utf8_lossy(&sweep_out.stdout),
        String::from_utf8_lossy(&sweep_out.stderr)
    );
    let sweep_doc = parse_stdout_json(&sweep_out);
    assert_eq!(sweep_doc["all_ok"], true);
    assert_eq!(sweep_doc["point_count"], 3);
    let points = sweep_doc["points"].as_array().unwrap();
    let pids: Vec<i64> = points
        .iter()
        .map(|pt| {
            pt["workflow_record"]["steps"]["step_1"]["outputs"]["equilibrium"]["fylite:worker_pid"]
                .as_i64()
                .expect("numeric worker_pid")
        })
        .collect();
    assert!(pids.iter().all(|&pid| pid == pids[0]), "expected resident PID reuse: {pids:?}");

    let _ = fs::remove_dir_all(&tmp);
}

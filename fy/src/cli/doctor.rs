//! `fy doctor` — pre-flight environment and installation health check.

use super::Args;
use crate::corpus;
use crate::data_ops;
use crate::embedded_facts;
use crate::kernel::Kernel;
use crate::node::Node;
use std::path::Path;

struct Check {
    name: &'static str,
    status: &'static str,
    detail: String,
    hint: Option<String>,
}

fn apply_roots(args: &Args) {
    super::apply_facts(args);
    let cases_flags = args.all("cases");
    if !cases_flags.is_empty() {
        corpus::use_roots(Some(corpus::parse_roots(cases_flags)));
    } else {
        corpus::use_roots(None);
    }
}

pub fn run(args: &Args) {
    apply_roots(args);
    let as_json = args.has("json");
    let mut checks: Vec<Check> = Vec::new();

    // 1. Build identity & enabled features
    let mut features = Vec::new();
    if cfg!(feature = "cli") {
        features.push("cli");
    }
    if cfg!(feature = "cli_core") {
        features.push("cli_core");
    }
    if !cfg!(feature = "cli_core") && !cfg!(feature = "cli") {
        features.push("cli_static");
    }
    if cfg!(feature = "diag") {
        features.push("diag");
    }
    if cfg!(feature = "static") {
        features.push("static");
    }
    if cfg!(feature = "hdf5") {
        features.push("hdf5");
    }
    if cfg!(feature = "netcdf") {
        features.push("netcdf");
    }
    if cfg!(feature = "zarr") {
        features.push("zarr");
    }
    if cfg!(feature = "http") {
        features.push("http");
    }
    if cfg!(feature = "mdsip") {
        features.push("mdsip");
    }
    if cfg!(feature = "builtin-kernel") {
        features.push("builtin-kernel");
    }
    if cfg!(feature = "builtin-dida") {
        features.push("builtin-dida");
    }
    checks.push(Check {
        name: "fy_build",
        status: "PASS",
        detail: format!(
            "fy {}+{} (flavour={}, features=[{}])",
            env!("FY_BUILD_VERSION"),
            env!("FY_BUILD_COMMIT"),
            data_ops::facts_flavour(),
            features.join(","),
        ),
        hint: None,
    });

    // 2. SpData layer
    checks.push(Check {
        name: "sp_data",
        status: "PASS",
        detail: format!(
            "sp-data {} (API contract v{})",
            data_ops::identity(),
            data_ops::api_contract_version()
        ),
        hint: None,
    });

    // 3. Built-in synthetic devices
    let builtins: Vec<&str> = embedded_facts::builtin_devices().into_iter().map(|(s, _)| s).collect();
    if builtins.is_empty() {
        checks.push(Check {
            name: "builtin_devices",
            status: "FAIL",
            detail: "no built-in synthetic devices embedded".into(),
            hint: Some("rebuild fy with facts/builtin/*/device.jsonld present".into()),
        });
    } else {
        checks.push(Check {
            name: "builtin_devices",
            status: "PASS",
            detail: format!("{} built-in synthetic devices: {}", builtins.len(), builtins.join(", ")),
            hint: None,
        });
    }

    // 4. Facts corpus & discoverable devices
    let facts_roots = data_ops::roots();
    let devices = data_ops::facts_ids("device");
    checks.push(Check {
        name: "facts_corpus",
        status: if devices.is_empty() { "FAIL" } else { "PASS" },
        detail: format!(
            "{} discoverable devices ({}) across {} disk roots + {} embedded",
            devices.len(),
            devices.join(", "),
            facts_roots.len(),
            data_ops::facts_embedded(),
        ),
        hint: if facts_roots.is_empty() {
            Some("external experimental devices require --facts <dir> or $SP_FACTS_PATH".into())
        } else {
            None
        },
    });

    // 5. Scenario corpus
    let case_roots = corpus::roots();
    let case_problems = corpus::problems();
    let n_templates = corpus::template_names().len();
    let (case_status, case_hint) = if !case_problems.is_empty() {
        ("FAIL", Some(case_problems.join("; ")))
    } else if case_roots.is_empty() {
        ("WARN", Some("no scenario/ directory found; L0/L1 modes still work via built-in compiler".into()))
    } else {
        ("PASS", None)
    };
    checks.push(Check {
        name: "scenario_corpus",
        status: case_status,
        detail: format!("{} scenario roots, {} templates", case_roots.len(), n_templates),
        hint: case_hint,
    });

    // 6. Kernel library / in-process capabilities
    let kernel_probe = Kernel::load(args.flag("kernel").map(Path::new));
    match kernel_probe {
        Ok(k) => checks.push(Check {
            name: "kernel_library",
            status: "PASS",
            detail: format!(
                "{} (ABI={})",
                k.path.display(),
                k.abi_version.map(|v| v.to_string()).unwrap_or_else(|| "in-process".into()),
            ),
            hint: None,
        }),
        Err(e) => checks.push(Check {
            name: "kernel_library",
            status: "WARN",
            detail: format!("external kernel .so not loaded ({})", e.message),
            hint: Some(
                "in-process universal_pulse, device validation, and diag work out of the box; set $FYLITE_KERNEL_LIB or --kernel to enable legacy dynamic kernel codes".into(),
            ),
        }),
    }

    let ok = checks.iter().all(|c| c.status != "FAIL");
    if as_json {
        let mut root = Node::map();
        root.set("ok", Node::Bool(ok)).ok();
        root.set("builtin_devices", Node::List(builtins.iter().map(|s| Node::Str((*s).into())).collect())).ok();
        root.set("devices", Node::List(devices.iter().map(|s| Node::Str(s.clone())).collect())).ok();
        let items: Vec<Node> = checks
            .iter()
            .map(|c| {
                let mut m = Node::map();
                m.set("name", c.name.into()).ok();
                m.set("status", c.status.into()).ok();
                m.set("detail", c.detail.clone().into()).ok();
                if let Some(h) = &c.hint {
                    m.set("hint", h.clone().into()).ok();
                }
                m
            })
            .collect();
        root.set("checks", Node::List(items)).ok();
        println!("{}", crate::json::to_string(&root, true));
    } else {
        for c in &checks {
            println!("[{:<4}] {:<17} {}", c.status, c.name, c.detail);
            if let Some(h) = &c.hint {
                println!("       hint: {h}");
            }
        }
        println!(
            "{}: fy doctor ({} passed, {} warnings, {} failed)",
            if ok { "PASS" } else { "FAIL" },
            checks.iter().filter(|c| c.status == "PASS").count(),
            checks.iter().filter(|c| c.status == "WARN").count(),
            checks.iter().filter(|c| c.status == "FAIL").count(),
        );
    }

    if !ok {
        std::process::exit(1);
    }
}

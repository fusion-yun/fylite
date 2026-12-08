//! `fy run diag` — host command-line shell for diagnostic integrated data assimilation (`fy_dida`).

use super::{parse, parse_spec, Args, Parsed, Spec, HOST};
use fy_dida::{
    reconstruct,
    workflow::{
        self, ReconstructionModelHandler, ReconstructionRequest, TaskResolver,
        TemporalModelResolver,
    },
};
use sp_data::document::Node;
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    sync::OnceLock,
};

/// Parsed command-line specification for `fy run diag`.
pub fn spec() -> &'static Spec {
    static SPEC: OnceLock<Spec> = OnceLock::new();
    SPEC.get_or_init(|| {
        parse_spec(include_str!("diag.json")).expect("built-in fy run diag CLI declaration")
    })
}

/// Dispatch `fy run diag` argv against the native `fy_dida` reconstruction and workflow backends.
pub fn run(program: &str, argv: &[String]) -> ExitCode {
    run_with_hosts(
        program,
        argv,
        Some(&reconstruct::reconstruct::run),
        Some(&reconstruct::resolve_native_thomson),
        Some(&workflow::resolve_temporal_model),
    )
}

fn run_with_hosts(
    program: &str,
    argv: &[String],
    reconstruct_handler: Option<&ReconstructionModelHandler<'_>>,
    resolve_task: Option<&TaskResolver<'_>>,
    temporal_model: Option<&TemporalModelResolver<'_>>,
) -> ExitCode {
    if argv == ["--version"] {
        println!("{program} {} sp={}", fy_dida::VERSION, sp_data::IDENTITY);
        return ExitCode::SUCCESS;
    }
    let result = match parse(spec(), HOST, program, argv) {
        Parsed::Help(text) => {
            print!("{text}");
            return ExitCode::SUCCESS;
        }
        Parsed::Error(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
        Parsed::Run(args) => dispatch(&args, reconstruct_handler, resolve_task, temporal_model),
    };
    match result {
        Ok((output, complete)) => {
            println!("{}", sp_data::json::to_string(&output, true));
            if complete {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(error) => {
            eprintln!("{program}: {error}");
            ExitCode::FAILURE
        }
    }
}

fn dispatch(
    args: &Args,
    reconstruct_handler: Option<&ReconstructionModelHandler<'_>>,
    resolve_task: Option<&TaskResolver<'_>>,
    temporal_model: Option<&TemporalModelResolver<'_>>,
) -> Result<(Node, bool), String> {
    match args.word(0) {
        "reconstruct" => {
            if args.has("emit-workflow") {
                let mut extra = Vec::new();
                if let Some(shot) = args.flag("shot") {
                    extra.push(("shot", shot.to_string()));
                }
                if let Some(time) = args.flag("time") {
                    extra.push(("time", time.to_string()));
                }
                if let Some(model) = args.flag("model") {
                    extra.push(("model", model.to_string()));
                }
                if let Some(asm) = args.flag("assembly") {
                    extra.push(("assembly", asm.to_string()));
                }
                let node = super::workflow::build_single_step_workflow_from_args(
                    "diag/reconstruct",
                    "dida_reconstruct",
                    args,
                    &extra,
                );
                return Ok((node, true));
            }
            let handler = reconstruct_handler
                .ok_or("reconstruct requires a host equilibrium and transport backend")?;
            let request = reconstruction_request(args)?;
            let model_path = args.flag("model").map(Path::new);
            workflow::run_reconstruction_request(request, model_path, handler)
        }
        "reconstruct-temporal" | "smooth" => {
            let resolve = temporal_model
                .ok_or("reconstruct-temporal requires a host evolution backend")?;
            let path = args.flag("request").ok_or("request path required")?;
            let request = workflow::read_request(path)?;
            workflow::run_temporal_reconstruction(&request, resolve)
        }
        "validate" => {
            let path = Path::new(args.flag("request").ok_or("request path required")?);
            let host = args.flag("host-request").map(Path::new);
            workflow::validate_task(path, host, resolve_task).map(|output| (output, true))
        }
        "plan" => {
            let path = Path::new(args.flag("request").ok_or("request path required")?);
            let host = args.flag("host-request").map(Path::new);
            workflow::plan_task(path, host, resolve_task).map(|output| (output, true))
        }
        "assimilate" | "uq" => {
            let is_uq = args.word(0) == "uq";
            if args.has("emit-workflow") {
                let wf_id = if is_uq { "diag/uq" } else { "diag/assimilate" };
                let op = if is_uq { "dida_uq" } else { "dida_assimilate" };
                let node = super::workflow::build_single_step_workflow_from_args(
                    wf_id,
                    op,
                    args,
                    &[],
                );
                return Ok((node, true));
            }
            let path = args.flag("request").ok_or("request path required")?;
            let parsed = workflow::read_request(path)?;
            let code = if is_uq {
                "code/dida_uq"
            } else {
                "code/dida_assimilate"
            };
            workflow::run_universal_door(code, &parsed, args.flag("out").map(Path::new))
                .map(|output| (output, true))
        }
        "inspect" => {
            let dir = Path::new(args.flag("record").ok_or("record path required")?);
            let output = workflow::inspect_reconstruction(
                dir,
                args.flag("stage"),
                args.flag("compare").map(Path::new),
            )?;
            Ok((output, true))
        }
        "compare" => {
            let subject = Path::new(args.flag("subject").ok_or("subject path required")?);
            let reference = Path::new(args.flag("reference").ok_or("reference path required")?);
            let output = workflow::compare_reconstructions(
                subject,
                reference,
                args.flag("sawtooth").map(Path::new),
            )?;
            Ok((output, true))
        }
        "init-request" => init_request_template(args).map(|output| (output, true)),
        command => {
            let path = Path::new(args.flag("request").ok_or("request path required")?);
            let input = workflow::read_request(path)?;
            let output = match command {
                "ingest-diagnostic" => workflow::ingest_diagnostic(&input, path)?,
                "inspect-thomson" => workflow::inspect_thomson(&input, path)?,
                "ingest" => match args.flag("diag") {
                    Some("thomson") => workflow::inspect_thomson(&input, path)?,
                    _ => workflow::ingest_diagnostic(&input, path)?,
                },
                "fit-magnetic" => workflow::fit_magnetic(&input)?,
                "fit-thomson" => workflow::fit_thomson(&input, path, resolve_task)?,
                "fit-point" => workflow::fit_point(&input, path)?,
                "fit" => match args.flag("diagnostic") {
                    Some("point") => workflow::fit_point(&input, path)?,
                    Some("magnetic") => workflow::fit_magnetic(&input)?,
                    _ => workflow::fit_thomson(&input, path, resolve_task)?,
                },
                "replay-plan" | "replay" => workflow::replay_plan(input, resolve_task)?,
                other => return Err(format!("unknown command {other}")),
            };
            Ok((output, true))
        }
    }
}

fn reconstruction_request(args: &Args) -> Result<ReconstructionRequest, String> {
    let required = |flag: &str| args.flag(flag).ok_or_else(|| format!("missing {flag}"));
    let time_s: f64 = required("time")?.parse().map_err(|_| "invalid time")?;
    let time_ns = (time_s * 1e9).round();
    if !time_ns.is_finite() || time_ns < i64::MIN as f64 || time_ns >= i64::MAX as f64 {
        return Err("time is outside supported nanosecond range".into());
    }
    Ok(ReconstructionRequest {
        device: required("device")?.into(),
        shot: required("shot")?.parse().map_err(|_| "invalid shot")?,
        time_ns: time_ns as i64,
        assembly_path: args.flag("assembly").map(PathBuf::from),
        out: args.flag("out").map(PathBuf::from),
    })
}

fn init_request_template(args: &Args) -> Result<Node, String> {
    use sp_data::document::Map;
    use std::io::Write;

    let device = args.flag("device").ok_or("--device is required")?;
    if device.trim().is_empty() {
        return Err("--device must be non-empty".into());
    }
    let shot: i64 = match args.flag("shot") {
        Some(s) => s
            .parse::<i64>()
            .ok()
            .filter(|&n| n > 0)
            .ok_or_else(|| "--shot must be a positive integer".to_string())?,
        None => 1,
    };
    let time_s: f64 = match args.flag("time") {
        Some(t) => t
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| "--time must be a finite number of seconds".to_string())?,
        None => 1.0,
    };
    let time_ns_f = (time_s * 1e9).round();
    if !time_ns_f.is_finite() || time_ns_f < i64::MIN as f64 || time_ns_f >= i64::MAX as f64 {
        return Err("--time is outside supported nanosecond range".into());
    }
    let kind = args.flag("kind").unwrap_or("assimilate");

    let mut req = Map::new();
    req.insert("device", device.into());
    req.insert("shot", Node::Int(shot));
    req.insert("time_s", Node::Float(time_s));
    req.insert("time_ns", Node::Int(time_ns_f as i64));
    req.insert("cocos", Node::Int(17));
    req.insert("flux_unit", "Wb/full_turn".into());
    req.insert("radial_coordinate", "sqrt(Phi_t/Phi_t_edge)".into());
    req.insert("basis", "mtanh".into());
    req.insert("n_radial_basis", Node::Int(5));
    req.insert("coupled_m_d_k", Node::Bool(false));
    if kind == "uq" {
        req.insert("uq_method", "nuts".into());
        req.insert("nuts_draws", Node::Int(200));
        req.insert("nuts_warmup", Node::Int(100));
        req.insert("nuts_chains", Node::Int(2));
    } else if kind == "assimilate" {
        req.insert("uq_method", "local_laplace".into());
    }
    req.insert(
        "calibration_cert",
        "TODO: path/to/calibration_cert.json (validated via `fy validate --cert`)".into(),
    );

    let mut obs_ip = Map::new();
    obs_ip.insert("id", "ip".into());
    obs_ip.insert("family", "magnetics".into());
    obs_ip.insert("role", "fit".into());
    obs_ip.insert("measured", Node::Float(500_000.0));
    obs_ip.insert("sigma", Node::Float(5_000.0));
    obs_ip.insert("unit", "A".into());
    obs_ip.insert(
        "geometry",
        Node::Map(Map::from_iter([("kind".to_string(), "plasma_current".into())])),
    );

    let mut obs_te = Map::new();
    obs_te.insert("id", "ts-te-core".into());
    obs_te.insert("family", "thomson_scattering".into());
    obs_te.insert("role", "fit".into());
    obs_te.insert("measured", Node::Float(1500.0));
    obs_te.insert("sigma", Node::Float(75.0));
    obs_te.insert("unit", "eV".into());
    obs_te.insert(
        "geometry",
        Node::Map(Map::from_iter([
            ("kind".to_string(), "point_channel".into()),
            ("r_m".to_string(), Node::Float(1.85)),
            ("z_m".to_string(), Node::Float(0.0)),
            ("quantity".to_string(), "te".into()),
        ])),
    );

    req.insert(
        "observations",
        Node::List(vec![Node::Map(obs_ip), Node::Map(obs_te)]),
    );
    req.insert(
        "_template_note",
        format!(
            "Replace placeholder observations and calibration_cert with measured data; preflight via `fy validate --observations <file>` then run `fy run diag {kind} <file>`."
        )
        .into(),
    );

    let template = Node::Map(req);
    if let Some(out_path) = args.flag("out").filter(|p| *p != "-") {
        let dest = Path::new(out_path);
        if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut text = sp_data::json::to_string(&template, true);
        text.push('\n');
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(dest)
            .map_err(|e| format!("{}: {e}", dest.display()))?;
        file.write_all(text.as_bytes())
            .map_err(|e| format!("{}: {e}", dest.display()))?;

        let mut receipt = Map::new();
        receipt.insert("written", dest.display().to_string().into());
        receipt.insert("device", device.into());
        receipt.insert("shot", Node::Int(shot));
        receipt.insert("time_s", Node::Float(time_s));
        receipt.insert("kind", kind.into());
        return Ok(Node::Map(receipt));
    }
    Ok(template)
}

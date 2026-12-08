//! Local `fylite` `WorkflowGraph` execution, sweep, and step-fingerprint resume engine.
//!
//! Consumes canonical `sp_data::workflow_graph::WorkflowGraph` documents and dispatches each
//! step across a `CompositeExecutor` unifying:
//! - `SpDataExecutor` (`code/spdata_{read,convert,merge,write}`)
//! - `KernelExecutor` (`fy_kernel` `code/*`)
//! - `DidaExecutor` (`fyDIDA` `code/dida_*` when feature `diag` is enabled)
//!
//! Kept deliberately lightweight and self-contained inside `fylite` so `workflow.jsonld`
//! graphs remain 100% portable to future `FyTok` / `SpHarness` orchestrators.

use crate::cli::external_ops::{ExternalProcessExecutor, ExternalRegistry};
#[cfg(feature = "builtin-kernel")]
use super::ops::build_module_plan_node;
use super::ops::{extract_output_ports_from_record, parse_scalar_node, write_text_file};
use crate::cli::Args;
use crate::checksum::sha256_hex;
#[cfg(feature = "builtin-kernel")]
use crate::host::case;
use crate::json;
use crate::node::{Array, ArrayData, Map, Node};
#[cfg(feature = "builtin-kernel")]
use fy_kernel::document::module_catalog::find_module;
use sp_data::detect::Format;
use sp_data::document::MergePolicy;
use sp_data::fyodoc::{self, Bundle};
use sp_data::io::{self, Layout};
use sp_data::document::vocab::{FLOWS_TO, INVOCATION_RECORD_TYPE};
use sp_data::workflow::{self as sp_wf, Time};
use sp_data::workflow_graph::{self, WorkflowGraph, WorkflowStep};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) struct StepContext<'a> {
    #[allow(dead_code)]
    pub workflow_id: Option<&'a str>,
    pub step: &'a WorkflowStep,
    pub inputs: &'a Map,
    pub out_dir: Option<&'a Path>,
    pub base_dir: Option<&'a Path>,
    pub offline: bool,
    pub is_single_step: bool,
    pub args: &'a Args,
}

#[derive(Debug, Clone)]
pub struct StepResult {
    pub record: Node,
    pub outputs: Map,
    pub refused: bool,
}

pub(crate) trait OperatorExecutor {
    fn supports(&self, operator: &str) -> bool;
    fn execute(&self, ctx: &StepContext<'_>) -> Result<StepResult, String>;
    /// Optional operator implementation digest for step fingerprinting.
    /// `Some(None)` disables caching for non-deterministic external operators.
    fn operator_digest(&self, _operator: &str) -> Option<Option<String>> {
        None
    }
}

pub(crate) struct CompositeExecutor {
    executors: Vec<Box<dyn OperatorExecutor>>,
}

impl CompositeExecutor {
    pub fn new() -> Self {
        Self {
            executors: Vec::new(),
        }
    }

    pub fn push<E: OperatorExecutor + 'static>(mut self, exec: E) -> Self {
        self.executors.push(Box::new(exec));
        self
    }

    pub fn with_builtin_executors() -> Self {
        let comp = Self::new().push(SpDataExecutor);
        #[cfg(feature = "builtin-kernel")]
        let comp = comp.push(KernelExecutor);
        #[cfg(feature = "diag")]
        let comp = comp.push(DidaExecutor);
        comp
    }

    pub fn with_builtin_and_external(registry: Option<Arc<ExternalRegistry>>) -> Self {
        let comp = Self::with_builtin_executors();
        if let Some(reg) = registry {
            if !reg.is_empty() {
                return comp.push(ExternalProcessExecutor::new(reg));
            }
        }
        comp
    }
}

impl OperatorExecutor for CompositeExecutor {
    fn supports(&self, operator: &str) -> bool {
        self.executors.iter().any(|e| e.supports(operator))
    }

    fn operator_digest(&self, operator: &str) -> Option<Option<String>> {
        for exec in &self.executors {
            if exec.supports(operator) {
                return exec.operator_digest(operator);
            }
        }
        None
    }

    fn execute(&self, ctx: &StepContext<'_>) -> Result<StepResult, String> {
        for exec in &self.executors {
            if exec.supports(&ctx.step.operator) {
                return exec.execute(ctx);
            }
        }
        Err(format!(
            "step `{}`: no executor registered for operator `{}`",
            ctx.step.id, ctx.step.operator
        ))
    }
}

pub(crate) struct WorkflowRunOptions<'a> {
    pub out_dir: Option<&'a Path>,
    pub base_dir: Option<&'a Path>,
    pub resume_from: Option<&'a Path>,
    pub raw_source: Option<&'a str>,
    pub canonical_doc: Option<&'a Node>,
    pub offline: bool,
}

pub(crate) struct WorkflowRunResult {
    pub summary: Node,
    pub refused: bool,
    pub reused_steps: usize,
}

pub(crate) fn safe_step_filename(step_id: &str) -> String {
    step_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn canonicalize_node(node: &Node) -> Node {
    match node {
        Node::Map(m) => {
            let mut sorted: BTreeMap<&str, Node> = BTreeMap::new();
            for (k, v) in m {
                sorted.insert(k.as_str(), canonicalize_node(v));
            }
            let mut out = Map::new();
            for (k, v) in sorted {
                out.insert(k, v);
            }
            Node::Map(out)
        }
        Node::List(items) => Node::List(items.iter().map(canonicalize_node).collect()),
        other => other.clone(),
    }
}

pub(crate) fn file_digest(path: &Path) -> Option<String> {
    use std::io::Read;

    if !path.is_file() {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).ok()?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Some(digest.finish().as_ref().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn external_inputs(ctx: &StepContext<'_>) -> Option<BTreeMap<PathBuf, String>> {
    if ctx.is_single_step && ["from-record", "input"].iter().any(|key| ctx.args.flag(key).is_some()) {
        return None;
    }
    let mut paths = BTreeMap::new();
    let settings = &ctx.step.settings;
    let merge_paths = settings.get("paths").and_then(Node::as_list).unwrap_or_default();
    for raw in ctx.inputs.iter().map(|(_, value)| value).chain(settings.get("path")).chain(merge_paths) {
        if let Some(raw) = raw.as_str() {
            if raw.contains("://") {
                return None;
            }
            let path = resolve_rel(raw, ctx.base_dir);
            if path.exists() {
                paths.insert(path.clone(), file_digest(&path)?);
            }
        }
    }
    Some(paths)
}

fn compute_step_fingerprint(
    ctx: &StepContext<'_>,
    executor: &dyn OperatorExecutor,
    build: Option<&str>,
    paths: Option<&BTreeMap<PathBuf, String>>,
) -> Option<String> {
    let mut fp_doc = Map::new();
    fp_doc.insert("build", Node::Str(build?.to_string()));
    fp_doc.insert("operator", Node::Str(ctx.step.operator.clone()));
    if let Some(ext_digest) = executor.operator_digest(&ctx.step.operator) {
        fp_doc.insert("external_digest", Node::Str(ext_digest?));
    }
    fp_doc.insert("offline", Node::Bool(ctx.offline));
    fp_doc.insert("settings", canonicalize_node(&Node::Map(ctx.step.settings.clone())));
    fp_doc.insert("inputs", canonicalize_node(&Node::Map(ctx.inputs.clone())));
    fp_doc.insert(
        "files",
        Node::List(paths?.iter().map(|(path, sha)| {
            Node::List(vec![Node::Str(path.to_string_lossy().into_owned()), Node::Str(sha.clone())])
        }).collect()),
    );
    let serialized = json::to_string(&Node::Map(fp_doc), false);
    Some(sha256_hex(serialized.as_bytes()))
}

fn reusable_artifact(ctx: &StepContext<'_>, cached: &CachedStep) -> bool {
    if !matches!(ctx.step.operator.as_str(), "code/spdata_write" | "spdata_write") {
        return true;
    }
    let Some(artifact) = cached.result.outputs.get("artifact") else {
        return false;
    };
    let Some(expected) = artifact.get("sha256").and_then(Node::as_str) else {
        return false;
    };
    let requested = write_output_path(ctx);
    let previous = artifact.get("path").and_then(Node::as_str).map(Path::new);
    previous.is_some_and(|path| {
        requested == path && file_digest(&requested).as_deref() == Some(expected)
    })
}

pub(crate) fn recorded_workflow_base(dir: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(dir.join("workflow_record.jsonld")).ok()?;
    let record = json::parse(&text).ok()?;
    let path = PathBuf::from(record.get("input_base_dir")?.as_str()?);
    path.is_absolute().then_some(path)
}

struct CachedStep {
    fingerprint: String,
    result: StepResult,
}

fn load_resume_cache(dir: &Path) -> Result<BTreeMap<String, CachedStep>, String> {
    let rec_path = dir.join("workflow_record.jsonld");
    let text = std::fs::read_to_string(&rec_path)
        .map_err(|e| format!("--resume-from {}: {e}", rec_path.display()))?;
    let root = json::parse(&text)
        .map_err(|e| format!("--resume-from {}: {e:?}", rec_path.display()))?;
    let mut cache = BTreeMap::new();
    let Some(steps_map) = root.get("steps").and_then(Node::as_map) else {
        return Ok(cache);
    };
    for (step_id, entry) in steps_map {
        let Some(fp) = entry.get("fingerprint").and_then(Node::as_str) else {
            continue;
        };
        let state = entry
            .get("run_state")
            .and_then(Node::as_str)
            .unwrap_or("unknown");
        if state != "succeeded" {
            continue;
        }
        let Some(record) = entry.get("record").cloned() else {
            continue;
        };
        let outputs = entry
            .get("outputs")
            .and_then(Node::as_map)
            .cloned()
            .unwrap_or_else(|| extract_output_ports_from_record(&record));
        cache.insert(
            step_id.to_string(),
            CachedStep {
                fingerprint: fp.to_string(),
                result: StepResult {
                    record,
                    outputs,
                    refused: false,
                },
            },
        );
    }
    Ok(cache)
}

fn resolve_step_seed_or_value(val: &Node) -> Node {
    val.as_str()
        .and_then(resolve_seed_uri)
        .unwrap_or_else(|| val.clone())
}

pub(crate) fn resolve_seed_uri(uri: &str) -> Option<Node> {
    match uri.trim() {
        "seed:solovev-eq" => Some(build_solovev_seed_equilibrium()),
        "seed:core-profiles" => Some(build_seed_core_profiles()),
        "seed:pf-currents" => Some(build_seed_pf_currents()),
        "seed:ec-launchers" => Some(build_seed_ec_launchers()),
        _ => None,
    }
}

fn build_seed_ion(name: &str, mass_u: f64, z_n: i64, z_ion: f64, density: Vec<f64>) -> Node {
    let mut elem = Map::new();
    elem.insert("a", Node::Float(mass_u));
    elem.insert("z_n", Node::Int(z_n));
    elem.insert("atoms_n", Node::Int(1));

    let mut ion = Map::new();
    ion.insert("name", Node::Str(name.to_string()));
    ion.insert("element", Node::List(vec![Node::Map(elem)]));
    ion.insert("z_ion", Node::Float(z_ion));
    ion.insert("density_thermal", Node::Array(Array::vec_f64(density.clone())));
    ion.insert("density", Node::Array(Array::vec_f64(density)));
    Node::Map(ion)
}

/// Built-in 1D D-T core kinetic profiles on the same 33-point normalized flux grid
/// as `seed:solovev-eq`, enabling out-of-the-box H&CD, transport, bootstrap, and core-edge runs.
pub(crate) fn build_seed_core_profiles() -> Node {
    const N: usize = 33;
    const EV_TO_J: f64 = 1.602_176_634e-19;
    let mut psin = Vec::with_capacity(N);
    let mut rho_norm = Vec::with_capacity(N);
    let mut rho = Vec::with_capacity(N);
    let mut psi = Vec::with_capacity(N);
    let mut q = Vec::with_capacity(N);
    let mut ne = Vec::with_capacity(N);
    let mut te = Vec::with_capacity(N);
    let mut ti = Vec::with_capacity(N);
    let mut zeff = Vec::with_capacity(N);
    let mut omega = Vec::with_capacity(N);
    let mut nd = Vec::with_capacity(N);
    let mut nt = Vec::with_capacity(N);
    let mut ni_tot = Vec::with_capacity(N);
    let mut p_th = Vec::with_capacity(N);

    for i in 0..N {
        let x = i as f64 / (N - 1) as f64;
        let rn = x.sqrt();
        let ne_val = 6.0e19 * (0.2 + 0.8 * (1.0 - x).powf(1.2));
        let te_val = 3500.0 * (0.08 + 0.92 * (1.0 - x).powf(1.4));
        let ti_val = 3200.0 * (0.08 + 0.92 * (1.0 - x).powf(1.4));
        let nd_val = 0.45 * ne_val;
        let nt_val = 0.45 * ne_val;
        let ni_val = nd_val + nt_val;

        psin.push(x);
        rho_norm.push(rn);
        rho.push(0.55 * rn);
        psi.push(-0.35 * (1.0 - x));
        q.push(1.05 + 2.4 * x * x);
        ne.push(ne_val);
        te.push(te_val);
        ti.push(ti_val);
        zeff.push(1.6);
        omega.push(3.0e4 * (1.0 - x));
        nd.push(nd_val);
        nt.push(nt_val);
        ni_tot.push(ni_val);
        p_th.push(EV_TO_J * (ne_val * te_val + ni_val * ti_val));
    }

    let mut grid = Map::new();
    grid.insert("psi_norm", Node::Array(Array::vec_f64(psin)));
    grid.insert("rho_tor_norm", Node::Array(Array::vec_f64(rho_norm)));
    grid.insert("rho_tor", Node::Array(Array::vec_f64(rho)));
    grid.insert("psi", Node::Array(Array::vec_f64(psi)));

    let mut electrons = Map::new();
    electrons.insert("density", Node::Array(Array::vec_f64(ne)));
    electrons.insert("temperature", Node::Array(Array::vec_f64(te)));

    let mut p1d = Map::new();
    p1d.insert("grid", Node::Map(grid));
    p1d.insert("q", Node::Array(Array::vec_f64(q)));
    p1d.insert("electrons", Node::Map(electrons));
    p1d.insert("t_i_average", Node::Array(Array::vec_f64(ti)));
    p1d.insert("pressure_thermal", Node::Array(Array::vec_f64(p_th)));
    p1d.insert("zeff", Node::Array(Array::vec_f64(zeff)));
    p1d.insert("rotation_frequency_tor_sonic", Node::Array(Array::vec_f64(omega)));
    p1d.insert("n_i_thermal_total", Node::Array(Array::vec_f64(ni_tot)));
    p1d.insert(
        "ion",
        Node::List(vec![
            build_seed_ion("D", 2.0, 1, 1.0, nd),
            build_seed_ion("T", 3.0, 1, 1.0, nt),
        ]),
    );

    let mut vtf = Map::new();
    vtf.insert("r0", Node::Float(1.8));
    vtf.insert("b0", Node::Array(Array::vec_f64(vec![2.0])));

    let mut doc = Map::new();
    doc.insert("@type", Node::Str("fyo:core_profiles".to_string()));
    doc.insert("time", Node::Array(Array::vec_f64(vec![0.0])));
    doc.insert("vacuum_toroidal_field", Node::Map(vtf));
    doc.insert("profiles_1d", Node::List(vec![Node::Map(p1d)]));
    Node::Map(doc)
}

/// Built-in 14-channel PF ampere-turn seed matching `generic-d` PF coils.
pub(crate) fn build_seed_pf_currents() -> Node {
    let aturns = vec![
        2.5e5, 2.0e5, 1.5e5, 1.5e5, -1.8e5, -2.5e5, -3.0e5,
        -2.5e5, -1.8e5, 1.5e5, 1.5e5, 2.0e5, -1.2e5, -1.2e5,
    ];
    let mut doc = Map::new();
    doc.insert("@type", Node::Str("fyo:discharge".to_string()));
    doc.insert("fylite:channel_aturns", Node::Array(Array::vec_f64(aturns)));
    Node::Map(doc)
}

/// Built-in 110 GHz X-mode ECRH launcher aligned to `seed:solovev-eq` (`r0=1.8 m, b0=2.0 T`).
pub(crate) fn build_seed_ec_launchers() -> Node {
    let mut freq = Map::new();
    freq.insert("data", Node::Float(110.0e9));

    let mut power = Map::new();
    power.insert("data", Node::Float(1.0e6));

    let mut pos = Map::new();
    pos.insert("r", Node::Float(2.28));
    pos.insert("z", Node::Float(0.0));

    let mut beam = Map::new();
    beam.insert("name", Node::Str("EC1".to_string()));
    beam.insert("frequency", Node::Map(freq));
    beam.insert("power_launched", Node::Map(power));
    beam.insert("launching_position", Node::Map(pos));
    beam.insert("steering_angle_pol", Node::Array(Array::vec_f64(vec![0.0])));
    beam.insert("steering_angle_tor", Node::Array(Array::vec_f64(vec![0.25])));
    beam.insert("mode", Node::Float(-1.0));

    let mut doc = Map::new();
    doc.insert("@type", Node::Str("fyo:ec_launchers".to_string()));
    doc.insert("beam", Node::List(vec![Node::Map(beam)]));
    Node::Map(doc)
}

pub(crate) fn build_solovev_seed_equilibrium() -> Node {
    let (r0, e1, e3, b0) = (1.8_f64, 1.0_f64, 1.0_f64, 2.0_f64);
    let e2 = (4.0 * e1 * r0 * r0 / (1.7 * 1.7) - e3) / (r0 * r0);
    let pc = e1 * (2.25 * 2.25 - r0 * r0).powi(2);
    let psi_fn =
        |r: f64, z: f64| pc - e1 * (r * r - r0 * r0).powi(2) - e2 * r * r * z * z - e3 * z * z;

    let n_out = 720usize;
    let mut r_outline = Vec::with_capacity(n_out);
    let mut z_outline = Vec::with_capacity(n_out);
    for i in 0..n_out {
        let th = 2.0 * std::f64::consts::PI * (i as f64) / (n_out as f64);
        let (c, s) = (th.cos(), th.sin());
        let (mut lo, mut hi) = (0.0_f64, 1.5_f64);
        for _ in 0..64 {
            let mid = 0.5 * (lo + hi);
            if psi_fn(r0 + mid * c, mid * s) > 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let rad = 0.5 * (lo + hi);
        r_outline.push(r0 + rad * c);
        z_outline.push(rad * s);
    }

    let (nr, nz) = (33usize, 33usize);
    let (r_min, r_max) = (1.05_f64, 2.40_f64);
    let (z_min, z_max) = (-1.13_f64, 1.13_f64);
    let grid_r: Vec<f64> = (0..nr)
        .map(|i| r_min + (r_max - r_min) * (i as f64) / ((nr - 1) as f64))
        .collect();
    let grid_z: Vec<f64> = (0..nz)
        .map(|j| z_min + (z_max - z_min) * (j as f64) / ((nz - 1) as f64))
        .collect();
    let mut psi_flat = Vec::with_capacity(nr * nz);
    for &r in &grid_r {
        for &z in &grid_z {
            psi_flat.push(psi_fn(r, z));
        }
    }

    let pi = std::f64::consts::PI;
    let mu0 = 4.0e-7 * pi;
    let pp = (8.0 * e1 + 2.0 * e2) / (4.0 * pi * pi * mu0);
    let ff = 2.0 * e3 / (4.0 * pi * pi);
    let q0 = ((r0 * b0).powi(2) + 2.0 * ff * pc).sqrt() * pi
        / (r0 * (4.0 * e1 * r0 * r0 * (e2 * r0 * r0 + e3)).sqrt());

    let n_prof = 33usize;
    let mut psin_1d = Vec::with_capacity(n_prof);
    let mut pres = Vec::with_capacity(n_prof);
    let mut fpol = Vec::with_capacity(n_prof);
    let mut pprime = Vec::with_capacity(n_prof);
    let mut ffprim = Vec::with_capacity(n_prof);
    let mut q_prof = Vec::with_capacity(n_prof);
    for i in 0..n_prof {
        let psin = (i as f64) / ((n_prof - 1) as f64);
        let one_minus = 1.0 - psin;
        psin_1d.push(psin);
        pres.push(pp * pc * one_minus);
        fpol.push(((r0 * b0).powi(2) + 2.0 * ff * pc * one_minus).sqrt());
        pprime.push(pp);
        ffprim.push(ff);
        q_prof.push(q0 * (1.0 + 0.35 * psin * psin));
    }

    let mut ts0 = Map::new();
    ts0.insert("time", Node::Float(0.0));
    let mut outline = Map::new();
    outline.insert("r", Node::Array(Array::vec_f64(r_outline)));
    outline.insert("z", Node::Array(Array::vec_f64(z_outline)));
    let mut boundary = Map::new();
    boundary.insert("outline", Node::Map(outline));
    ts0.insert("boundary", Node::Map(boundary));

    let mut p1d = Map::new();
    p1d.insert("psi_norm", Node::Array(Array::vec_f64(psin_1d)));
    p1d.insert("pressure", Node::Array(Array::vec_f64(pres)));
    p1d.insert("f", Node::Array(Array::vec_f64(fpol)));
    p1d.insert("dpressure_dpsi", Node::Array(Array::vec_f64(pprime)));
    p1d.insert("f_df_dpsi", Node::Array(Array::vec_f64(ffprim)));
    p1d.insert("q", Node::Array(Array::vec_f64(q_prof)));
    ts0.insert("profiles_1d", Node::Map(p1d));

    let mut grid = Map::new();
    grid.insert("dim1", Node::Array(Array::vec_f64(grid_r)));
    grid.insert("dim2", Node::Array(Array::vec_f64(grid_z)));
    let mut p2d_entry = Map::new();
    p2d_entry.insert("grid", Node::Map(grid));
    p2d_entry.insert(
        "psi",
        Node::Array(Array {
            shape: vec![nr, nz],
            data: ArrayData::F64(psi_flat),
        }),
    );
    ts0.insert("profiles_2d", Node::List(vec![Node::Map(p2d_entry)]));

    let mut gq = Map::new();
    gq.insert("ip", Node::Float(3_452_667.0));
    gq.insert("psi_axis", Node::Float(pc));
    gq.insert("psi_boundary", Node::Float(0.0));
    gq.insert("q_axis", Node::Float(q0));
    gq.insert("q_95", Node::Float(q0 * 1.31));
    let mut axis = Map::new();
    axis.insert("r", Node::Float(r0));
    axis.insert("z", Node::Float(0.0));
    gq.insert("magnetic_axis", Node::Map(axis));
    ts0.insert("global_quantities", Node::Map(gq));

    let mut doc = Map::new();
    doc.insert("@type", Node::Str("fyo:equilibrium".to_string()));
    doc.insert("fylite:psi_convention", Node::Int(17));
    let mut ids_props = Map::new();
    ids_props.insert("homogeneous_time", Node::Int(1));
    doc.insert("ids_properties", Node::Map(ids_props));
    doc.insert("time", Node::Array(Array::vec_f64(vec![0.0])));
    let mut vtf = Map::new();
    vtf.insert("r0", Node::Float(r0));
    vtf.insert("b0", Node::Float(b0));
    doc.insert("vacuum_toroidal_field", Node::Map(vtf));
    doc.insert("time_slice", Node::List(vec![Node::Map(ts0)]));
    Node::Map(doc)
}

fn wire_step_inputs(
    wf: &WorkflowGraph,
    step: &WorkflowStep,
    results_by_step: &BTreeMap<String, StepResult>,
) -> Result<Map, String> {
    let mut inputs = Map::new();
    for (k, v) in &step.inputs {
        inputs.insert(k.to_string(), resolve_step_seed_or_value(v));
    }
    for edge in wf.edges.iter().filter(|e| e.target == step.id) {
        let upstream = results_by_step.get(&edge.source).ok_or_else(|| {
            format!("missing upstream output `{}` before `{}`", edge.source, step.id)
        })?;
        if upstream.refused {
            let cond = edge.condition.as_deref().unwrap_or("");
            if edge.predicate == FLOWS_TO || matches!(cond, "converged" | "succeeded") {
                return Err(format!(
                    "upstream step `{}` refused; cannot satisfy edge to `{}`",
                    edge.source, step.id
                ));
            }
        }
        if edge.predicate == FLOWS_TO {
            let from_port = edge.from_port.as_deref().unwrap_or("");
            let to_port = edge.to_port.as_deref().unwrap_or("");
            let payload = if from_port == "record" {
                upstream.record.clone()
            } else if from_port == "documents" {
                upstream
                    .outputs
                    .get("documents")
                    .or_else(|| upstream.record.get("documents"))
                    .cloned()
                    .unwrap_or_else(|| Node::Map(upstream.outputs.clone()))
            } else {
                upstream
                    .outputs
                    .get(from_port)
                    .or_else(|| upstream.record.get(&format!("documents/{from_port}")))
                    .or_else(|| upstream.record.get(from_port))
                    .cloned()
                    .ok_or_else(|| {
                        format!(
                            "upstream step `{}` produced no port `{from_port}` for `{}` -> `{to_port}`",
                            edge.source, step.id
                        )
                    })?
            };
            inputs.insert(to_port.to_string(), payload);
        }
    }
    Ok(inputs)
}

pub(crate) fn run_workflow_graph(
    wf: &WorkflowGraph,
    executor: &dyn OperatorExecutor,
    args: &Args,
    opts: &WorkflowRunOptions<'_>,
) -> Result<WorkflowRunResult, String> {
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let input_base = opts.base_dir.map_or_else(|| cwd.clone(), |base| cwd.join(base));
    static BUILD_DIGEST: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let build = if opts.out_dir.is_some() || opts.resume_from.is_some() {
        BUILD_DIGEST.get_or_init(|| std::env::current_exe().ok().and_then(|path| file_digest(&path))).as_deref()
    } else {
        None
    };
    let resume_cache = match opts.resume_from {
        Some(dir) => load_resume_cache(dir)?,
        None => BTreeMap::new(),
    };

    if let Some(dir) = opts.out_dir {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let wf_doc = opts
            .canonical_doc
            .cloned()
            .unwrap_or_else(|| workflow_graph::emit_workflow_graph(wf));
        write_text_file(
            &dir.join("workflow.jsonld"),
            &(json::to_string(&wf_doc, true) + "\n"),
        );
        if let Some(raw) = opts.raw_source {
            write_text_file(&dir.join("input_spec.txt"), raw);
            write_text_file(
                &dir.join("input_spec.sha256"),
                &format!("{}\n", sha256_hex(raw.as_bytes())),
            );
        }
    }

    let step_map: BTreeMap<&str, &WorkflowStep> =
        wf.steps.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut results_by_step: BTreeMap<String, StepResult> = BTreeMap::new();
    let mut step_records_map = Map::new();
    let mut any_refused = false;
    let mut reused_steps = 0usize;
    let is_single_step = wf.steps.len() == 1;
    let mut progress: BTreeMap<&str, &str> =
        wf.topo_order.iter().map(|id| (id.as_str(), "queued")).collect();
    let write_progress = |progress: &BTreeMap<&str, &str>| -> Result<(), String> {
        if let Some(dir) = opts.out_dir {
            write_text_atomic(
                &dir.join(".workflow-steps.json"),
                &serde_json::to_string(progress).map_err(|e| e.to_string())?,
            )?;
        }
        Ok(())
    };

    for step_id in &wf.topo_order {
        let step = step_map
            .get(step_id.as_str())
            .ok_or_else(|| format!("missing workflow step `{step_id}`"))?;
        progress.insert(step_id, "running");
        write_progress(&progress)?;
        let resolve = || wire_step_inputs(wf, step, &results_by_step);
        let resolved_inputs = resolve().map_err(|error| {
            progress.insert(step_id, "failed");
            let _ = write_progress(&progress);
            error
        })?;
        let ctx = StepContext {
            workflow_id: wf.id.as_deref(),
            step,
            inputs: &resolved_inputs,
            out_dir: opts.out_dir,
            base_dir: Some(&input_base),
            offline: opts.offline,
            is_single_step,
            args,
        };
        let paths = build.and_then(|_| external_inputs(&ctx));
        let mut fp = compute_step_fingerprint(&ctx, executor, build, paths.as_ref());
        let cached = resume_cache.get(step_id).filter(|cached| {
            fp.as_deref() == Some(cached.fingerprint.as_str()) && reusable_artifact(&ctx, cached)
        });
        let (res, reused) = if let Some(cached) = cached {
            reused_steps += 1;
            (cached.result.clone(), true)
        } else {
            let result = executor.execute(&ctx).map_err(|error| {
                progress.insert(step_id, "failed");
                let _ = write_progress(&progress);
                error
            })?;
            // A changed input observed during execution must not seed the cache.
            if paths.as_ref().is_some_and(|paths| {
                !paths.is_empty() && external_inputs(&ctx).as_ref() != Some(paths)
            }) {
                fp = None;
            }
            (result, false)
        };

        if res.refused {
            any_refused = true;
        }

        if let Some(dir) = opts.out_dir {
            let safe_name = safe_step_filename(step_id);
            let step_file = dir.join("steps").join(format!("{safe_name}.jsonld"));
            write_text_file(
                &step_file,
                &(json::to_string(&res.record, true) + "\n"),
            );
            if is_single_step {
                write_text_file(
                    &dir.join("record.jsonld"),
                    &(json::to_string(&res.record, true) + "\n"),
                );
            }
        }

        let mut summary_entry = Map::new();
        summary_entry.insert("operator", Node::Str(step.operator.clone()));
        summary_entry.insert(
            "run_state",
            Node::Str(if res.refused { "rejected" } else { "succeeded" }.to_string()),
        );
        if let Some(fp) = fp {
            summary_entry.insert("fingerprint", Node::Str(fp));
        }
        summary_entry.insert("reused", Node::Bool(reused));
        summary_entry.insert("outputs", Node::Map(res.outputs.clone()));
        summary_entry.insert("record", res.record.clone());
        step_records_map.insert(step_id.as_str(), Node::Map(summary_entry));
        progress.insert(step_id, if res.refused { "failed" } else { "succeeded" });
        write_progress(&progress)?;
        results_by_step.insert(step_id.clone(), res);
    }

    let mut summary = Map::new();
    summary.insert("@context", wf.context.clone());
    summary.insert("@type", Node::Str(INVOCATION_RECORD_TYPE.to_string()));
    if let Some(ref id) = wf.id {
        summary.insert("workflow_id", Node::Str(id.clone()));
    }
    summary.insert(
        "input_base_dir",
        Node::Str(input_base.to_string_lossy().into_owned()),
    );
    summary.insert(
        "topo_order",
        Node::List(wf.topo_order.iter().cloned().map(Node::Str).collect()),
    );
    summary.insert(
        "run_state",
        Node::Str(if any_refused { "rejected" } else { "succeeded" }.to_string()),
    );
    summary.insert("reused_steps", Node::Int(reused_steps as i64));
    summary.insert("steps", Node::Map(step_records_map));

    let summary_node = Node::Map(summary);
    if let Some(dir) = opts.out_dir {
        write_text_atomic(
            &dir.join("workflow_record.jsonld"),
            &(json::to_string(&summary_node, true) + "\n"),
        )?;
    }

    Ok(WorkflowRunResult {
        summary: summary_node,
        refused: any_refused,
        reused_steps,
    })
}

// ───────────────────────────── Executors ─────────────────────────────

fn write_text_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension(format!(
        "tmp-{}-{}",
        std::process::id(),
        path.file_name().and_then(|s| s.to_str()).unwrap_or("out")
    ));
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{} -> {}: {e}", tmp.display(), path.display()))
}

#[cfg(feature = "builtin-kernel")]
fn ensure_device_identity(device_doc: &mut Node, fallback_name: &str) {
    if let Node::Map(ref mut m) = device_doc {
        let has_id = m
            .get("@id")
            .or_else(|| m.get("id"))
            .and_then(Node::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        if !has_id {
            m.insert("@id", Node::Str(format!("urn:fylite:device:{fallback_name}")));
        }
    }
}

#[cfg(feature = "builtin-kernel")]
fn resolve_universal_input_value(val: &Node, base_dir: Option<&Path>) -> Node {
    if let Some(path_str) = val.as_str() {
        if let Some(seed_doc) = resolve_seed_uri(path_str) {
            return seed_doc;
        }
        let path = match base_dir {
            Some(bd) if Path::new(path_str).is_relative() => bd.join(path_str),
            _ => PathBuf::from(path_str),
        };
        if let Some(doc) = crate::data_ops::read_raw_path(&path) {
            return doc;
        }
    }
    val.clone()
}

#[cfg(feature = "builtin-kernel")]
fn execute_universal_pulse(ctx: &StepContext<'_>) -> Result<StepResult, String> {
    let (mut device_doc, device_name) = match ctx.inputs.get("device") {
        Some(node) if node.as_map().is_some() => {
            let name = node
                .get("@id")
                .or_else(|| node.get("id"))
                .and_then(Node::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("generic-d")
                .to_string();
            (node.clone(), name)
        }
        other => {
            let raw_spec = other
                .and_then(Node::as_str)
                .or_else(|| ctx.args.flag("device"))
                .unwrap_or("generic-d");
            let resolved_path = ctx
                .base_dir
                .map(|bd| bd.join(raw_spec))
                .filter(|p| p.is_file());
            let (_src, doc) = if let Some(ref p) = resolved_path {
                let path_str = p.to_string_lossy();
                crate::cli::validate::load_device_node(&path_str)?
            } else {
                crate::cli::validate::load_device_node(raw_spec)?
            };
            (doc, raw_spec.to_string())
        }
    };
    ensure_device_identity(&mut device_doc, &device_name);

    let has_prebound_pulse = ctx.inputs.contains_key("pulse_schedule")
        && (ctx.inputs.contains_key("universal_launch") || ctx.inputs.contains_key("fast_launch"));

    let (tree, plan_doc_to_write) = if has_prebound_pulse {
        let mut inputs_map = Map::new();
        inputs_map.insert("device", device_doc);
        for (port, val) in ctx.inputs {
            if port != "device" {
                inputs_map.insert(
                    port.as_str(),
                    resolve_universal_input_value(val, ctx.base_dir),
                );
            }
        }
        let mut root = Map::new();
        root.insert("inputs", Node::Map(inputs_map));
        let tree_node = Node::Map(root);
        (tree_node.clone(), tree_node)
    } else {
        let tier = ctx
            .step
            .settings
            .get("tier")
            .and_then(Node::as_str)
            .unwrap_or("normal")
            .trim();
        let mode = match tier {
            "fast" => crate::l1_config::Mode::ZeroDDesign,
            "normal" => crate::l1_config::Mode::OneFiveDEvolve,
            other => {
                return Err(format!(
                    "step `{}` (`universal_pulse`): unsupported tier `{other}`; expected `fast` or `normal`",
                    ctx.step.id
                ));
            }
        };
        let cfg = crate::l1_config::default_for_mode(mode, Some(&device_name));
        let l1_plan = crate::l1_config::compile_to_plan_node(&cfg, &device_doc)?;
        let mut inputs_map = Map::new();
        if let Some(bindings) = l1_plan.get("inputs").and_then(Node::as_list) {
            for binding in bindings {
                let Some(port_name) = binding
                    .get("binds_port")
                    .and_then(|p| p.get("port_name"))
                    .and_then(Node::as_str)
                else {
                    continue;
                };
                if let Some(bound_to) = binding.get("bound_to") {
                    inputs_map.insert(port_name.to_string(), bound_to.clone());
                }
            }
        }
        for (port, val) in ctx.inputs {
            if port != "device" {
                inputs_map.insert(
                    port.as_str(),
                    resolve_universal_input_value(val, ctx.base_dir),
                );
            }
        }
        let mut root = Map::new();
        root.insert("inputs", Node::Map(inputs_map));
        (Node::Map(root), l1_plan)
    };

    if let Some(dir) = ctx.out_dir {
        let plan_text = json::to_string(&plan_doc_to_write, true);
        if ctx.is_single_step {
            write_text_file(&dir.join("plan.jsonld"), &(plan_text + "\n"));
        } else {
            let pfile = dir
                .join("steps")
                .join(format!("{}.plan.jsonld", safe_step_filename(&ctx.step.id)));
            write_text_file(&pfile, &(plan_text + "\n"));
        }
    }

    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let (step_record_dir, temp_cleanup): (PathBuf, Option<PathBuf>) = if let Some(dir) = ctx.out_dir {
        let target = if ctx.is_single_step {
            dir.to_path_buf()
        } else {
            dir.join("steps").join(safe_step_filename(&ctx.step.id))
        };
        std::fs::create_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))?;
        (target, None)
    } else {
        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let target = std::env::temp_dir()
            .join(format!("fy-wf-universal-{}-{}", std::process::id(), seq));
        std::fs::create_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))?;
        (target.clone(), Some(target))
    };

    let fingerprint = std::env::current_exe()
        .ok()
        .and_then(|exe| crate::pulse_snapshot::executable_fingerprint(&exe).ok())
        .unwrap_or_else(|| sha256_hex(b"workflow-native"));

    let run_res = crate::pulse_snapshot::run_bound_universal(
        &tree,
        &step_record_dir,
        &format!("workflow/{}", ctx.step.id),
        &fingerprint,
        crate::pulse_snapshot::DEFAULT_INTERVAL,
        None,
    );
    if let Some(ref tmp) = temp_cleanup {
        let _ = std::fs::remove_dir_all(tmp);
    }
    let (outcome, _raw) = run_res.map_err(|e| {
        format!(
            "step `{}` (`universal_pulse`): [{}] {}",
            ctx.step.id, e.code, e.message
        )
    })?;

    let mut outputs = Map::new();
    for (name, unit, value) in &outcome.facts {
        let mut qv = Map::new();
        qv.insert("@type", Node::Str("spo:QuantityValue".to_string()));
        qv.insert("numeric_value", Node::Float(*value));
        qv.insert("has_unit", Node::Str(unit.clone()));
        outputs.insert(name.as_str(), Node::Map(qv));
    }

    let mut step_record = Map::new();
    step_record.insert("@type", Node::Str("spo:ExecutionRecord".to_string()));
    step_record.insert("run_state", Node::Str("succeeded".to_string()));
    let mut exec_code = Map::new();
    exec_code.insert("id", Node::Str("code/universal_pulse".to_string()));
    step_record.insert("executed_code", Node::Map(exec_code));
    if let Some(rec) = outcome.record.clone() {
        outputs.insert("entry", rec.clone());
        step_record.insert("record", rec);
    }

    Ok(StepResult {
        record: Node::Map(step_record),
        outputs,
        refused: false,
    })
}

#[cfg(feature = "builtin-kernel")]
pub(crate) struct KernelExecutor;

#[cfg(feature = "builtin-kernel")]
impl OperatorExecutor for KernelExecutor {
    fn supports(&self, operator: &str) -> bool {
        let clean = operator.strip_prefix("code/").unwrap_or(operator).trim();
        find_module(clean).is_some() || fy_kernel::fyo::CASE_CODES.iter().any(|r| r[0] == clean)
    }

    fn execute(&self, ctx: &StepContext<'_>) -> Result<StepResult, String> {
        let clean_name = ctx
            .step
            .operator
            .strip_prefix("code/")
            .unwrap_or(&ctx.step.operator)
            .trim();
        if clean_name == "universal_pulse" {
            return execute_universal_pulse(ctx);
        }
        let settings: Vec<(String, Node)> = ctx
            .step
            .settings
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        let mut inputs = Vec::new();
        for (port, value) in ctx.inputs {
            // The control door consumes keyed numeric slots, while a workflow
            // can bind the controller as one object.
            if clean_name == "vstab" && port == "vertical" {
                if let Some(plant) = value.as_map() {
                    inputs.extend(plant.iter().filter_map(|(key, value)| {
                        key.starts_with("fylite:")
                            .then(|| (format!("vertical/{key}"), value.clone()))
                    }));
                    continue;
                }
            }
            inputs.push((port.to_string(), value.clone()));
        }
        let mut eff_args = if ctx.is_single_step {
            ctx.args.clone()
        } else {
            Args::default()
        };
        // Graph input/settings overrides have already been applied to the step.
        eff_args.open.clear();
        let (_name, _iri, plan_node, base_dir) = build_module_plan_node(
            clean_name,
            &eff_args,
            &settings,
            &inputs,
            &[],
            &[],
            ctx.base_dir,
        )?;
        let plan_text = json::to_string(&plan_node, true);

        if let Some(dir) = ctx.out_dir {
            if ctx.is_single_step {
                write_text_file(&dir.join("plan.jsonld"), &(plan_text.clone() + "\n"));
            } else {
                let pfile = dir
                    .join("steps")
                    .join(format!("{}.plan.jsonld", safe_step_filename(&ctx.step.id)));
                write_text_file(&pfile, &(plan_text.clone() + "\n"));
            }
        }

        let run = case::run_json(&plan_text, base_dir.as_deref(), None)
            .map_err(|e| format!("step `{}` (`{clean_name}`): [{}] {}", ctx.step.id, e.code, e.message))?;
        let record = json::parse(&run.record_json)
            .unwrap_or_else(|_| Node::Str(run.record_json.clone()));
        let mut outputs = extract_output_ports_from_record(&record);
        maybe_promote_ids_ports(ctx.inputs, &mut outputs);
        Ok(StepResult {
            record,
            outputs,
            refused: run.refused,
        })
    }
}

#[cfg(any(feature = "builtin-kernel", test))]
fn node_to_f64_vec(node: &Node) -> Option<Vec<f64>> {
    match node {
        Node::Array(a) => match &a.data {
            ArrayData::F64(v) => Some(v.clone()),
            ArrayData::I64(v) => Some(v.iter().map(|&x| x as f64).collect()),
            _ => None,
        },
        Node::List(items) => {
            let mut out = Vec::new();
            for item in items {
                out.extend(node_to_f64_vec(item)?);
            }
            Some(out)
        }
        Node::Float(x) => Some(vec![*x]),
        Node::Int(x) => Some(vec![*x as f64]),
        _ => None,
    }
}

#[cfg(any(feature = "builtin-kernel", test))]
fn maybe_promote_discharge_port(outputs: &mut Map) {
    if outputs.contains_key("discharge") {
        return;
    }
    let Some(aturns) = outputs
        .get("entry")
        .and_then(Node::as_map)
        .and_then(|entry| entry.get("aturns"))
        .and_then(|n| n.get("data").or(Some(n)))
        .and_then(node_to_f64_vec)
    else {
        return;
    };
    let mut disc = Map::new();
    disc.insert("@type", Node::Str("fyo:discharge".to_string()));
    disc.insert("fylite:channel_aturns", Node::Array(Array::vec_f64(aturns)));
    outputs.insert("discharge", Node::Map(disc));
}

#[cfg(any(feature = "builtin-kernel", test))]
fn maybe_promote_ids_ports(inputs: &Map, outputs: &mut Map) {
    maybe_promote_discharge_port(outputs);
    maybe_promote_equilibrium_port(inputs, outputs);
}

#[cfg(any(feature = "builtin-kernel", test))]
fn maybe_promote_equilibrium_port(inputs: &Map, outputs: &mut Map) {
    if outputs.contains_key("equilibrium") {
        return;
    }
    let Some(entry_fields) = outputs.get("entry").and_then(Node::as_map) else {
        return;
    };
    let field_vec = |key: &str| -> Option<Vec<f64>> {
        entry_fields
            .get(key)
            .and_then(|n| n.get("data").or(Some(n)))
            .and_then(node_to_f64_vec)
    };
    let Some(grid_r) = field_vec("grid_r") else {
        return;
    };
    let Some(grid_z) = field_vec("grid_z") else {
        return;
    };
    let Some(psi_flat) = field_vec("psi") else {
        return;
    };
    let (nr, nz) = (grid_r.len(), grid_z.len());
    if nr == 0 || nz == 0 || psi_flat.len() != nr * nz {
        return;
    }

    let fact_f64 = |key: &str| -> Option<f64> {
        outputs
            .get(key)
            .and_then(|n| n.get("numeric_value").or(Some(n)))
            .and_then(Node::as_f64)
            .filter(|v| v.is_finite())
    };

    let boundary_r = field_vec("boundary_r").or_else(|| field_vec("limiter_r"));
    let boundary_z = field_vec("boundary_z").or_else(|| field_vec("limiter_z"));
    let r0 = inputs
        .get("equilibrium")
        .and_then(|eq| eq.walk("vacuum_toroidal_field/r0", true))
        .and_then(Node::as_f64)
        .filter(|v| v.is_finite())
        .or_else(|| {
            boundary_r.as_ref().and_then(|br| {
                let mut lo = f64::INFINITY;
                let mut hi = f64::NEG_INFINITY;
                for &v in br {
                    if v.is_finite() {
                        lo = lo.min(v);
                        hi = hi.max(v);
                    }
                }
                (lo.is_finite() && hi.is_finite()).then_some(0.5 * (lo + hi))
            })
        })
        .or_else(|| fact_f64("axis_r"));
    let b0 = inputs
        .get("equilibrium")
        .and_then(|eq| eq.walk("vacuum_toroidal_field/b0", true))
        .and_then(Node::as_f64)
        .filter(|v| v.is_finite())
        .or_else(|| {
            fact_f64("f_edge")
                .zip(r0)
                .and_then(|(f_edge, r)| (r.abs() > 0.0).then_some(f_edge / r))
        });

    let mut ts0 = Map::new();
    ts0.insert("time", Node::Float(0.0));

    if let (Some(br), Some(bz)) = (boundary_r, boundary_z) {
        let mut outline = Map::new();
        outline.insert("r", Node::Array(Array::vec_f64(br)));
        outline.insert("z", Node::Array(Array::vec_f64(bz)));
        let mut boundary = Map::new();
        boundary.insert("outline", Node::Map(outline));
        ts0.insert("boundary", Node::Map(boundary));
    }

    let mut p1d = Map::new();
    for (src, dst) in [
        ("psin_1d", "psi_norm"),
        ("pres", "pressure"),
        ("fpol", "f"),
        ("pprime", "dpressure_dpsi"),
        ("ffprim", "f_df_dpsi"),
        ("q", "q"),
        ("q_x", "fylite:q_psi_norm"),
    ] {
        if let Some(vals) = field_vec(src) {
            p1d.insert(dst, Node::Array(Array::vec_f64(vals)));
        }
    }
    if !p1d.is_empty() {
        ts0.insert("profiles_1d", Node::Map(p1d));
    }

    let mut grid = Map::new();
    grid.insert("dim1", Node::Array(Array::vec_f64(grid_r)));
    grid.insert("dim2", Node::Array(Array::vec_f64(grid_z)));
    let mut p2d_entry = Map::new();
    p2d_entry.insert("grid", Node::Map(grid));
    p2d_entry.insert(
        "psi",
        Node::Array(Array {
            shape: vec![nr, nz],
            data: ArrayData::F64(psi_flat),
        }),
    );
    ts0.insert("profiles_2d", Node::List(vec![Node::Map(p2d_entry)]));

    let mut gq = Map::new();
    for (src, dst) in [
        ("ip", "ip"),
        ("psi_axis", "psi_axis"),
        ("psi_bnd", "psi_boundary"),
        ("q0", "q_axis"),
        ("q95", "q_95"),
        ("beta_p", "beta_pol"),
        ("beta_t", "beta_tor"),
        ("volume", "volume"),
    ] {
        if let Some(v) = fact_f64(src) {
            gq.insert(dst, Node::Float(v));
        }
    }
    if let (Some(ar), Some(az)) = (fact_f64("axis_r"), fact_f64("axis_z")) {
        let mut axis = Map::new();
        axis.insert("r", Node::Float(ar));
        axis.insert("z", Node::Float(az));
        gq.insert("magnetic_axis", Node::Map(axis));
    }
    if !gq.is_empty() {
        ts0.insert("global_quantities", Node::Map(gq));
    }

    let mut doc = Map::new();
    doc.insert("@type", Node::Str("fyo:equilibrium".to_string()));
    doc.insert("fylite:psi_convention", Node::Int(17));
    let mut ids_props = Map::new();
    ids_props.insert("homogeneous_time", Node::Int(1));
    doc.insert("ids_properties", Node::Map(ids_props));
    doc.insert("time", Node::Array(Array::vec_f64(vec![0.0])));
    if r0.is_some() || b0.is_some() {
        let mut vtf = Map::new();
        if let Some(r) = r0 {
            vtf.insert("r0", Node::Float(r));
        }
        if let Some(b) = b0 {
            vtf.insert("b0", Node::Float(b));
        }
        doc.insert("vacuum_toroidal_field", Node::Map(vtf));
    }
    doc.insert("time_slice", Node::List(vec![Node::Map(ts0)]));
    outputs.insert("equilibrium", Node::Map(doc));
}

#[cfg(feature = "diag")]
pub(crate) struct DidaExecutor;

#[cfg(feature = "diag")]
impl OperatorExecutor for DidaExecutor {
    fn supports(&self, operator: &str) -> bool {
        let clean = operator.strip_prefix("code/").unwrap_or(operator).trim();
        matches!(clean, "dida_assimilate" | "dida_reconstruct" | "dida_uq")
    }

    fn execute(&self, ctx: &StepContext<'_>) -> Result<StepResult, String> {
        let clean = ctx
            .step
            .operator
            .strip_prefix("code/")
            .unwrap_or(&ctx.step.operator)
            .trim();
        let code_iri = format!("code/{clean}");

        let mut plan_map = Map::new();
        plan_map.insert("code", Node::Str(code_iri.clone()));
        if !ctx.inputs.is_empty() {
            plan_map.insert("inputs", Node::Map(ctx.inputs.clone()));
        }
        if !ctx.step.settings.is_empty() {
            plan_map.insert("settings", Node::Map(ctx.step.settings.clone()));
        }
        let plan = Node::Map(plan_map);
        let out = fy_dida::fyo::run_tree_node(&code_iri, &plan).map_err(|e| format!("{e}"))?;

        let mut outputs = Map::new();
        if let Some(docs) = out.get("documents").and_then(Node::as_map) {
            for (k, v) in docs {
                outputs.insert(k.to_string(), v.clone());
            }
        }
        if let Some(m) = out.as_map() {
            for (k, v) in m {
                if !outputs.contains_key(k) {
                    outputs.insert(k.to_string(), v.clone());
                }
            }
        }
        Ok(StepResult {
            record: out,
            outputs,
            refused: false,
        })
    }
}

pub(crate) struct SpDataExecutor;

impl SpDataExecutor {
    fn collect_bundle_from_inputs(
        inputs: &Map,
        base_dir: Option<&Path>,
    ) -> Result<Bundle, String> {
        let mut bundle = Bundle::new();
        for (port, val) in inputs {
            if port == "path" {
                continue;
            }
            if let Some(path_str) = val.as_str() {
                let resolved = resolve_rel(path_str, base_dir);
                let b = io::read(&resolved)
                    .map_err(|e| format!("reading input `{port}` ({}): {e}", resolved.display()))?;
                for d in b.docs {
                    bundle.push(d);
                }
                continue;
            }
            let b = Bundle::from_node(val.clone());
            if !b.is_empty() {
                for d in b.docs {
                    bundle.push(d);
                }
            } else if val.as_map().is_some() {
                let mut doc = val.clone();
                if fyodoc::ids_of(&doc).is_none() {
                    if let Some(m) = doc.as_map_mut() {
                        m.insert("@type", Node::Str(format!("fyo:{port}")));
                    }
                }
                bundle.push(doc);
            }
        }
        Ok(bundle)
    }

    fn bundle_to_outputs(bundle: &Bundle, select: Option<&str>) -> Map {
        let allow: Option<BTreeSet<&str>> = select.map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .collect()
        });
        let mut out = Map::new();
        for (idx, doc) in bundle.docs.iter().enumerate() {
            let ids = fyodoc::ids_of(doc).unwrap_or_else(|| format!("document_{idx}"));
            if let Some(ref set) = allow {
                if !set.contains(ids.as_str()) {
                    continue;
                }
            }
            if out.contains_key(&ids) {
                out.insert(format!("{ids}_{idx}"), doc.clone());
            } else {
                out.insert(ids, doc.clone());
            }
        }
        out
    }

    fn spdata_record(op: &str, outputs: &Map, notes: Vec<String>) -> Node {
        let mut rec = Map::new();
        rec.insert("type", Node::Str("spo:ComputationRecord".to_string()));
        let mut code = Map::new();
        code.insert("id", Node::Str(format!("code/{op}")));
        code.insert("type", Node::Str("spo:Code".to_string()));
        code.insert("name", Node::Str("spdata".to_string()));
        rec.insert("executed_code", Node::Map(code));
        rec.insert("run_state", Node::Str("succeeded".to_string()));
        let out_keys: Vec<Node> = outputs.keys().map(|k| Node::Str(k.to_string())).collect();
        rec.insert("output_ports", Node::List(out_keys));
        if !notes.is_empty() {
            rec.insert("comment", Node::List(notes.into_iter().map(Node::Str).collect()));
        }
        Node::Map(rec)
    }
}

pub(crate) fn resolve_rel(path_str: &str, base_dir: Option<&Path>) -> PathBuf {
    let p = Path::new(path_str);
    if p.is_absolute() {
        p.to_path_buf()
    } else if let Some(bd) = base_dir {
        bd.join(p)
    } else {
        p.to_path_buf()
    }
}

fn write_output_path(ctx: &StepContext<'_>) -> PathBuf {
    let default_name = format!("{}_out.fyo.jsonld", safe_step_filename(&ctx.step.id));
    let output = ctx.step.settings.get("output")
        .and_then(Node::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(&default_name);
    let path = resolve_rel(output, ctx.out_dir.or(ctx.base_dir));
    std::env::current_dir().map_or(path.clone(), |cwd| cwd.join(&path))
}

impl OperatorExecutor for SpDataExecutor {
    fn supports(&self, operator: &str) -> bool {
        let clean = operator.strip_prefix("code/").unwrap_or(operator).trim();
        matches!(
            clean,
            "spdata_read" | "spdata_convert" | "spdata_merge" | "spdata_write"
        )
    }

    fn execute(&self, ctx: &StepContext<'_>) -> Result<StepResult, String> {
        let clean = ctx
            .step
            .operator
            .strip_prefix("code/")
            .unwrap_or(&ctx.step.operator)
            .trim();
        let settings = &ctx.step.settings;

        match clean {
            "spdata_read" => {
                if let Some(dev) = settings.get("device").and_then(Node::as_str) {
                    if ctx.offline && settings.get("path").is_none() {
                        return Err(format!(
                            "spdata_read: --offline forbids remote assembly fetch for device `{dev}` without `path`"
                        ));
                    }
                }
                let raw_path = settings
                    .get("path")
                    .or_else(|| ctx.inputs.get("path"))
                    .and_then(Node::as_str)
                    .ok_or_else(|| "spdata_read requires `path` in settings or inputs".to_string())?;
                let fmt_opt = match settings
                    .get("format")
                    .and_then(Node::as_str)
                    .filter(|s| !s.is_empty() && *s != "auto")
                {
                    Some(s) => Some(
                        Format::parse(s)
                            .ok_or_else(|| format!("spdata_read: unknown format `{s}`"))?,
                    ),
                    None => None,
                };
                let (mut bundle, notes) = if let Some(seed_doc) = resolve_seed_uri(raw_path) {
                    (Bundle::one(seed_doc), Vec::new())
                } else {
                    let path = resolve_rel(raw_path, ctx.base_dir);
                    match fmt_opt {
                        Some(fmt) => io::read_as_noted(&path, fmt)
                            .map_err(|e| format!("spdata_read {}: {e}", path.display()))?,
                        None => io::read_noted(&path)
                            .map_err(|e| format!("spdata_read {}: {e}", path.display()))?,
                    }
                };
                if let Some(time_str) = settings
                    .get("time")
                    .and_then(Node::as_str)
                    .filter(|s| !s.is_empty())
                {
                    let method = settings.get("time_method").and_then(Node::as_str);
                    let tol = settings.get("tolerance").and_then(Node::as_f64);
                    let t = Time::from_request(Some(time_str), method, tol)
                        .map_err(|e| format!("spdata_read time={time_str}: {e}"))?
                        .ok_or_else(|| "invalid time specification".to_string())?;
                    sp_wf::select_time(&mut bundle, &t)
                        .map_err(|e| format!("spdata_read select_time: {e}"))?;
                }
                let select = settings.get("select").and_then(Node::as_str);
                let outputs = Self::bundle_to_outputs(&bundle, select);
                Ok(StepResult {
                    record: Self::spdata_record(clean, &outputs, notes),
                    outputs,
                    refused: false,
                })
            }

            "spdata_convert" => {
                let mut bundle = Self::collect_bundle_from_inputs(ctx.inputs, ctx.base_dir)?;
                if let Some(raw_path) = settings.get("path").and_then(Node::as_str) {
                    let path = resolve_rel(raw_path, ctx.base_dir);
                    let b = io::read(&path)
                        .map_err(|e| format!("spdata_convert {}: {e}", path.display()))?;
                    for d in b.docs {
                        bundle.push(d);
                    }
                }
                if let Some(time_str) = settings
                    .get("time")
                    .and_then(Node::as_str)
                    .filter(|s| !s.is_empty())
                {
                    let method = settings.get("time_method").and_then(Node::as_str);
                    let tol = settings.get("tolerance").and_then(Node::as_f64);
                    let t = Time::from_request(Some(time_str), method, tol)
                        .map_err(|e| format!("spdata_convert time={time_str}: {e}"))?
                        .ok_or_else(|| "invalid time specification".to_string())?;
                    sp_wf::select_time(&mut bundle, &t)
                        .map_err(|e| format!("spdata_convert select_time: {e}"))?;
                }
                let parse_opt_i64 = |key: &str| -> Result<Option<i64>, String> {
                    match settings.get(key) {
                        None | Some(Node::Null) => Ok(None),
                        Some(v) => v
                            .as_i64()
                            .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
                            .ok_or_else(|| format!("spdata_convert: `{key}` must be an integer"))
                            .map(Some),
                    }
                };
                let parse_opt_bool = |key: &str| -> Result<bool, String> {
                    match settings.get(key) {
                        None | Some(Node::Null) => Ok(false),
                        Some(Node::Bool(b)) => Ok(*b),
                        Some(Node::Int(0)) => Ok(false),
                        Some(Node::Int(1)) => Ok(true),
                        Some(Node::Str(s)) => match s.trim().to_ascii_lowercase().as_str() {
                            "true" | "1" => Ok(true),
                            "false" | "0" => Ok(false),
                            _ => Err(format!("spdata_convert: `{key}` must be a boolean")),
                        },
                        Some(_) => Err(format!("spdata_convert: `{key}` must be a boolean")),
                    }
                };
                let from_cocos = parse_opt_i64("from_cocos")?;
                let to_cocos = parse_opt_i64("to_cocos")?;
                let cocos_q_abs = parse_opt_bool("cocos_q_abs")?;
                if from_cocos.is_none() && (to_cocos.is_some() || cocos_q_abs) {
                    return Err(
                        "spdata_convert: `to_cocos` and `cocos_q_abs` require explicit `from_cocos`"
                            .into(),
                    );
                }
                if let Some(source_cocos) = from_cocos {
                    let target_cocos =
                        to_cocos.unwrap_or(sp_data::cocos_rules::PLATFORM_TARGET_COCOS);
                    bundle = sp_data::cocos_transform::transform_bundle(
                        &bundle,
                        sp_data::cocos_transform::Options {
                            source_cocos,
                            target_cocos,
                            q_abs: cocos_q_abs,
                        },
                    )
                    .map_err(|e| format!("spdata_convert: {e}"))?;
                }
                let layout = match settings
                    .get("layout")
                    .and_then(Node::as_str)
                    .filter(|s| !s.is_empty())
                {
                    Some(l) => Layout::parse(l)
                        .ok_or_else(|| format!("spdata_convert: unknown layout `{l}`"))?,
                    None => Layout::Fyo,
                };
                let select = settings.get("select").and_then(Node::as_str);
                let mut outputs = Self::bundle_to_outputs(&bundle, select);
                if layout == Layout::Imas {
                    let mut converted = Map::new();
                    for (k, doc) in &outputs {
                        let (dd, _dropped) = fyodoc::to_dd(doc);
                        converted.insert(k.as_str(), dd);
                    }
                    outputs = converted;
                }
                Ok(StepResult {
                    record: Self::spdata_record(clean, &outputs, Vec::new()),
                    outputs,
                    refused: false,
                })
            }

            "spdata_merge" => {
                let policy_str = settings
                    .get("policy")
                    .and_then(Node::as_str)
                    .unwrap_or("overwrite");
                let strict_error = policy_str == "error";
                let policy = match policy_str {
                    "keep" | "keep-existing" => MergePolicy::KeepExisting,
                    "overwrite" | "error" => MergePolicy::Overwrite,
                    other => return Err(format!("spdata_merge: unknown policy `{other}`")),
                };
                let merge_key = match settings.get("merge_key").and_then(Node::as_str) {
                    Some("") => None,
                    Some(k) => Some(k),
                    None => Some("name"),
                };

                let mut fragments: Vec<Bundle> = Vec::new();
                for (_port, val) in ctx.inputs {
                    if let Some(p) = val.as_str() {
                        let resolved = resolve_rel(p, ctx.base_dir);
                        fragments.push(
                            io::read(&resolved)
                                .map_err(|e| format!("spdata_merge {}: {e}", resolved.display()))?,
                        );
                    } else {
                        let mut one = Bundle::from_node(val.clone());
                        if one.is_empty() && val.as_map().is_some() {
                            one.push(val.clone());
                        }
                        if !one.is_empty() {
                            fragments.push(one);
                        }
                    }
                }
                if let Some(Node::List(paths)) = settings.get("paths") {
                    for p in paths {
                        if let Some(ps) = p.as_str() {
                            let resolved = resolve_rel(ps, ctx.base_dir);
                            fragments.push(
                                io::read(&resolved)
                                    .map_err(|e| format!("spdata_merge {}: {e}", resolved.display()))?,
                            );
                        }
                    }
                }

                let mut merged = Bundle::new();
                let mut seen_keys = BTreeSet::new();
                for frag in fragments {
                    if strict_error {
                        for (ids, occ) in frag.keys() {
                            if !seen_keys.insert((ids.clone(), occ)) {
                                return Err(format!(
                                    "spdata_merge: overlapping IDS `({ids}, {occ})` rejected under policy=error"
                                ));
                            }
                        }
                    }
                    merged.merge_with(frag, policy, merge_key);
                }
                let outputs = Self::bundle_to_outputs(&merged, None);
                Ok(StepResult {
                    record: Self::spdata_record(clean, &outputs, Vec::new()),
                    outputs,
                    refused: false,
                })
            }

            "spdata_write" => {
                let bundle = Self::collect_bundle_from_inputs(ctx.inputs, ctx.base_dir)?;
                if bundle.is_empty() {
                    return Err("spdata_write: no input IDS documents supplied".to_string());
                }
                let out_path = write_output_path(ctx);
                if let Some(parent) = out_path.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("spdata_write mkdir {}: {e}", parent.display()))?;
                }
                let fmt_opt = match settings
                    .get("format")
                    .and_then(Node::as_str)
                    .filter(|s| !s.is_empty() && *s != "auto")
                {
                    Some(s) => Some(
                        Format::parse(s)
                            .ok_or_else(|| format!("spdata_write: unknown format `{s}`"))?,
                    ),
                    None => None,
                };
                let layout = match settings
                    .get("layout")
                    .and_then(Node::as_str)
                    .filter(|s| !s.is_empty())
                {
                    Some(l) => Layout::parse(l)
                        .ok_or_else(|| format!("spdata_write: unknown layout `{l}`"))?,
                    None => Layout::Fyo,
                };
                let report = io::write(&out_path, &bundle, fmt_opt, layout)
                    .map_err(|e| format!("spdata_write {}: {e}", out_path.display()))?;
                let sha = file_digest(&out_path);

                let mut artifact = Map::new();
                artifact.insert("path", Node::Str(out_path.display().to_string()));
                if let Some(f) = report.format {
                    artifact.insert("format", Node::Str(f.name().to_string()));
                }
                if let Some(l) = report.layout {
                    artifact.insert("layout", Node::Str(l.name().to_string()));
                }
                if let Some(s) = sha {
                    artifact.insert("sha256", Node::Str(s));
                }
                artifact.insert("ids_count", Node::Int(bundle.docs.len() as i64));

                let mut outputs = Map::new();
                outputs.insert("artifact", Node::Map(artifact));
                outputs.insert("output_path", Node::Str(out_path.display().to_string()));
                Ok(StepResult {
                    record: Self::spdata_record(clean, &outputs, Vec::new()),
                    outputs,
                    refused: false,
                })
            }

            other => Err(format!("SpDataExecutor: unsupported operator `{other}`")),
        }
    }
}

// ───────────────────────────── Generalized Multi-Node Sweep ─────────────────────────────

#[derive(Debug, Clone)]
pub(crate) struct SweepAxis {
    pub step_id: Option<String>,
    pub param: String,
    pub values: Vec<Node>,
}

pub(crate) fn parse_sweep_axis(spec: &str) -> Result<SweepAxis, String> {
    let (raw_lhs, raw_rhs) = spec
        .split_once('=')
        .ok_or_else(|| format!("axis `{spec}`: expected [STEP.]NAME=V1,V2,... or [STEP.]NAME=LO:HI:N"))?;
    let lhs = raw_lhs.trim();
    let (step_id, param) = if let Some((s, p)) = lhs.split_once('.') {
        let s = s.trim();
        let p = p.trim();
        if s.is_empty() || p.is_empty() {
            return Err(format!("axis `{spec}`: invalid `step.param` prefix"));
        }
        (Some(s.to_string()), p.to_string())
    } else {
        (None, lhs.to_string())
    };
    let (_, raw_vals) = super::ops::expand_param_values(&format!("{param}={raw_rhs}"))?;
    let values = raw_vals.into_iter().map(|v| parse_scalar_node(&v)).collect();
    Ok(SweepAxis {
        step_id,
        param,
        values,
    })
}

pub(crate) fn sweep_workflow_graph(
    wf: &WorkflowGraph,
    axes: &[SweepAxis],
    executor: &dyn OperatorExecutor,
    args: &Args,
    opts: &WorkflowRunOptions<'_>,
) -> Result<Node, String> {
    if axes.is_empty() || axes.len() > 2 {
        return Err(format!("--param supports 1 or 2 sweep axes, got {}", axes.len()));
    }

    let mut resolved_axes: Vec<(String, &SweepAxis)> = Vec::with_capacity(axes.len());
    for ax in axes {
        let target_step = match &ax.step_id {
            Some(sid) => {
                if !wf.steps.iter().any(|s| &s.id == sid) {
                    return Err(format!("--param: workflow has no step `{sid}`"));
                }
                sid.clone()
            }
            None if wf.steps.len() == 1 => wf.steps[0].id.clone(),
            None => {
                return Err(format!(
                    "--param `{}`: multi-step workflow ({} steps) requires `<step_id>.{}=...`",
                    ax.param,
                    wf.steps.len(),
                    ax.param
                ))
            }
        };
        resolved_axes.push((target_step, ax));
    }
    if resolved_axes.len() == 2
        && resolved_axes[0].0 == resolved_axes[1].0
        && resolved_axes[0].1.param == resolved_axes[1].1.param
    {
        return Err(format!(
            "--param: duplicate sweep target `{}.{}`",
            resolved_axes[0].0, resolved_axes[0].1.param
        ));
    }

    let mut grid: Vec<Vec<(String, String, Node)>> = Vec::new();
    if resolved_axes.len() == 1 {
        let (sid, ax) = &resolved_axes[0];
        for v in &ax.values {
            grid.push(vec![(sid.clone(), ax.param.clone(), v.clone())]);
        }
    } else {
        let (sid0, ax0) = &resolved_axes[0];
        let (sid1, ax1) = &resolved_axes[1];
        for v0 in &ax0.values {
            for v1 in &ax1.values {
                grid.push(vec![
                    (sid0.clone(), ax0.param.clone(), v0.clone()),
                    (sid1.clone(), ax1.param.clone(), v1.clone()),
                ]);
            }
        }
    }

    let mut points = Vec::with_capacity(grid.len());
    let mut any_failed = false;

    for (idx, coords) in grid.iter().enumerate() {
        let mut wf_pt = wf.clone();
        let mut coord_map = Map::new();
        for (sid, param, val) in coords {
            let label = if wf.steps.len() == 1 {
                param.clone()
            } else {
                format!("{sid}.{param}")
            };
            coord_map.insert(label, val.clone());
            if let Some(st) = wf_pt.steps.iter_mut().find(|s| &s.id == sid) {
                st.settings.insert(param.replace('-', "_"), val.clone());
            }
        }

        let pt_dir = opts.out_dir.map(|root| root.join(format!("point-{idx:03}")));
        let pt_opts = WorkflowRunOptions {
            out_dir: pt_dir.as_deref(),
            base_dir: opts.base_dir,
            resume_from: None,
            raw_source: None,
            canonical_doc: None,
            offline: opts.offline,
        };

        let mut entry = Map::new();
        entry.insert("index", Node::Int(idx as i64));
        entry.insert("params", Node::Map(coord_map));
        match run_workflow_graph(&wf_pt, executor, args, &pt_opts) {
            Ok(res) => {
                if res.refused {
                    any_failed = true;
                }
                entry.insert("workflow_record", res.summary);
            }
            Err(e) => {
                any_failed = true;
                entry.insert("error", Node::Str(e));
            }
        }
        points.push(Node::Map(entry));
    }

    let mut sweep = Map::new();
    sweep.insert("type", Node::Str("fylite:WorkflowSweep".to_string()));
    if let Some(ref id) = wf.id {
        sweep.insert("workflow_id", Node::Str(id.clone()));
    }
    sweep.insert("point_count", Node::Int(points.len() as i64));
    sweep.insert("all_ok", Node::Bool(!any_failed));
    sweep.insert("points", Node::List(points));
    let sweep_node = Node::Map(sweep);

    if let Some(dir) = opts.out_dir {
        if let Some(raw) = opts.raw_source {
            write_text_file(&dir.join("input_spec.txt"), raw);
            write_text_file(
                &dir.join("input_spec.sha256"),
                &format!("{}\n", sha256_hex(raw.as_bytes())),
            );
        }
        write_text_file(
            &dir.join("sweep.jsonld"),
            &(json::to_string(&sweep_node, true) + "\n"),
        );
    }

    Ok(sweep_node)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    struct CountingScaleExecutor {
        calls: Rc<RefCell<Vec<String>>>,
    }

    impl OperatorExecutor for CountingScaleExecutor {
        fn supports(&self, operator: &str) -> bool {
            operator == "mock/scale"
        }

        fn execute(&self, ctx: &StepContext<'_>) -> Result<StepResult, String> {
            self.calls.borrow_mut().push(ctx.step.id.clone());
            let scale = ctx
                .step
                .settings
                .get("scale")
                .and_then(Node::as_f64)
                .unwrap_or(1.0);
            let eq = ctx
                .inputs
                .get("equilibrium")
                .cloned()
                .ok_or_else(|| "missing equilibrium input".to_string())?;
            let ip = eq
                .get("time_slice/0/global_quantities/ip")
                .and_then(Node::as_f64)
                .unwrap_or(1.0)
                * scale;
            let scaled = json::parse(&format!(
                r#"{{
                  "@type": "fyo:equilibrium",
                  "ids_properties": {{ "homogeneous_time": 1 }},
                  "time": [0.5],
                  "time_slice": [{{ "time": 0.5, "global_quantities": {{ "ip": {ip} }} }}]
                }}"#
            ))
            .unwrap();
            let mut outputs = Map::new();
            outputs.insert("equilibrium", scaled);
            let rec = json::parse(&format!(r#"{{"run_state":"succeeded","ip":{ip}}}"#)).unwrap();
            Ok(StepResult {
                record: rec,
                outputs,
                refused: false,
            })
        }
    }

    #[test]
    fn spdata_and_mixed_dag_run_sweep_and_fingerprint_resume() {
        let tmp = std::env::temp_dir().join(format!("fy_wf_engine_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let in_eq = tmp.join("eq_in.jsonld");
        std::fs::write(
            &in_eq,
            r#"{
              "@context": { "@vocab": "https://fusion-yun.github.io/fyo/latest/", "fyo": "https://fusion-yun.github.io/fyo/latest/" },
              "@type": "fyo:equilibrium",
              "ids_properties": { "homogeneous_time": 1 },
              "time": [0.5],
              "time_slice": [{ "time": 0.5, "global_quantities": { "ip": 500000.0 } }]
            }"#,
        )
        .unwrap();

        let out_eq = tmp.join("eq_out.jsonld");
        let wf_doc = json::parse(&format!(
            r#"{{
              "@id": "workflow/mixed-spdata-test",
              "@type": "spo:Workflow",
              "@graph": [
                {{
                  "@id": "read_eq",
                  "operator": "code/spdata_read",
                  "settings": {{ "path": "{in_path}" }},
                  "spo:flows_to": {{
                    "@id": "scale_eq",
                    "@annotation": {{ "from_port": "equilibrium", "to_port": "equilibrium" }}
                  }}
                }},
                {{
                  "@id": "scale_eq",
                  "operator": "mock/scale",
                  "settings": {{ "scale": 2.0 }},
                  "spo:flows_to": {{
                    "@id": "write_eq",
                    "@annotation": {{ "from_port": "equilibrium", "to_port": "equilibrium" }}
                  }}
                }},
                {{
                  "@id": "write_eq",
                  "operator": "code/spdata_write",
                  "settings": {{ "output": "{out_path}", "format": "json" }}
                }}
              ]
            }}"#,
            in_path = in_eq.display(),
            out_path = out_eq.display(),
        ))
        .unwrap();

        let wf = workflow_graph::parse_workflow_graph(&wf_doc).unwrap();
        let calls = Rc::new(RefCell::new(Vec::new()));
        let exec = CompositeExecutor::new()
            .push(SpDataExecutor)
            .push(CountingScaleExecutor {
                calls: Rc::clone(&calls),
            });

        let rec_dir = tmp.join("rec1");
        let res1 = run_workflow_graph(
            &wf,
            &exec,
            &Args::default(),
            &WorkflowRunOptions {
                out_dir: Some(&rec_dir),
                base_dir: Some(&tmp),
                resume_from: None,
                raw_source: None,
                canonical_doc: Some(&wf_doc),
                offline: true,
            },
        )
        .unwrap();
        assert!(!res1.refused);
        assert_eq!(recorded_workflow_base(&rec_dir).as_deref(), Some(tmp.as_path()));
        assert_eq!(res1.reused_steps, 0);
        assert_eq!(*calls.borrow(), vec!["scale_eq"]);
        assert!(out_eq.is_file());
        let written = io::read(&out_eq).unwrap();
        assert_eq!(
            written.docs[0]
                .get("time_slice/0/global_quantities/ip")
                .and_then(Node::as_f64),
            Some(1_000_000.0)
        );

        // Resume with identical inputs/settings -> all 3 steps cached (zero mock calls).
        calls.borrow_mut().clear();
        let rec_dir2 = tmp.join("rec2");
        let res2 = run_workflow_graph(
            &wf,
            &exec,
            &Args::default(),
            &WorkflowRunOptions {
                out_dir: Some(&rec_dir2),
                base_dir: Some(&tmp),
                resume_from: Some(&rec_dir),
                raw_source: None,
                canonical_doc: Some(&wf_doc),
                offline: true,
            },
        )
        .unwrap();
        assert_eq!(res2.reused_steps, 3);
        assert!(calls.borrow().is_empty());

        let opts_resume = WorkflowRunOptions {
            out_dir: Some(&rec_dir2),
            base_dir: Some(&tmp),
            resume_from: Some(&rec_dir),
            raw_source: None,
            canonical_doc: Some(&wf_doc),
            offline: true,
        };
        for corrupt in [false, true] {
            if corrupt {
                std::fs::write(&out_eq, b"corrupt").unwrap();
            } else {
                std::fs::remove_file(&out_eq).unwrap();
            }
            let restored = run_workflow_graph(&wf, &exec, &Args::default(), &opts_resume).unwrap();
            assert_eq!(restored.reused_steps, 2);
            assert!(io::read(&out_eq).is_ok());
        }

        let original = std::fs::read_to_string(&in_eq).unwrap();
        std::fs::write(&in_eq, original.replace("500000", "750000")).unwrap();
        let refreshed = run_workflow_graph(&wf, &exec, &Args::default(), &opts_resume).unwrap();
        assert_eq!(refreshed.reused_steps, 0);
        let written = io::read(&out_eq).unwrap();
        assert_eq!(
            written.docs[0].get("time_slice/0/global_quantities/ip").and_then(Node::as_f64),
            Some(1_500_000.0)
        );

        // Multi-node sweep targeting step `scale_eq.scale=1,3`
        let ax = parse_sweep_axis("scale_eq.scale=1,3").unwrap();
        assert_eq!(ax.step_id.as_deref(), Some("scale_eq"));
        let sweep_dir = tmp.join("sweep");
        let sw = sweep_workflow_graph(
            &wf,
            &[ax],
            &exec,
            &Args::default(),
            &WorkflowRunOptions {
                out_dir: Some(&sweep_dir),
                base_dir: Some(&tmp),
                resume_from: None,
                raw_source: None,
                canonical_doc: Some(&wf_doc),
                offline: true,
            },
        )
        .unwrap();
        assert_eq!(sw.get("point_count").and_then(Node::as_i64), Some(2));
        assert!(matches!(sw.get("all_ok"), Some(Node::Bool(true))));
        assert!(sweep_dir.join("sweep.jsonld").is_file());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn seed_solovev_and_generic_ids_promotion_work_for_fixed_and_forward_shapes() {
        let seed = build_solovev_seed_equilibrium();
        assert_eq!(seed.get("@type").and_then(Node::as_str), Some("fyo:equilibrium"));
        assert!(seed.walk("time_slice/0/profiles_2d/0/psi", true).is_some());

        let step = WorkflowStep {
            id: "step_1".to_string(),
            types: vec!["spo:Step".to_string()],
            operator: "code/equilibrium_analyze".to_string(),
            inputs: Map::from_entries(vec![(
                "equilibrium".to_string(),
                Node::Str("seed:solovev-eq".to_string()),
            )]),
            outputs: Vec::new(),
            settings: Map::new(),
        };
        let wf = WorkflowGraph {
            id: None,
            context: workflow_graph::default_workflow_context(),
            steps: vec![step.clone()],
            edges: Vec::new(),
            topo_order: vec!["step_1".to_string()],
        };
        let resolved = wire_step_inputs(&wf, &step, &BTreeMap::new()).unwrap();
        assert_eq!(
            resolved.get("equilibrium").and_then(|n| n.get("@type")).and_then(Node::as_str),
            Some("fyo:equilibrium")
        );

        for (r_key, z_key) in [("boundary_r", "boundary_z"), ("limiter_r", "limiter_z")] {
            let mut entry = Map::new();
            entry.insert("grid_r", Node::Array(Array::vec_f64(vec![1.5, 2.0])));
            entry.insert("grid_z", Node::Array(Array::vec_f64(vec![-0.5, 0.5])));
            entry.insert(
                "psi",
                Node::Array(Array {
                    shape: vec![2, 2],
                    data: ArrayData::F64(vec![0.1, 0.2, 0.3, 0.4]),
                }),
            );
            entry.insert(r_key, Node::Array(Array::vec_f64(vec![1.6, 1.9, 1.6])));
            entry.insert(z_key, Node::Array(Array::vec_f64(vec![0.0, 0.2, -0.2])));
            let mut outputs = Map::new();
            outputs.insert("entry", Node::Map(entry));
            outputs.insert("ip", Node::Float(500_000.0));
            maybe_promote_ids_ports(&Map::new(), &mut outputs);
            let eq = outputs.get("equilibrium").expect("promoted equilibrium port");
            assert!(eq.walk("time_slice/0/boundary/outline/r", true).is_some());
            assert!(eq.walk("time_slice/0/profiles_2d/0/psi", true).is_some());
        }
    }

    #[test]
    fn seed_uris_and_breakdown_aturns_discharge_promotion_work() {
        for (uri, ty) in [
            ("seed:solovev-eq", "fyo:equilibrium"),
            ("seed:core-profiles", "fyo:core_profiles"),
            ("seed:pf-currents", "fyo:discharge"),
            ("seed:ec-launchers", "fyo:ec_launchers"),
        ] {
            let doc = resolve_seed_uri(uri).expect(uri);
            assert_eq!(doc.get("@type").and_then(Node::as_str), Some(ty));
        }
        assert!(resolve_seed_uri("seed:unknown").is_none());

        let cp = resolve_seed_uri("seed:core-profiles").unwrap();
        assert!(cp.walk("profiles_1d/0/electrons/density", true).is_some());
        assert!(cp.walk("profiles_1d/0/ion/0/density_thermal", true).is_some());

        let ec = resolve_seed_uri("seed:ec-launchers").unwrap();
        assert!(ec.walk("beam/0/frequency/data", true).is_some());

        // `code/breakdown` emits `aturns` without `grid_r`/`psi`: `discharge` must still promote.
        let mut bd_entry = Map::new();
        bd_entry.insert("aturns", Node::Array(Array::vec_f64(vec![1.0e4; 14])));
        let mut bd_outputs = Map::new();
        bd_outputs.insert("entry", Node::Map(bd_entry));
        maybe_promote_ids_ports(&Map::new(), &mut bd_outputs);
        let disc = bd_outputs.get("discharge").expect("promoted discharge port");
        assert_eq!(disc.get("@type").and_then(Node::as_str), Some("fyo:discharge"));
        assert!(disc.get("fylite:channel_aturns").is_some());
    }

    #[test]
    fn spdata_convert_executes_explicit_cocos_transform() {
        let mut eq = sp_data::fyodoc::new_document("equilibrium", "equilibrium/test");
        eq.set("time_slice/0/global_quantities/ip", Node::Float(500_000.0))
            .unwrap();
        eq.set("time_slice/0/global_quantities/psi_axis", Node::Float(-0.3))
            .unwrap();
        eq.set("time_slice/0/global_quantities/psi_boundary", Node::Float(0.0))
            .unwrap();
        eq.set("vacuum_toroidal_field/b0", Node::Float(-2.5)).unwrap();
        eq.set(
            "time_slice/0/profiles_1d/q",
            Node::List(vec![Node::Float(1.1), Node::Float(3.5)]),
        )
        .unwrap();

        let mut inputs = Map::new();
        inputs.insert("equilibrium", eq);

        let mut settings = Map::new();
        settings.insert("from_cocos", Node::Int(1));
        settings.insert("to_cocos", Node::Int(17));
        settings.insert("cocos_q_abs", Node::Bool(true));

        let step = WorkflowStep {
            id: "step_1".to_string(),
            types: vec!["spo:Step".to_string()],
            operator: "code/spdata_convert".to_string(),
            inputs: Map::new(),
            outputs: Vec::new(),
            settings,
        };
        let args = Args::default();
        let ctx = StepContext {
            workflow_id: Some("test"),
            step: &step,
            inputs: &inputs,
            out_dir: None,
            base_dir: None,
            offline: true,
            is_single_step: true,
            args: &args,
        };
        let out = SpDataExecutor.execute(&ctx).expect("spdata_convert cocos 1->17");
        let eq17 = out.outputs.get("equilibrium").expect("equilibrium output");
        assert_eq!(
            eq17.get("spdata:cocos_transform/source_cocos")
                .and_then(Node::as_i64),
            Some(1)
        );
        let pa17 = eq17
            .get("time_slice/0/global_quantities/psi_axis")
            .and_then(Node::as_f64)
            .unwrap();
        assert!((pa17 - 0.3 * 2.0 * std::f64::consts::PI).abs() < 1e-12);

        // Missing from_cocos when to_cocos is set must error
        let mut bad_settings = Map::new();
        bad_settings.insert("to_cocos", Node::Int(17));
        let bad_step = WorkflowStep {
            id: "step_bad".to_string(),
            types: vec!["spo:Step".to_string()],
            operator: "code/spdata_convert".to_string(),
            inputs: Map::new(),
            outputs: Vec::new(),
            settings: bad_settings,
        };
        let bad_ctx = StepContext {
            step: &bad_step,
            ..ctx
        };
        assert!(SpDataExecutor.execute(&bad_ctx).is_err());
    }
}

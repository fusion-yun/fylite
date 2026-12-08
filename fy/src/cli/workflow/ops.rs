//! Internal single-physics-operator helper backend for `fy run` / `fy list` (1-node
//! `WorkflowGraph` normalization, `ops`/`op` schema inspection, single-operator runs &
//! sweeps, plus domain track helpers `fy run design`, `fy run eq`, `fy run pulse`).

use crate::cli::external_ops::{external_op_to_node, ExternalOperatorSpec, ExternalRegistry};
use crate::cli::Args;
use crate::checksum::sha256_hex;
use crate::data_ops;
use crate::host::case;
use crate::json;
use crate::node::{Map, Node};
#[cfg(feature = "builtin-kernel")]
use fy_kernel::document::module_catalog::{
    all_modules, find_module, module_to_node, ModuleSpec, ModuleTier,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn die(msg: &str) -> ! {
    eprintln!("fy workflow: {msg}");
    std::process::exit(2);
}

pub(crate) struct DataOpSpec {
    pub name: &'static str,
    pub code: &'static str,
    pub summary: &'static str,
    pub required_inputs: &'static [&'static str],
    pub optional_inputs: &'static [&'static str],
    pub outputs: &'static [&'static str],
    pub params: &'static [(&'static str, &'static str, &'static str, &'static str, &'static str)],
}

pub(crate) const SPDATA_OPS: &[DataOpSpec] = &[
    DataOpSpec {
        name: "spdata_read",
        code: "code/spdata_read",
        summary: "Read JSON-LD, EQDSK g/a-file, HDF5, NetCDF, Zarr, ONETWO, or IMAS HDF5 entry into FYO IDS ports",
        required_inputs: &[],
        optional_inputs: &["device"],
        outputs: &["equilibrium", "core_profiles", "wall", "pf_active"],
        params: &[
            ("path", "string", "1", "", "Input data file or IMAS HDF5 directory path"),
            ("format", "enum(auto,json,yaml,geqdsk,afile,onetwo,hdf5,netcdf,zarr,imas-hdf5)", "1", "auto", "Input format override"),
            ("time", "string", "s", "", "Optional time or start:stop slice filter"),
            ("select", "string", "1", "", "Optional comma-separated IDS names to expose"),
        ],
    },
    DataOpSpec {
        name: "spdata_convert",
        code: "code/spdata_convert",
        summary: "Select time slices, filter IDS keys, and normalize FYO <-> IMAS DD layouts in memory",
        required_inputs: &[],
        optional_inputs: &["equilibrium", "core_profiles", "wall", "pf_active"],
        outputs: &["equilibrium", "core_profiles", "wall", "pf_active"],
        params: &[
            ("time", "string", "s", "", "Optional exact time or start:stop window selection"),
            ("select", "string", "1", "", "Optional comma-separated IDS filter"),
            ("layout", "enum(fyo,imas)", "1", "fyo", "Target document layout"),
            ("from_cocos", "integer", "1", "", "Optional explicit source COCOS convention (1..8 or 11..18) to normalize"),
            ("to_cocos", "integer", "1", "17", "Optional target COCOS convention (default 17; requires from_cocos)"),
            ("cocos_q_abs", "bool", "1", "false", "Treat safety factor q as unsigned |q| when normalizing COCOS"),
        ],
    },
    DataOpSpec {
        name: "spdata_merge",
        code: "code/spdata_merge",
        summary: "Merge multiple upstream IDS documents or file bundles with explicit conflict policy",
        required_inputs: &[],
        optional_inputs: &["equilibrium", "core_profiles", "wall", "pf_active"],
        outputs: &["equilibrium", "core_profiles", "wall", "pf_active"],
        params: &[
            ("policy", "enum(overwrite,keep,error)", "1", "overwrite", "Conflict resolution policy on overlapping IDS keys"),
            ("merge_key", "string", "1", "name", "Structured-array alignment key (empty = positional)"),
        ],
    },
    DataOpSpec {
        name: "spdata_write",
        code: "code/spdata_write",
        summary: "Write upstream IDS documents to JSON-LD, EQDSK g-file, HDF5, NetCDF, Zarr, or IMAS HDF5 with SHA-256 receipt",
        required_inputs: &[],
        optional_inputs: &["equilibrium", "core_profiles", "wall", "pf_active"],
        outputs: &["artifact"],
        params: &[
            ("output", "string", "1", "output.fyo.jsonld", "Destination file or IMAS directory path"),
            ("format", "enum(auto,json,geqdsk,hdf5,netcdf,zarr,imas-hdf5)", "1", "auto", "Output format override"),
            ("layout", "enum(fyo,imas)", "1", "fyo", "Output layout (fyo or imas)"),
        ],
    },
];

pub(crate) fn find_spdata_op(name: &str) -> Option<&'static DataOpSpec> {
    let clean = name.strip_prefix("code/").unwrap_or(name).trim();
    SPDATA_OPS.iter().find(|op| op.name == clean)
}

fn data_op_to_node(spec: &DataOpSpec) -> Node {
    let mut m = Map::new();
    m.insert("name", Node::Str(spec.name.to_string()));
    m.insert("code", Node::Str(spec.code.to_string()));
    m.insert("domain", Node::Str("data".to_string()));
    m.insert("tier", Node::Str("public".to_string()));
    m.insert("summary", Node::Str(spec.summary.to_string()));
    m.insert(
        "required_inputs",
        Node::List(spec.required_inputs.iter().map(|s| Node::Str((*s).to_string())).collect()),
    );
    m.insert(
        "optional_inputs",
        Node::List(spec.optional_inputs.iter().map(|s| Node::Str((*s).to_string())).collect()),
    );
    m.insert(
        "outputs",
        Node::List(spec.outputs.iter().map(|s| Node::Str((*s).to_string())).collect()),
    );
    let params: Vec<Node> = spec
        .params
        .iter()
        .map(|(name, kind, units, default, description)| {
            let mut pm = Map::new();
            pm.insert("name", Node::Str((*name).to_string()));
            pm.insert("kind", Node::Str((*kind).to_string()));
            pm.insert("units", Node::Str((*units).to_string()));
            pm.insert("default", Node::Str((*default).to_string()));
            pm.insert("description", Node::Str((*description).to_string()));
            Node::Map(pm)
        })
        .collect();
    m.insert("params", Node::List(params));
    Node::Map(m)
}

fn enrich_op_recommended_views(mut node: Node) -> Node {
    let outputs: Vec<String> = match node.get("outputs") {
        Some(Node::List(items)) => items.iter().filter_map(Node::as_str).map(str::to_string).collect(),
        Some(Node::Array(arr)) => arr.as_str().map(|s| s.to_vec()).unwrap_or_default(),
        _ => Vec::new(),
    };
    if !outputs.is_empty() {
        let refs: Vec<&str> = outputs.iter().map(String::as_str).collect();
        let views = super::recommended_views_for_outputs(&refs);
        if !views.is_empty() {
            if let Node::Map(ref mut m) = node {
                m.insert(
                    "recommended_views",
                    Node::List(views.into_iter().map(|v| Node::Str(v.to_string())).collect()),
                );
            }
        }
    }
    node
}

pub(crate) fn cmd_ops(args: &Args, registry: &ExternalRegistry) {
    let domain_filter = args.flag("domain");
    #[cfg_attr(not(feature = "builtin-kernel"), allow(unused_variables))]
    let show_all = args.has("all");
    let as_json = args.has("json");

    #[cfg(feature = "builtin-kernel")]
    let filtered: Vec<&ModuleSpec> = all_modules()
        .iter()
        .filter(|m| show_all || m.tier == ModuleTier::Public)
        .filter(|m| domain_filter.is_none_or(|d| m.domain.as_str() == d))
        .collect();
    let data_ops: Vec<&DataOpSpec> = SPDATA_OPS
        .iter()
        .filter(|_| domain_filter.is_none_or(|d| d == "data"))
        .collect();
    let ext_ops: Vec<&ExternalOperatorSpec> = registry
        .iter()
        .filter(|o| domain_filter.is_none_or(|d| d == "external" || o.domain == d))
        .collect();

    if as_json {
        #[cfg(feature = "builtin-kernel")]
        let mut items: Vec<Node> = filtered.iter().map(|m| enrich_op_recommended_views(module_to_node(m))).collect();
        #[cfg(not(feature = "builtin-kernel"))]
        let mut items: Vec<Node> = Vec::new();
        for op in &data_ops {
            items.push(enrich_op_recommended_views(data_op_to_node(op)));
        }
        for op in &ext_ops {
            items.push(enrich_op_recommended_views(external_op_to_node(op)));
        }
        #[cfg(feature = "builtin-kernel")]
        if show_all && domain_filter.is_none() {
            for row in fy_kernel::fyo::CASE_CODES {
                if find_module(row[0]).is_none() {
                    let mut m = Map::new();
                    m.insert("name", Node::Str(row[0].to_string()));
                    m.insert("code", Node::Str(format!("code/{}", row[0])));
                    m.insert("domain", Node::Str("internal".to_string()));
                    m.insert("tier", Node::Str("internal".to_string()));
                    m.insert("summary", Node::Str(row[3].to_string()));
                    items.push(Node::Map(m));
                }
            }
        }
        let mut root = Map::new();
        root.insert("modules", Node::List(items));
        println!("{}", json::to_string(&Node::Map(root), true));
        return;
    }

    println!("{:<22} {:<10} {:<8} {}", "OPERATOR", "DOMAIN", "TIER", "SUMMARY");
    #[cfg(feature = "builtin-kernel")]
    for m in &filtered {
        println!(
            "{:<22} {:<10} {:<8} {}",
            m.name,
            m.domain.as_str(),
            m.tier.as_str(),
            m.summary
        );
    }
    for op in &data_ops {
        println!("{:<22} {:<10} {:<8} {}", op.name, "data", "public", op.summary);
    }
    for op in &ext_ops {
        println!(
            "{:<22} {:<10} {:<8} {}",
            op.capability_id, op.domain, "external", op.summary
        );
    }
    #[cfg(feature = "builtin-kernel")]
    if show_all && domain_filter.is_none() {
        for row in fy_kernel::fyo::CASE_CODES {
            if find_module(row[0]).is_none() {
                let gloss: String = row[3].chars().take(72).collect();
                println!("{:<22} {:<10} {:<8} {}", row[0], "internal", "internal", gloss);
            }
        }
    }
}

pub(crate) fn cmd_op(args: &Args, registry: &ExternalRegistry) {
    let name = args
        .flag("name")
        .or_else(|| args.flag("module"))
        .unwrap_or_else(|| die("give an operator <name> (`fy list ops` lists them)"));
    if let Some(ext) = registry.get(name) {
        if args.has("template") {
            let mut tpl = Map::new();
            tpl.insert("operator", Node::Str(ext.capability_id.clone()));
            for p in &ext.params {
                if !p.default_value.is_empty() && p.default_value != "auto" {
                    tpl.insert(&p.name, parse_scalar_node(&p.default_value));
                }
            }
            tpl.insert("inputs", Node::Map(Map::new()));
            println!("{}", json::to_string(&Node::Map(tpl), true));
            return;
        }
        let node = enrich_op_recommended_views(external_op_to_node(ext));
        if args.has("json") {
            println!("{}", json::to_string(&node, true));
            return;
        }
        println!("operator: {}", ext.capability_id);
        println!("code:     {}", ext.capability_id);
        println!("domain:   {} (external v{})", ext.domain, ext.capability_version);
        println!("about:    {}", ext.summary);
        let req_in: Vec<&str> = ext
            .inputs
            .iter()
            .filter(|p| p.required)
            .map(|p| p.port_name.as_str())
            .collect();
        let opt_in: Vec<&str> = ext
            .inputs
            .iter()
            .filter(|p| !p.required)
            .map(|p| p.port_name.as_str())
            .collect();
        if !req_in.is_empty() {
            println!("required_inputs: {}", req_in.join(", "));
        }
        if !opt_in.is_empty() {
            println!("optional_inputs: {}", opt_in.join(", "));
        }
        if !ext.params.is_empty() {
            println!("params:");
            for p in &ext.params {
                println!(
                    "  {:<22} {:<28} [{}] default={}  {}",
                    p.name, p.value_type, p.unit, p.default_value, p.description
                );
            }
        }
        let out_names: Vec<&str> = ext.outputs.iter().map(|p| p.port_name.as_str()).collect();
        if !out_names.is_empty() {
            println!("outputs: {}", out_names.join(", "));
        }
        println!("manifest: {}", ext.manifest_path.display());
        return;
    }
    let clean = name.strip_prefix("code/").unwrap_or(name);
    if let Some(dspec) = find_spdata_op(clean) {
        if args.has("template") {
            let mut tpl = Map::new();
            tpl.insert("operator", Node::Str(dspec.code.to_string()));
            for (pname, _, _, default, _) in dspec.params {
                if !default.is_empty() && *default != "auto" {
                    tpl.insert(*pname, parse_scalar_node(default));
                }
            }
            tpl.insert("inputs", Node::Map(Map::new()));
            println!("{}", json::to_string(&Node::Map(tpl), true));
            return;
        }
        let node = enrich_op_recommended_views(data_op_to_node(dspec));
        if args.has("json") {
            println!("{}", json::to_string(&node, true));
            return;
        }
        println!("operator: {}", dspec.name);
        println!("code:     {}", dspec.code);
        println!("domain:   data (public)");
        println!("about:    {}", dspec.summary);
        if !dspec.optional_inputs.is_empty() {
            println!("optional_inputs: {}", dspec.optional_inputs.join(", "));
        }
        println!("params:");
        for (pname, kind, units, default, description) in dspec.params {
            println!("  {:<22} {:<28} [{}] default={}  {}", pname, kind, units, default, description);
        }
        println!("outputs: {}", dspec.outputs.join(", "));
        return;
    }
    #[cfg(feature = "builtin-kernel")]
    {
        let Some(spec) = find_module(clean) else {
            let mut names: Vec<String> = all_modules().iter().map(|m| m.name.to_string()).collect();
            names.extend(SPDATA_OPS.iter().map(|d| d.name.to_string()));
            names.extend(registry.iter().map(|o| o.capability_id.clone()));
            die(&format!(
                "unknown operator `{name}`; available operators: {}",
                names.join(", ")
            ));
        };
        if args.has("template") {
            let mut tpl = Map::new();
            tpl.insert("operator", Node::Str(spec.code.to_string()));
            for p in spec.params {
                if !p.default.is_empty() && p.default != "auto" {
                    tpl.insert(p.name, parse_scalar_node(p.default));
                }
            }
            tpl.insert("inputs", Node::Map(Map::new()));
            println!("{}", json::to_string(&Node::Map(tpl), true));
            return;
        }
        let node = enrich_op_recommended_views(module_to_node(spec));
        if args.has("json") {
            println!("{}", json::to_string(&node, true));
            return;
        }
        println!("operator: {}", spec.name);
        println!("code:     {}", spec.code);
        println!("domain:   {} ({})", spec.domain.as_str(), spec.tier.as_str());
        println!("about:    {}", spec.summary);
        if !spec.required_inputs.is_empty() {
            println!("required_inputs: {}", spec.required_inputs.join(", "));
        }
        if !spec.optional_inputs.is_empty() {
            println!("optional_inputs: {}", spec.optional_inputs.join(", "));
        }
        if !spec.params.is_empty() {
            println!("params:");
            for p in spec.params {
                println!(
                    "  {:<22} {:<28} [{}] default={}  {}",
                    p.name, p.kind, p.units, p.default, p.description
                );
            }
        }
        if !spec.outputs.is_empty() {
            println!("outputs: {}", spec.outputs.join(", "));
        }
    }
    #[cfg(not(feature = "builtin-kernel"))]
    {
        let _ = clean;
        let mut names: Vec<String> = SPDATA_OPS.iter().map(|d| d.name.to_string()).collect();
        names.extend(registry.iter().map(|o| o.capability_id.clone()));
        die(&format!(
            "unknown operator `{name}`; available operators: {}",
            names.join(", ")
        ));
    }
}

pub(crate) fn parse_scalar_node(raw: &str) -> Node {
    json::parse(raw).unwrap_or_else(|_| Node::Str(raw.to_string()))
}

fn ids_name_from_doc(doc: &Node) -> Option<String> {
    let m = doc.as_map()?;
    let ty = m
        .get("type")
        .or_else(|| m.get("@type"))
        .and_then(Node::as_str)?;
    let stripped = ty.strip_prefix("fyo:").unwrap_or(ty);
    if stripped.ends_with("ScenarioSpecification") || stripped.ends_with("ComputationPlan") {
        return None;
    }
    Some(stripped.to_string())
}

fn is_plan_doc(doc: &Node) -> bool {
    let Some(m) = doc.as_map() else {
        return false;
    };
    let Some(ty) = m.get("type").or_else(|| m.get("@type")) else {
        return false;
    };
    let check = |s: &str| s.ends_with("ScenarioSpecification") || s.ends_with("ComputationPlan");
    ty.as_str().is_some_and(check)
        || ty
            .as_list()
            .is_some_and(|xs| xs.iter().filter_map(Node::as_str).any(check))
}

fn load_record_node(spec: &Path) -> Result<(PathBuf, Node), String> {
    let (file, base) = if spec.is_dir() {
        let rec = spec.join("record.jsonld");
        if rec.is_file() {
            (rec, spec.to_path_buf())
        } else {
            let wf = spec.join("workflow_record.jsonld");
            if wf.is_file() {
                (wf, spec.to_path_buf())
            } else {
                return Err(format!(
                    "--from-record {}: directory contains neither record.jsonld nor workflow_record.jsonld",
                    spec.display()
                ));
            }
        }
    } else {
        let parent = spec.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
        (spec.to_path_buf(), parent)
    };
    let text = std::fs::read_to_string(&file)
        .map_err(|e| format!("--from-record {}: {e}", file.display()))?;
    let node = json::parse(&text)
        .map_err(|e| format!("--from-record {}: {e:?}", file.display()))?;
    Ok((base, node))
}

/// Extract frozen IDS documents (`equilibrium`, `core_profiles`, `device`, `wall`, ...)
/// from an earlier `spo:ComputationRecord`, `workflow_record.jsonld`, or record directory.
pub(crate) fn extract_docs_from_record(spec: &Path) -> Result<BTreeMap<String, Node>, String> {
    let (base, record) = load_record_node(spec)?;
    let mut docs = BTreeMap::new();

    // 1) Sibling `<ids>.fyo.jsonld` files inside the record directory if a directory was given.
    if spec.is_dir() {
        if let Ok(entries) = std::fs::read_dir(spec) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                    if let Some(stem) = name.strip_suffix(".fyo.jsonld") {
                        if let Some(doc) = data_ops::read_raw_path(&p) {
                            docs.insert(stem.to_string(), doc);
                        }
                    }
                }
            }
        }
    }

    // 2) `inputs` port bindings inside `spo:ComputationRecord` (inputs first, then outputs win).
    if let Some(bindings) = record.get("inputs").and_then(Node::as_list) {
        for pass_direction in ["input", "output"] {
            for b in bindings {
                let port_node = b.get("binds_port").or_else(|| b.get("spo:binds_port"));
                let dir = port_node
                    .and_then(|p| p.get("port_direction"))
                    .and_then(Node::as_str)
                    .unwrap_or("input");
                if dir != pass_direction {
                    continue;
                }
                let Some(port) = port_node
                    .and_then(|p| p.get("port_name").and_then(Node::as_str))
                    .map(str::to_string)
                else {
                    continue;
                };
                if let Some(bound_to) = b.get("bound_to") {
                    if let Some(ids) = ids_name_from_doc(bound_to) {
                        docs.insert(ids.clone(), bound_to.clone());
                        docs.entry(port.clone()).or_insert_with(|| bound_to.clone());
                        continue;
                    }
                    if bound_to.as_map().is_some()
                        && bound_to.get("numeric_value").is_none()
                        && !port.is_empty()
                    {
                        docs.insert(port.clone(), bound_to.clone());
                    }
                }
                if let Some(uri) = b
                    .get("bound_concretization")
                    .and_then(|c| c.get("storage_uri"))
                    .and_then(Node::as_str)
                {
                    let candidate = base.join(uri);
                    if candidate.is_file() {
                        if let Some(doc) = data_ops::read_raw_path(&candidate) {
                            let key = ids_name_from_doc(&doc).unwrap_or_else(|| port.clone());
                            docs.insert(key, doc);
                        }
                    }
                }
            }
        }
    }

    // 3) Top-level `documents` map in `workflow_record.jsonld`.
    if let Some(doc_map) = record.get("documents").and_then(Node::as_map) {
        for (k, v) in doc_map {
            if let Some(ids) = ids_name_from_doc(v) {
                docs.insert(ids, v.clone());
            } else if v.as_map().is_some() {
                docs.insert(k.to_string(), v.clone());
            }
        }
    }

    Ok(docs)
}

fn port_binding_doc(port: &str, doc: Node) -> Node {
    let mut b = Map::new();
    b.insert("type", Node::Str("spo:PortBinding".to_string()));
    let mut pm = Map::new();
    pm.insert("port_name", Node::Str(port.to_string()));
    pm.insert("port_direction", Node::Str("input".to_string()));
    b.insert("binds_port", Node::Map(pm));
    b.insert("bound_to", doc);
    Node::Map(b)
}

fn port_binding_uri(port: &str, uri: &str) -> Node {
    let mut b = Map::new();
    b.insert("type", Node::Str("spo:PortBinding".to_string()));
    let mut pm = Map::new();
    pm.insert("port_name", Node::Str(port.to_string()));
    pm.insert("port_direction", Node::Str("input".to_string()));
    b.insert("binds_port", Node::Map(pm));
    let mut conc = Map::new();
    conc.insert("type", Node::Str("spo:Concretization".to_string()));
    conc.insert("storage_uri", Node::Str(uri.to_string()));
    b.insert("bound_concretization", Node::Map(conc));
    Node::Map(b)
}

fn param_setting(code: &str, key: &str, value: Node) -> Node {
    let norm = key.replace('-', "_");
    let mut p = Map::new();
    p.insert("type", Node::Str("spo:ParameterSetting".to_string()));
    p.insert("sets_parameter", Node::Str(format!("{code}#{norm}")));
    p.insert("literal_value", value);
    Node::Map(p)
}

fn upsert_binding(bindings: &mut Vec<Node>, port: &str, entry: Node) {
    bindings.retain(|b| {
        b.get("binds_port")
            .and_then(|p| p.get("port_name"))
            .and_then(Node::as_str)
            != Some(port)
    });
    bindings.push(entry);
}

fn resolve_module_code(name: &str) -> Result<(String, &'static [&'static str], &'static [&'static str], String), String> {
    let clean = name.strip_prefix("code/").unwrap_or(name);
    #[cfg(feature = "builtin-kernel")]
    {
        if let Some(spec) = find_module(clean) {
            return Ok((
                spec.name.to_string(),
                spec.required_inputs,
                spec.optional_inputs,
                spec.code.to_string(),
            ));
        }
        if fy_kernel::fyo::CASE_CODES.iter().any(|r| r[0] == clean) {
            return Ok((clean.to_string(), &[], &[], format!("code/{clean}")));
        }
    }
    let _ = clean;
    Err(format!("unknown operator `{name}`"))
}

/// Extract produced `output` IDS/document ports from a `spo:ComputationRecord`.
pub(crate) fn extract_output_ports_from_record(record: &Node) -> Map {
    let mut out = Map::new();
    let Some(bindings) = record.get("inputs").and_then(Node::as_list) else {
        return out;
    };
    for b in bindings {
        let port_node = b.get("binds_port").or_else(|| b.get("spo:binds_port"));
        let dir = port_node
            .and_then(|p| p.get("port_direction"))
            .and_then(Node::as_str)
            .unwrap_or("");
        if dir != "output" {
            continue;
        }
        let Some(port) = port_node
            .and_then(|p| p.get("port_name").and_then(Node::as_str))
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if let Some(bound_to) = b.get("bound_to") {
            out.insert(port.to_string(), bound_to.clone());
        }
    }
    out
}

pub(crate) fn build_module_plan_node(
    module_name: &str,
    args: &Args,
    inline_settings: &[(String, Node)],
    inline_inputs: &[(String, Node)],
    extra_params: &[(&str, String)],
    sweep_params: &[(&str, String)],
    default_base_dir: Option<&Path>,
) -> Result<(String, String, Node, Option<PathBuf>), String> {
    let (resolved_name, required_inputs, optional_inputs, code_iri) =
        resolve_module_code(module_name)?;

    let mut overlay = Map::new();
    overlay.insert("id", Node::Str(format!("workflow/{resolved_name}")));
    overlay.insert("type", Node::Str("spo:ComputationPlan".to_string()));

    let mut code_map = Map::new();
    code_map.insert("id", Node::Str(code_iri.clone()));
    code_map.insert("type", Node::Str("spo:Code".to_string()));
    code_map.insert("name", Node::Str("fylite".to_string()));
    overlay.insert("prescribes_code", Node::Map(code_map));

    let mut merged_params: BTreeMap<String, Node> = BTreeMap::new();
    for (k, v) in inline_settings {
        merged_params.insert(k.replace('-', "_"), v.clone());
    }
    for (k, v) in extra_params {
        merged_params.insert(k.replace('-', "_"), parse_scalar_node(v));
    }
    for o in &args.open {
        merged_params.insert(o.key.replace('-', "_"), parse_scalar_node(o.literal()));
    }
    for (k, v) in sweep_params {
        merged_params.insert(k.replace('-', "_"), parse_scalar_node(v));
    }
    if !merged_params.is_empty() {
        let params: Vec<Node> = merged_params
            .into_iter()
            .map(|(k, v)| param_setting(&code_iri, &k, v))
            .collect();
        overlay.insert("parameters", Node::List(params));
    }

    let mut bindings: Vec<Node> = Vec::new();
    let mut base_dir: Option<PathBuf> = default_base_dir.map(Path::to_path_buf);

    for (port, val) in inline_inputs {
        if let Some(path_str) = val.as_str() {
            if let Some(seed_doc) = super::engine::resolve_seed_uri(path_str) {
                upsert_binding(
                    &mut bindings,
                    port,
                    port_binding_doc(port, seed_doc),
                );
                continue;
            }
            let p = match default_base_dir {
                Some(bd) if Path::new(path_str).is_relative() => bd.join(path_str),
                _ => PathBuf::from(path_str),
            };
            if let Some(doc) = data_ops::read_raw_path(&p) {
                upsert_binding(&mut bindings, port, port_binding_doc(port, doc));
            } else if port == "device" {
                if let Ok((_src, dev_doc)) = crate::cli::validate::load_device_node(path_str) {
                    upsert_binding(&mut bindings, port, port_binding_doc(port, dev_doc));
                } else {
                    upsert_binding(&mut bindings, port, port_binding_uri(port, path_str));
                }
            } else {
                upsert_binding(&mut bindings, port, port_binding_uri(port, path_str));
            }
        } else {
            upsert_binding(&mut bindings, port, port_binding_doc(port, val.clone()));
        }
    }

    if let Some(rec_spec) = args.flag("from-record") {
        let extracted = extract_docs_from_record(Path::new(rec_spec))?;
        let mut allowed: Vec<&str> = Vec::new();
        allowed.extend_from_slice(required_inputs);
        allowed.extend_from_slice(optional_inputs);
        for (port, doc) in extracted {
            if allowed.is_empty() || allowed.iter().any(|&p| p == port) {
                upsert_binding(&mut bindings, &port, port_binding_doc(&port, doc));
            }
        }
    }

    if let Some(dev_spec) = args.flag("device") {
        let (_src, dev_doc) = crate::cli::validate::load_device_node(dev_spec)?;
        upsert_binding(&mut bindings, "device", port_binding_doc("device", dev_doc));
    }

    let mut base_plan: Option<Node> = None;
    if let Some(input_path) = args.flag("input") {
        let p = Path::new(input_path);
        base_dir = Some(p.parent().unwrap_or_else(|| Path::new(".")).to_path_buf());
        let doc = data_ops::read_raw_path(p)
            .ok_or_else(|| format!("--input {input_path}: failed to read/parse document"))?;
        if is_plan_doc(&doc) {
            base_plan = Some(doc);
        } else {
            let port = ids_name_from_doc(&doc)
                .or_else(|| required_inputs.first().map(|s| (*s).to_string()))
                .unwrap_or_else(|| "equilibrium".to_string());
            upsert_binding(&mut bindings, &port, port_binding_doc(&port, doc));
        }
    }

    for item in args.all("bind") {
        let Some((port, path_str)) = item.split_once('=') else {
            return Err(format!("--bind {item}: expected port=path"));
        };
        let port = port.trim();
        let path_str = path_str.trim();
        if let Some(seed_doc) = super::engine::resolve_seed_uri(path_str) {
            upsert_binding(
                &mut bindings,
                port,
                port_binding_doc(port, seed_doc),
            );
            continue;
        }
        let p = Path::new(path_str);
        if let Some(doc) = data_ops::read_raw_path(p) {
            upsert_binding(&mut bindings, port, port_binding_doc(port, doc));
        } else {
            upsert_binding(&mut bindings, port, port_binding_uri(port, path_str));
        }
    }

    if !bindings.is_empty() {
        overlay.insert("inputs", Node::List(bindings));
    }

    let final_node = match base_plan {
        Some(bp) => Node::List(vec![bp, Node::Map(overlay)]),
        None => Node::Map(overlay),
    };
    Ok((resolved_name, code_iri, final_node, base_dir))
}

pub(crate) fn write_text_file(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(e) = std::fs::write(path, text) {
        eprintln!("fy workflow: {}: {e}", path.display());
        std::process::exit(2);
    }
}

/// Shared single-operator runner invoked by `fy run`, `fy run eq solve|analyze|em`,
/// `fy run design breakdown`, and `fy run pulse hcd|interpretive|edge`.
pub(crate) fn run_single_module(
    module_name: &str,
    args: &Args,
    extra_params: &[(&str, String)],
) {
    run_single_module_with_spec(module_name, args, &[], &[], extra_params, None, None);
}

pub(crate) fn run_single_module_with_spec(
    module_name: &str,
    args: &Args,
    inline_settings: &[(String, Node)],
    inline_inputs: &[(String, Node)],
    extra_params: &[(&str, String)],
    default_base_dir: Option<&Path>,
    provenance: Option<(&str, &Node)>,
) {
    let (resolved_name, code_iri, plan_node, base_dir) = build_module_plan_node(
        module_name,
        args,
        inline_settings,
        inline_inputs,
        extra_params,
        &[],
        default_base_dir,
    )
    .unwrap_or_else(|e| die(&e));
    let plan_text = json::to_string(&plan_node, true);

    if args.has("dry-run") {
        println!("{plan_text}");
        return;
    }

    let run = match case::run_json(&plan_text, base_dir.as_deref(), None) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("fy workflow {}: [{}] {}", resolved_name, e.code, e.message);
            std::process::exit(if e.code == -2 { 2 } else { 1 });
        }
    };

    if let Some(dir) = args.flag("record") {
        let out = Path::new(dir);
        write_text_file(&out.join("plan.jsonld"), &(plan_text + "\n"));
        write_text_file(&out.join("record.jsonld"), &run.record_json);
        if let Some((raw_text, canonical_graph)) = provenance {
            write_text_file(&out.join("input_spec.txt"), raw_text);
            write_text_file(
                &out.join("input_spec.sha256"),
                &format!("{}\n", sha256_hex(raw_text.as_bytes())),
            );
            write_text_file(
                &out.join("workflow.jsonld"),
                &(json::to_string(canonical_graph, true) + "\n"),
            );
        }
    }

    if args.has("json") {
        print!("{}", run.record_json);
    } else if let Ok(rec) = json::parse(&run.record_json) {
        let state = rec
            .get("run_state")
            .and_then(Node::as_str)
            .unwrap_or("unknown");
        let rec_id = rec.get("id").and_then(Node::as_str).unwrap_or("workflow/run");
        println!("workflow {resolved_name} ({code_iri}): id={rec_id} run_state={state}");
        if run.refused {
            if let Some(comments) = rec.get("comment").and_then(Node::as_list) {
                for c in comments {
                    if let Some(s) = c.as_str() {
                        eprintln!("  {s}");
                    }
                }
            }
        }
    } else {
        print!("{}", run.record_json);
    }

    if run.refused {
        std::process::exit(1);
    }
}

/// Parse one `--param` / `--axes` axis specification: either `key=v1,v2,...` or `key=lo:hi:n`.
pub(crate) fn expand_param_values(spec: &str) -> Result<(String, Vec<String>), String> {
    let Some((raw_key, raw_rhs)) = spec.split_once('=') else {
        return Err(format!("axis `{spec}`: expected NAME=V1,V2,... or NAME=LO:HI:N"));
    };
    let key = raw_key.trim();
    if key.is_empty() {
        return Err(format!("axis `{spec}`: empty parameter name"));
    }
    let rhs = raw_rhs.trim();
    if rhs.is_empty() {
        return Err(format!("axis `{spec}`: empty value specification"));
    }
    if rhs.contains(':') && !rhs.contains(',') {
        let parts: Vec<&str> = rhs.split(':').collect();
        if parts.len() != 3 {
            return Err(format!(
                "axis `{spec}`: range form must be NAME=LO:HI:N (three colon-separated parts)"
            ));
        }
        let lo: f64 = parts[0]
            .trim()
            .parse()
            .map_err(|_| format!("axis `{spec}`: invalid LO `{}`", parts[0]))?;
        let hi: f64 = parts[1]
            .trim()
            .parse()
            .map_err(|_| format!("axis `{spec}`: invalid HI `{}`", parts[1]))?;
        let n: usize = parts[2]
            .trim()
            .parse()
            .map_err(|_| format!("axis `{spec}`: invalid count N `{}`", parts[2]))?;
        if !(lo.is_finite() && hi.is_finite()) || n < 2 {
            return Err(format!(
                "axis `{spec}`: LO/HI must be finite and N >= 2"
            ));
        }
        let mut vals = Vec::with_capacity(n);
        for i in 0..n {
            let v = lo + (hi - lo) * (i as f64) / ((n - 1) as f64);
            vals.push(format!("{v:.6}"));
        }
        return Ok((key.to_string(), vals));
    }
    let vals: Vec<String> = rhs
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if vals.is_empty() {
        return Err(format!("axis `{spec}`: no values"));
    }
    Ok((key.to_string(), vals))
}

pub(crate) fn run_single_module_sweep(
    module_name: &str,
    args: &Args,
    inline_settings: &[(String, Node)],
    inline_inputs: &[(String, Node)],
    default_base_dir: Option<&Path>,
    provenance: Option<(&str, &Node)>,
) {
    let (resolved_name, _, _, code_iri) =
        resolve_module_code(module_name).unwrap_or_else(|e| die(&e));
    let raw_axes = args.all("param");
    if raw_axes.is_empty() || raw_axes.len() > 2 {
        die(&format!(
            "--param supports 1 or 2 sweep axes, got {}",
            raw_axes.len()
        ));
    }
    let mut axes: Vec<(String, Vec<String>)> = Vec::with_capacity(raw_axes.len());
    for raw in raw_axes {
        axes.push(expand_param_values(raw).unwrap_or_else(|e| die(&e)));
    }
    if axes.len() == 2 && axes[0].0 == axes[1].0 {
        die(&format!("--param: duplicate axis `{}`", axes[0].0));
    }

    let mut points: Vec<Vec<(String, String)>> = Vec::new();
    if axes.len() == 1 {
        for v in &axes[0].1 {
            points.push(vec![(axes[0].0.clone(), v.clone())]);
        }
    } else {
        for v0 in &axes[0].1 {
            for v1 in &axes[1].1 {
                points.push(vec![
                    (axes[0].0.clone(), v0.clone()),
                    (axes[1].0.clone(), v1.clone()),
                ]);
            }
        }
    }

    if args.has("dry-run") {
        println!(
            "workflow sweep {resolved_name}: {} point(s) across {}",
            points.len(),
            axes.iter()
                .map(|(k, v)| format!("{k}=[{}]", v.join(",")))
                .collect::<Vec<_>>()
                .join(" x ")
        );
        return;
    }

    let out_root = args.flag("record").map(PathBuf::from);
    if let Some(ref root_dir) = out_root {
        if let Some((raw_text, canonical_graph)) = provenance {
            write_text_file(&root_dir.join("input_spec.txt"), raw_text);
            write_text_file(
                &root_dir.join("input_spec.sha256"),
                &format!("{}\n", sha256_hex(raw_text.as_bytes())),
            );
            write_text_file(
                &root_dir.join("workflow.jsonld"),
                &(json::to_string(canonical_graph, true) + "\n"),
            );
        }
    }
    let mut results: Vec<Node> = Vec::with_capacity(points.len());
    let mut any_failed = false;

    for (idx, pt) in points.iter().enumerate() {
        let borrowed: Vec<(&str, String)> = pt.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        let (_, _, plan_node, base_dir) = build_module_plan_node(
            &resolved_name,
            args,
            inline_settings,
            inline_inputs,
            &[],
            &borrowed,
            default_base_dir,
        )
        .unwrap_or_else(|e| die(&e));
        let plan_text = json::to_string(&plan_node, true);
        let mut entry = Map::new();
        entry.insert("index", Node::Int(idx as i64));
        let mut coord = Map::new();
        for (k, v) in pt {
            coord.insert(k, parse_scalar_node(v));
        }
        entry.insert("params", Node::Map(coord));

        match case::run_json(&plan_text, base_dir.as_deref(), None) {
            Ok(run) => {
                if run.refused {
                    any_failed = true;
                }
                if let Some(ref root_dir) = out_root {
                    let pt_dir = root_dir.join(format!("point-{idx:03}"));
                    write_text_file(&pt_dir.join("record.jsonld"), &run.record_json);
                }
                if let Ok(rec) = json::parse(&run.record_json) {
                    entry.insert("record", rec);
                } else {
                    entry.insert("refused", Node::Bool(run.refused));
                }
            }
            Err(e) => {
                any_failed = true;
                entry.insert("error_code", Node::Int(i64::from(e.code)));
                entry.insert("error", Node::Str(e.message));
            }
        }
        results.push(Node::Map(entry));
    }

    let mut sweep = Map::new();
    sweep.insert("type", Node::Str("fylite:ModuleSweep".to_string()));
    sweep.insert("operator", Node::Str(resolved_name.clone()));
    sweep.insert("code", Node::Str(code_iri));
    sweep.insert("point_count", Node::Int(results.len() as i64));
    sweep.insert("points", Node::List(results));
    let sweep_node = Node::Map(sweep);
    let sweep_text = json::to_string(&sweep_node, true) + "\n";

    if let Some(root_dir) = out_root {
        write_text_file(&root_dir.join("sweep.jsonld"), &sweep_text);
    }
    if args.has("json") {
        print!("{sweep_text}");
    } else {
        println!(
            "workflow sweep {resolved_name}: completed {} point(s) (all_ok={})",
            points.len(),
            !any_failed
        );
    }
    if any_failed {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_param_values_supports_lists_and_linspace() {
        let (k, vals) = expand_param_values("delta=0.25:0.55:4").unwrap();
        assert_eq!(k, "delta");
        assert_eq!(vals.len(), 4);
        assert_eq!(vals[0], "0.250000");
        assert_eq!(vals[3], "0.550000");

        let (k2, vals2) = expand_param_values("closure=bgb,qlknn,tglf").unwrap();
        assert_eq!(k2, "closure");
        assert_eq!(vals2, ["bgb", "qlknn", "tglf"]);

        assert!(expand_param_values("bad").is_err());
        assert!(expand_param_values("x=1:2:1").is_err());
    }

    #[test]
    fn extract_docs_from_record_reads_input_and_output_port_bindings() {
        let tmp = std::env::temp_dir().join("fylite_module_record_test");
        let _ = std::fs::create_dir_all(&tmp);
        let rec_path = tmp.join("record.jsonld");
        let rec = r#"{
          "type": "spo:ComputationRecord",
          "inputs": [
            {
              "type": "spo:PortBinding",
              "binds_port": { "port_name": "equilibrium", "port_direction": "input" },
              "bound_to": { "type": "fyo:equilibrium", "time_slice": [{ "global_quantities": { "ip": 1.0 } }] }
            },
            {
              "type": "spo:PortBinding",
              "binds_port": { "port_name": "equilibrium", "port_direction": "output" },
              "bound_to": { "type": "fyo:equilibrium", "time_slice": [{ "global_quantities": { "ip": 2.0 } }] }
            }
          ]
        }"#;
        std::fs::write(&rec_path, rec).unwrap();
        let docs = extract_docs_from_record(&rec_path).unwrap();
        let eq = docs.get("equilibrium").expect("equilibrium extracted");
        let ip = eq
            .get("time_slice")
            .and_then(Node::as_list)
            .and_then(|l| l.first())
            .and_then(|ts| ts.get("global_quantities/ip"))
            .and_then(Node::as_f64);
        assert_eq!(ip, Some(2.0), "output IDS should supersede input IDS");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn spdata_and_module_operators_attach_recommended_views_from_outputs() {
        let read_op = find_spdata_op("spdata_read").expect("spdata_read");
        let node = enrich_op_recommended_views(data_op_to_node(read_op));
        let views = node
            .get("recommended_views")
            .and_then(Node::as_list)
            .expect("spdata_read recommended_views");
        assert!(views.iter().any(|v| v.as_str() == Some("eq2d")));
        assert!(views.iter().any(|v| v.as_str() == Some("profile")));
    }

    #[cfg(feature = "builtin-kernel")]
    #[test]
    fn module_inspect_json_shape_contains_schema_keys() {
        let spec = find_module("rf_ray").expect("rf_ray registered");
        let node = enrich_op_recommended_views(module_to_node(spec));
        assert_eq!(node.get("code").and_then(Node::as_str), Some("code/rf_ray"));
        assert_eq!(node.get("domain").and_then(Node::as_str), Some("hcd"));
        assert!(node.get("required_inputs").is_some());
        assert!(node.get("params").is_some());
    }
}

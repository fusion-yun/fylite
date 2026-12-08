//! L1 flat strongly-validated TOML/YAML configuration compiler (`MEM-FYLITE-04` Phase 1).
//!
//! Translates novice-friendly L0 mode presets (`0d-design`, `1.5d-evolve`, `reconstruct`)
//! and L1 flat TOML/YAML files using strict SI unit-suffixed names into canonical L2
//! `spo:ComputationPlan` JSON-LD documents (`code/universal_pulse` or `code/dida_reconstruct`),
//! refusing unknown keys, unprefixed mistakes, and legacy non-SI abbreviations with actionable hints.

use crate::cli::OpenArg;
use crate::corpus;
use crate::node::{Map, Node};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    ZeroDDesign,
    OneFiveDEvolve,
    Reconstruct,
    FixedBoundary,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ZeroDDesign => "0d-design",
            Self::OneFiveDEvolve => "1.5d-evolve",
            Self::Reconstruct => "reconstruct",
            Self::FixedBoundary => "fixed-boundary",
        }
    }

    pub fn code_id(self) -> &'static str {
        match self {
            Self::ZeroDDesign | Self::OneFiveDEvolve => "code/universal_pulse",
            Self::Reconstruct => "code/dida_reconstruct",
            Self::FixedBoundary => "code/fixed_boundary",
        }
    }
}

pub fn parse_mode(s: &str) -> Option<Mode> {
    match s.trim() {
        "0d-design" => Some(Mode::ZeroDDesign),
        "1.5d-evolve" => Some(Mode::OneFiveDEvolve),
        "reconstruct" => Some(Mode::Reconstruct),
        "fixed-boundary" => Some(Mode::FixedBoundary),
        _ => None,
    }
}

#[derive(Clone, Debug, Default)]
pub struct PlasmaSection {
    pub ip_a: Option<f64>,
    pub b0_t: Option<f64>,
    pub te0_ev: Option<f64>,
    pub ti0_ev: Option<f64>,
    pub ne0_m3: Option<f64>,
    pub r0_m: Option<f64>,
    pub a_m: Option<f64>,
    pub elongation: Option<f64>,
    pub delta_upper: Option<f64>,
    pub delta_lower: Option<f64>,
    pub n_cells: Option<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct HeatingSection {
    pub p_ec_w: Option<f64>,
    pub p_nbi_w: Option<f64>,
    pub p_icrh_w: Option<f64>,
    pub p_lh_w: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct TimeSection {
    pub t_start_s: Option<f64>,
    pub t_end_s: Option<f64>,
    pub dt_s: Option<f64>,
    pub maximum_steps: Option<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct ReconstructSection {
    pub observations: Option<String>,
    pub probes: Option<bool>,
    pub curvature_prior: Option<f64>,
    pub shot: Option<i64>,
    pub time_s: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhysicsClosureSection {
    pub predictive_particle_transport: bool,
    pub multispecies_impurity_transport: bool,
    pub coupled_sol_divertor: bool,
    pub eped_pedestal_coupling: bool,
    pub allow_pedestal_fallback: bool,
    pub disruption_quench_handoff: bool,
}

impl PhysicsClosureSection {
    pub fn full() -> Self {
        Self {
            predictive_particle_transport: true,
            multispecies_impurity_transport: true,
            coupled_sol_divertor: true,
            eped_pedestal_coupling: true,
            allow_pedestal_fallback: true,
            disruption_quench_handoff: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StartupSection {
    pub burnthrough: bool,
    pub v_loop_v: Option<f64>,
    pub prefill_pa: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct FixedBoundarySection {
    pub nr: Option<usize>,
    pub nz: Option<usize>,
    pub method: Option<String>,
    pub pprime_pa_wb: Option<f64>,
    pub ffprim_t2m2_wb: Option<f64>,
    pub hold_ip: Option<bool>,
}

#[derive(Clone, Debug)]
pub struct L1Config {
    pub mode: Mode,
    pub device: String,
    pub plasma: PlasmaSection,
    pub heating: HeatingSection,
    pub time: TimeSection,
    pub fidelity: BTreeMap<String, String>,
    pub physics_closure: Option<PhysicsClosureSection>,
    pub startup: Option<StartupSection>,
    pub reconstruct: ReconstructSection,
    pub fixed_boundary: FixedBoundarySection,
}

const TOP_KEYS: &[&str] = &[
    "mode",
    "device",
    "plasma",
    "heating",
    "time",
    "fidelity",
    "physics_closure",
    "startup",
    "reconstruct",
    "fixed_boundary",
];

const PLASMA_KEYS: &[&str] = &[
    "ip_a",
    "b0_t",
    "te0_ev",
    "ti0_ev",
    "ne0_m3",
    "r0_m",
    "a_m",
    "elongation",
    "delta_upper",
    "delta_lower",
    "n_cells",
];

const HEATING_KEYS: &[&str] = &["p_ec_w", "p_nbi_w", "p_icrh_w", "p_lh_w"];

const TIME_KEYS: &[&str] = &["t_start_s", "t_end_s", "dt_s", "maximum_steps"];

const FIDELITY_KEYS: &[&str] = &[
    "equilibrium",
    "current",
    "transport",
    "fast_ions",
    "pedestal_boundary",
    "mhd",
    "circuit",
    "fuelling_radiation",
];

const PHYSICS_CLOSURE_KEYS: &[&str] = &[
    "predictive_particle_transport",
    "multispecies_impurity_transport",
    "coupled_sol_divertor",
    "eped_pedestal_coupling",
    "allow_pedestal_fallback",
    "disruption_quench_handoff",
];

const STARTUP_KEYS: &[&str] = &["burnthrough", "v_loop_v", "prefill_pa"];

const RECONSTRUCT_KEYS: &[&str] = &[
    "observations",
    "probes",
    "curvature_prior",
    "shot",
    "time_s",
];

const FIXED_BOUNDARY_KEYS: &[&str] = &[
    "nr",
    "nz",
    "method",
    "pprime_pa_wb",
    "ffprim_t2m2_wb",
    "hold_ip",
];

const LEGACY_HINTS: &[(&str, &str)] = &[
    ("rmaj", "use `[plasma].r0_m` [m] (major radius, not aspect ratio `R0/a`)"),
    ("amin", "use `[plasma].a_m` [m]"),
    ("ip", "use `[plasma].ip_a` [A] (note: legacy `ip` was in kA, 1 kA = 1e3 A)"),
    ("te0", "use `[plasma].te0_ev` [eV] (note: legacy `te0` was in keV, 1 keV = 1e3 eV)"),
    ("ti0", "use `[plasma].ti0_ev` [eV] (note: legacy `ti0` was in keV, 1 keV = 1e3 eV)"),
    ("ne0", "use `[plasma].ne0_m3` [m^-3] (note: legacy `ne0` was in 1e19 m^-3)"),
    ("pe", "use `[heating].p_ec_w` [W] (note: legacy `pe` was in MW, 1 MW = 1e6 W)"),
    ("pec", "use `[heating].p_ec_w` [W]"),
    ("pi", "use `[heating].p_nbi_w` [W] (note: legacy `pi` was in MW, 1 MW = 1e6 W)"),
    ("pnbi", "use `[heating].p_nbi_w` [W]"),
    ("picrh", "use `[heating].p_icrh_w` [W]"),
    ("plh", "use `[heating].p_lh_w` [W]"),
    ("bunit", "use `[plasma].b0_t` [T]"),
    ("btor", "use `[plasma].b0_t` [T]"),
    ("b0", "use `[plasma].b0_t` [T]"),
    ("kappa", "use `[plasma].elongation`"),
    ("delta", "use `[plasma].delta_upper` and `[plasma].delta_lower`"),
    ("nsteps", "use `[time].maximum_steps`"),
    ("dt", "use `[time].dt_s` [s]"),
    ("t_end", "use `[time].t_end_s` [s]"),
    ("t_start", "use `[time].t_start_s` [s]"),
];

fn unknown_key_error(scope: &str, key: &str, allowed: &[&str]) -> String {
    let norm = key.trim().to_ascii_lowercase().replace('-', "_");
    if let Some((_, hint)) = LEGACY_HINTS.iter().find(|(old, _)| *old == norm) {
        return format!("{scope}: unknown key `{key}` ({hint})");
    }
    let near = corpus::nearest(&norm, allowed, 3);
    if near.is_empty() {
        format!(
            "{scope}: unknown key `{key}`; allowed keys: {}",
            allowed.join(", ")
        )
    } else {
        format!(
            "{scope}: unknown key `{key}`; did you mean {}?",
            near.join(", ")
        )
    }
}

fn toml_item_to_node(item: &toml_edit::Item) -> Result<Node, String> {
    use toml_edit::{Item, Value};
    fn value_to_node(v: &Value) -> Result<Node, String> {
        Ok(match v {
            Value::String(s) => Node::Str(s.value().clone()),
            Value::Integer(i) => Node::Int(*i.value()),
            Value::Float(f) => Node::Float(*f.value()),
            Value::Boolean(b) => Node::Bool(*b.value()),
            Value::Array(arr) => {
                let mut out = Vec::with_capacity(arr.len());
                for el in arr.iter() {
                    out.push(value_to_node(el)?);
                }
                Node::List(out)
            }
            Value::InlineTable(tbl) => {
                let mut m = Map::new();
                for (k, val) in tbl.iter() {
                    m.insert(k.to_string(), value_to_node(val)?);
                }
                Node::Map(m)
            }
            Value::Datetime(dt) => Node::Str(dt.value().to_string()),
        })
    }
    Ok(match item {
        Item::None => Node::Null,
        Item::Value(v) => value_to_node(v)?,
        Item::Table(tbl) => {
            let mut m = Map::new();
            for (k, val) in tbl.iter() {
                m.insert(k.to_string(), toml_item_to_node(val)?);
            }
            Node::Map(m)
        }
        Item::ArrayOfTables(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for tbl in arr.iter() {
                let mut m = Map::new();
                for (k, val) in tbl.iter() {
                    m.insert(k.to_string(), toml_item_to_node(val)?);
                }
                out.push(Node::Map(m));
            }
            Node::List(out)
        }
    })
}

fn req_f64(n: &Node, where_: &str) -> Result<f64, String> {
    n.as_f64()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("{where_}: expected a finite number"))
}

fn req_usize(n: &Node, where_: &str) -> Result<usize, String> {
    let v = n
        .as_i64()
        .ok_or_else(|| format!("{where_}: expected an integer"))?;
    usize::try_from(v).map_err(|_| format!("{where_}: expected a non-negative integer, got {v}"))
}

fn req_str<'a>(n: &'a Node, where_: &str) -> Result<&'a str, String> {
    n.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{where_}: expected a non-empty string"))
}

/// Returns true if a YAML/JSON document looks like an L1 configuration (top-level `mode` without `@type`/`type`).
pub fn looks_like_l1_yaml(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Some(node) = crate::data_ops::read_raw_text(&text) else {
        return false;
    };
    let Some(m) = node.as_map() else {
        return false;
    };
    m.get("mode").is_some() && m.get("type").is_none() && m.get("@type").is_none()
}

pub fn default_for_mode(mode: Mode, device: Option<&str>) -> L1Config {
    let dev = device
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("generic-d")
        .to_string();
    let time = match mode {
        Mode::ZeroDDesign => TimeSection {
            t_start_s: Some(0.0),
            t_end_s: Some(0.1),
            dt_s: Some(0.02),
            maximum_steps: Some(200),
        },
        Mode::OneFiveDEvolve => TimeSection {
            t_start_s: Some(0.0),
            t_end_s: Some(0.7),
            dt_s: Some(0.04),
            maximum_steps: Some(400),
        },
        Mode::Reconstruct | Mode::FixedBoundary => TimeSection::default(),
    };
    L1Config {
        mode,
        device: dev,
        plasma: PlasmaSection::default(),
        heating: HeatingSection::default(),
        time,
        fidelity: BTreeMap::new(),
        physics_closure: None,
        startup: None,
        reconstruct: ReconstructSection::default(),
        fixed_boundary: FixedBoundarySection::default(),
    }
}

pub fn parse_file(path: &Path) -> Result<L1Config, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_yaml = matches!(ext.as_str(), "yaml" | "yml");
    if !is_yaml && ext != "toml" {
        return Err(format!(
            "{}: L1 config expects .toml, .yaml, or .yml extension",
            path.display()
        ));
    }
    parse_text(&text, is_yaml, &path.display().to_string())
}

pub fn parse_text(text: &str, is_yaml: bool, where_: &str) -> Result<L1Config, String> {
    let root = if is_yaml {
        crate::data_ops::read_raw_text(text)
            .ok_or_else(|| format!("{where_}: failed to parse YAML L1 config"))?
    } else {
        let doc = toml_edit::Document::parse(text)
            .map_err(|e| format!("{where_}: TOML syntax error: {e}"))?;
        toml_item_to_node(doc.as_item())?
    };

    let Some(map) = root.as_map() else {
        return Err(format!("{where_}: L1 config root must be a table/mapping"));
    };
    for (k, _) in map.iter() {
        if !TOP_KEYS.contains(&k) {
            return Err(unknown_key_error(where_, k, TOP_KEYS));
        }
    }

    let mode_raw = map
        .get("mode")
        .ok_or_else(|| format!("{where_}: missing required top-level key `mode` (one of: 0d-design, 1.5d-evolve, reconstruct, fixed-boundary)"))?;
    let mode_str = req_str(mode_raw, &format!("{where_}.mode"))?;
    let mode = parse_mode(mode_str).ok_or_else(|| {
        let near = corpus::nearest(mode_str, &["0d-design", "1.5d-evolve", "reconstruct", "fixed-boundary"], 2);
        let hint = if near.is_empty() {
            String::new()
        } else {
            format!("; did you mean {}?", near.join(", "))
        };
        format!("{where_}.mode: unknown mode `{mode_str}` (expected `0d-design`, `1.5d-evolve`, `reconstruct`, or `fixed-boundary`){hint}")
    })?;

    let mut cfg = default_for_mode(mode, None);
    if let Some(dev) = map.get("device") {
        cfg.device = req_str(dev, &format!("{where_}.device"))?.to_string();
    }

    if let Some(p_node) = map.get("plasma") {
        let Some(pm) = p_node.as_map() else {
            return Err(format!("{where_}.plasma: expected a table/mapping"));
        };
        for (k, v) in pm.iter() {
            let loc = format!("{where_}.plasma.{k}");
            if !PLASMA_KEYS.contains(&k) {
                return Err(unknown_key_error(&format!("{where_}.plasma"), k, PLASMA_KEYS));
            }
            match k {
                "ip_a" => cfg.plasma.ip_a = Some(req_f64(v, &loc)?),
                "b0_t" => cfg.plasma.b0_t = Some(req_f64(v, &loc)?),
                "te0_ev" => cfg.plasma.te0_ev = Some(req_f64(v, &loc)?),
                "ti0_ev" => cfg.plasma.ti0_ev = Some(req_f64(v, &loc)?),
                "ne0_m3" => cfg.plasma.ne0_m3 = Some(req_f64(v, &loc)?),
                "r0_m" => cfg.plasma.r0_m = Some(req_f64(v, &loc)?),
                "a_m" => cfg.plasma.a_m = Some(req_f64(v, &loc)?),
                "elongation" => cfg.plasma.elongation = Some(req_f64(v, &loc)?),
                "delta_upper" => cfg.plasma.delta_upper = Some(req_f64(v, &loc)?),
                "delta_lower" => cfg.plasma.delta_lower = Some(req_f64(v, &loc)?),
                "n_cells" => cfg.plasma.n_cells = Some(req_usize(v, &loc)?),
                _ => {}
            }
        }
    }

    if let Some(h_node) = map.get("heating") {
        let Some(hm) = h_node.as_map() else {
            return Err(format!("{where_}.heating: expected a table/mapping"));
        };
        for (k, v) in hm.iter() {
            let loc = format!("{where_}.heating.{k}");
            if !HEATING_KEYS.contains(&k) {
                return Err(unknown_key_error(&format!("{where_}.heating"), k, HEATING_KEYS));
            }
            match k {
                "p_ec_w" => cfg.heating.p_ec_w = Some(req_f64(v, &loc)?),
                "p_nbi_w" => cfg.heating.p_nbi_w = Some(req_f64(v, &loc)?),
                "p_icrh_w" => cfg.heating.p_icrh_w = Some(req_f64(v, &loc)?),
                "p_lh_w" => cfg.heating.p_lh_w = Some(req_f64(v, &loc)?),
                _ => {}
            }
        }
    }

    if let Some(t_node) = map.get("time") {
        let Some(tm) = t_node.as_map() else {
            return Err(format!("{where_}.time: expected a table/mapping"));
        };
        for (k, v) in tm.iter() {
            let loc = format!("{where_}.time.{k}");
            if !TIME_KEYS.contains(&k) {
                return Err(unknown_key_error(&format!("{where_}.time"), k, TIME_KEYS));
            }
            match k {
                "t_start_s" => cfg.time.t_start_s = Some(req_f64(v, &loc)?),
                "t_end_s" => cfg.time.t_end_s = Some(req_f64(v, &loc)?),
                "dt_s" => cfg.time.dt_s = Some(req_f64(v, &loc)?),
                "maximum_steps" => cfg.time.maximum_steps = Some(req_usize(v, &loc)?),
                _ => {}
            }
        }
    }

    if let Some(f_node) = map.get("fidelity") {
        let Some(fm) = f_node.as_map() else {
            return Err(format!("{where_}.fidelity: expected a table/mapping"));
        };
        for (k, v) in fm.iter() {
            let loc = format!("{where_}.fidelity.{k}");
            if !FIDELITY_KEYS.contains(&k) {
                return Err(unknown_key_error(&format!("{where_}.fidelity"), k, FIDELITY_KEYS));
            }
            let tier = req_str(v, &loc)?;
            if !matches!(tier, "fast" | "normal") {
                return Err(format!("{loc}: fidelity tier must be `fast` or `normal`, got `{tier}`"));
            }
            cfg.fidelity.insert(k.to_string(), tier.to_string());
        }
    }

    if let Some(r_node) = map.get("reconstruct") {
        let Some(rm) = r_node.as_map() else {
            return Err(format!("{where_}.reconstruct: expected a table/mapping"));
        };
        for (k, v) in rm.iter() {
            let loc = format!("{where_}.reconstruct.{k}");
            if !RECONSTRUCT_KEYS.contains(&k) {
                return Err(unknown_key_error(
                    &format!("{where_}.reconstruct"),
                    k,
                    RECONSTRUCT_KEYS,
                ));
            }
            match k {
                "observations" => cfg.reconstruct.observations = Some(req_str(v, &loc)?.to_string()),
                "probes" => {
                    let b = match v {
                        Node::Bool(b) => *b,
                        _ => return Err(format!("{loc}: expected boolean")),
                    };
                    cfg.reconstruct.probes = Some(b);
                }
                "curvature_prior" => cfg.reconstruct.curvature_prior = Some(req_f64(v, &loc)?),
                "shot" => {
                    cfg.reconstruct.shot = Some(
                        v.as_i64()
                            .ok_or_else(|| format!("{loc}: expected integer shot number"))?,
                    )
                }
                "time_s" => cfg.reconstruct.time_s = Some(req_f64(v, &loc)?),
                _ => {}
            }
        }
    }

    if let Some(pc_node) = map.get("physics_closure") {
        let loc = format!("{where_}.physics_closure");
        if let Some(preset) = pc_node.as_str() {
            cfg.physics_closure = Some(match preset.trim() {
                "standard" => PhysicsClosureSection::default(),
                "full" => PhysicsClosureSection::full(),
                other => {
                    return Err(format!(
                        "{loc}: expected `standard` or `full`, got `{other}`"
                    ))
                }
            });
        } else if let Some(pcm) = pc_node.as_map() {
            let mut pc = PhysicsClosureSection::default();
            for (k, v) in pcm.iter() {
                let kloc = format!("{loc}.{k}");
                if !PHYSICS_CLOSURE_KEYS.contains(&k) {
                    return Err(unknown_key_error(&loc, k, PHYSICS_CLOSURE_KEYS));
                }
                let Node::Bool(b) = v else {
                    return Err(format!("{kloc}: expected boolean"));
                };
                match k {
                    "predictive_particle_transport" => pc.predictive_particle_transport = *b,
                    "multispecies_impurity_transport" => pc.multispecies_impurity_transport = *b,
                    "coupled_sol_divertor" => pc.coupled_sol_divertor = *b,
                    "eped_pedestal_coupling" => pc.eped_pedestal_coupling = *b,
                    "allow_pedestal_fallback" => pc.allow_pedestal_fallback = *b,
                    "disruption_quench_handoff" => pc.disruption_quench_handoff = *b,
                    _ => {}
                }
            }
            cfg.physics_closure = Some(pc);
        } else {
            return Err(format!(
                "{loc}: expected `standard`, `full`, or a boolean table/mapping"
            ));
        }
    }

    if let Some(st_node) = map.get("startup") {
        let loc = format!("{where_}.startup");
        let stm = st_node
            .as_map()
            .ok_or_else(|| format!("{loc}: expected table/mapping"))?;
        let mut st = StartupSection::default();
        for (k, v) in stm.iter() {
            let kloc = format!("{loc}.{k}");
            if !STARTUP_KEYS.contains(&k) {
                return Err(unknown_key_error(&loc, k, STARTUP_KEYS));
            }
            match k {
                "burnthrough" => {
                    let Node::Bool(b) = v else {
                        return Err(format!("{kloc}: expected boolean"));
                    };
                    st.burnthrough = *b;
                }
                "v_loop_v" => {
                    let val = req_f64(v, &kloc)?;
                    if !(0.5..=100.0).contains(&val) {
                        return Err(format!("{kloc}: must lie in [0.5, 100.0] V, got {val}"));
                    }
                    st.v_loop_v = Some(val);
                }
                "prefill_pa" => {
                    let val = req_f64(v, &kloc)?;
                    if !(1.0e-5..=1.0).contains(&val) {
                        return Err(format!("{kloc}: must lie in [1e-5, 1.0] Pa, got {val}"));
                    }
                    st.prefill_pa = Some(val);
                }
                _ => {}
            }
        }
        cfg.startup = Some(st);
    }

    if let Some(fb_node) = map.get("fixed_boundary") {
        let loc = format!("{where_}.fixed_boundary");
        let fbm = fb_node
            .as_map()
            .ok_or_else(|| format!("{loc}: expected table/mapping"))?;
        for (k, v) in fbm.iter() {
            let kloc = format!("{loc}.{k}");
            if !FIXED_BOUNDARY_KEYS.contains(&k) {
                return Err(unknown_key_error(&loc, k, FIXED_BOUNDARY_KEYS));
            }
            match k {
                "nr" => {
                    let nr = req_usize(v, &kloc)?;
                    if nr < 17 || nr > 513 {
                        return Err(format!("{kloc}: must lie in [17, 513], got {nr}"));
                    }
                    cfg.fixed_boundary.nr = Some(nr);
                }
                "nz" => {
                    let nz = req_usize(v, &kloc)?;
                    if nz < 17 || nz > 513 {
                        return Err(format!("{kloc}: must lie in [17, 513], got {nz}"));
                    }
                    cfg.fixed_boundary.nz = Some(nz);
                }
                "method" => {
                    let m = req_str(v, &kloc)?;
                    if !matches!(m, "uniform_fdm" | "spectral" | "mapped") {
                        return Err(format!(
                            "{kloc}: expected `uniform_fdm`, `spectral`, or `mapped`, got `{m}`"
                        ));
                    }
                    cfg.fixed_boundary.method = Some(m.to_string());
                }
                "pprime_pa_wb" => cfg.fixed_boundary.pprime_pa_wb = Some(req_f64(v, &kloc)?),
                "ffprim_t2m2_wb" => cfg.fixed_boundary.ffprim_t2m2_wb = Some(req_f64(v, &kloc)?),
                "hold_ip" => {
                    let Node::Bool(b) = v else {
                        return Err(format!("{kloc}: expected boolean"));
                    };
                    cfg.fixed_boundary.hold_ip = Some(*b);
                }
                _ => {}
            }
        }
    }

    Ok(cfg)
}

/// Apply open CLI overrides (e.g. `--ip_a 1.5e6`, `--t_end_s 0.2`) to an L1 config,
/// failing loudly on unknown or non-SI keys.
pub fn apply_cli_overrides(cfg: &mut L1Config, open: &[OpenArg]) -> Result<(), String> {
    let mut all_keys: Vec<&str> = Vec::new();
    all_keys.extend_from_slice(PLASMA_KEYS);
    all_keys.extend_from_slice(HEATING_KEYS);
    all_keys.extend_from_slice(TIME_KEYS);
    all_keys.extend_from_slice(RECONSTRUCT_KEYS);
    all_keys.extend_from_slice(FIXED_BOUNDARY_KEYS);
    for arg in open {
        let k = corpus::normalize(&arg.key);
        let raw = arg.literal();
        let parse_f64 = || -> Result<f64, String> {
            raw.parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("--{}: expected finite number, got {raw:?}", arg.key))
        };
        let parse_usize = || -> Result<usize, String> {
            raw.parse::<usize>()
                .map_err(|_| format!("--{}: expected non-negative integer, got {raw:?}", arg.key))
        };
        match k.as_str() {
            "ip_a" => cfg.plasma.ip_a = Some(parse_f64()?),
            "b0_t" => cfg.plasma.b0_t = Some(parse_f64()?),
            "te0_ev" => cfg.plasma.te0_ev = Some(parse_f64()?),
            "ti0_ev" => cfg.plasma.ti0_ev = Some(parse_f64()?),
            "ne0_m3" => cfg.plasma.ne0_m3 = Some(parse_f64()?),
            "r0_m" => cfg.plasma.r0_m = Some(parse_f64()?),
            "a_m" => cfg.plasma.a_m = Some(parse_f64()?),
            "elongation" => cfg.plasma.elongation = Some(parse_f64()?),
            "delta_upper" => cfg.plasma.delta_upper = Some(parse_f64()?),
            "delta_lower" => cfg.plasma.delta_lower = Some(parse_f64()?),
            "n_cells" => cfg.plasma.n_cells = Some(parse_usize()?),
            "p_ec_w" => cfg.heating.p_ec_w = Some(parse_f64()?),
            "p_nbi_w" => cfg.heating.p_nbi_w = Some(parse_f64()?),
            "p_icrh_w" => cfg.heating.p_icrh_w = Some(parse_f64()?),
            "p_lh_w" => cfg.heating.p_lh_w = Some(parse_f64()?),
            "t_start_s" => cfg.time.t_start_s = Some(parse_f64()?),
            "t_end_s" => cfg.time.t_end_s = Some(parse_f64()?),
            "dt_s" => cfg.time.dt_s = Some(parse_f64()?),
            "maximum_steps" => cfg.time.maximum_steps = Some(parse_usize()?),
            "observations" => cfg.reconstruct.observations = Some(raw.to_string()),
            "probes" => {
                let b = matches!(raw, "true" | "1");
                if !matches!(raw, "true" | "false" | "1" | "0") {
                    return Err(format!("--{}: expected boolean, got {raw:?}", arg.key));
                }
                cfg.reconstruct.probes = Some(b);
            }
            "curvature_prior" => cfg.reconstruct.curvature_prior = Some(parse_f64()?),
            "nr" => cfg.fixed_boundary.nr = Some(parse_usize()?),
            "nz" => cfg.fixed_boundary.nz = Some(parse_usize()?),
            "method" => cfg.fixed_boundary.method = Some(raw.to_string()),
            "pprime_pa_wb" => cfg.fixed_boundary.pprime_pa_wb = Some(parse_f64()?),
            "ffprim_t2m2_wb" => cfg.fixed_boundary.ffprim_t2m2_wb = Some(parse_f64()?),
            _ => return Err(unknown_key_error(&format!("fy run {}", cfg.mode.as_str()), &k, &all_keys)),
        }
    }
    Ok(())
}

fn device_defaults_from_doc(device_doc: &Node) -> (f64, f64, f64, f64, f64, Vec<String>) {
    let tf_r0 = device_doc
        .get("tf")
        .and_then(|t| t.get("r0"))
        .and_then(Node::as_f64)
        .filter(|v| v.is_finite() && *v > 0.0);
    let tf_rb = device_doc
        .get("tf")
        .and_then(|t| t.get("b_field_phi_vacuum_r"))
        .and_then(|b| b.get("data"))
        .and_then(|d| d.as_list().and_then(|l| l.first()).and_then(Node::as_f64))
        .filter(|v| v.is_finite() && *v != 0.0);
    let lim_bounds = device_doc
        .get("wall")
        .and_then(|w| w.get("description_2d"))
        .and_then(Node::as_list)
        .and_then(|l| l.first())
        .and_then(|d| d.get("limiter"))
        .and_then(|l| l.get("unit"))
        .and_then(Node::as_list)
        .and_then(|l| l.first())
        .and_then(|u| u.get("outline"))
        .and_then(|o| {
            let rs: Vec<f64> = o.get("r").and_then(Node::as_list)?
                .iter().filter_map(Node::as_f64).collect();
            let zs: Vec<f64> = o.get("z").and_then(Node::as_list)?
                .iter().filter_map(Node::as_f64).collect();
            if rs.len() >= 3 && rs.len() == zs.len() {
                let (mut rmin, mut rmax) = (f64::INFINITY, f64::NEG_INFINITY);
                let (mut zmin, mut zmax) = (f64::INFINITY, f64::NEG_INFINITY);
                for (&r, &z) in rs.iter().zip(&zs) {
                    rmin = rmin.min(r);
                    rmax = rmax.max(r);
                    zmin = zmin.min(z);
                    zmax = zmax.max(z);
                }
                let r_geo = 0.5 * (rmin + rmax);
                let a_wall = 0.5 * (rmax - rmin);
                let kap = if a_wall > 0.0 { 0.5 * (zmax - zmin) / a_wall } else { 1.7 };
                Some((r_geo, (a_wall * 0.88).max(0.1), kap.clamp(1.1, 2.4)))
            } else {
                None
            }
        });
    let r0 = tf_r0
        .or_else(|| lim_bounds.map(|b| b.0))
        .unwrap_or(1.85);
    let a = lim_bounds.map(|b| b.1).unwrap_or(0.45);
    let b0 = tf_rb.map(|rb| rb / r0).unwrap_or(-2.5);
    let kappa = lim_bounds.map(|b| b.2 * 0.92).unwrap_or(1.7);
    let ip_default = (a * a * b0.abs() * 0.85e6).clamp(4.0e5, 1.5e7);
    let coil_names: Vec<String> = device_doc
        .get("pf_active")
        .and_then(|p| p.get("coil"))
        .and_then(Node::as_list)
        .map(|coils| {
            coils
                .iter()
                .filter_map(|c| c.get("name").and_then(Node::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_else(|| vec!["PF1U".into(), "PF2L".into()]);
    (r0, a, b0, kappa.clamp(1.2, 2.2), ip_default, coil_names)
}

/// Compile a validated L1 configuration + loaded device document into a canonical L2
/// `spo:ComputationPlan` JSON-LD `Node`.
pub fn compile_to_plan_node(cfg: &L1Config, device_doc: &Node) -> Result<Node, String> {
    let (def_r0, def_a, def_b0, def_kappa, def_ip, coil_names) = device_defaults_from_doc(device_doc);

    let r0_m = cfg.plasma.r0_m.unwrap_or(def_r0);
    let a_m = cfg.plasma.a_m.unwrap_or(def_a);
    let b0_t = cfg.plasma.b0_t.unwrap_or(def_b0);
    let elongation = cfg.plasma.elongation.unwrap_or(def_kappa);
    let delta_upper = cfg.plasma.delta_upper.unwrap_or(0.35);
    let delta_lower = cfg.plasma.delta_lower.unwrap_or(0.35);
    let ip_a = cfg.plasma.ip_a.unwrap_or(def_ip);
    let te0_ev = cfg.plasma.te0_ev.unwrap_or(3500.0);
    let ti0_ev = cfg.plasma.ti0_ev.unwrap_or(3000.0);
    let ne0_m3 = cfg.plasma.ne0_m3.unwrap_or(4.5e19);
    let n_cells = cfg.plasma.n_cells.unwrap_or(12);

    if !(r0_m > 0.0 && a_m > 0.0 && a_m < r0_m) {
        return Err(format!("invalid plasma geometry: require 0 < a_m ({a_m}) < r0_m ({r0_m})"));
    }
    if !(b0_t.is_finite() && b0_t.abs() > 0.0) {
        return Err(format!("invalid toroidal field b0_t={b0_t} [T]"));
    }
    if !(ip_a > 0.0 && te0_ev > 0.0 && ti0_ev > 0.0 && ne0_m3 > 0.0) {
        return Err("ip_a, te0_ev, ti0_ev, and ne0_m3 must all be strictly positive".into());
    }
    if n_cells < 3 {
        return Err(format!("n_cells must be >= 3, got {n_cells}"));
    }

    let mut device_bound: serde_json::Value =
        serde_json::from_str(&crate::json::to_string(device_doc, false))
            .map_err(|e| format!("serialize device document: {e}"))?;
    if let Some(obj) = device_bound.as_object_mut() {
        obj.entry("@id".to_string())
            .or_insert_with(|| serde_json::json!(format!("urn:fylite:device:{}", cfg.device)));
        obj.entry("wall_material".to_string())
            .or_insert_with(|| serde_json::json!("W"));
    }

    let plan_val = match cfg.mode {
        Mode::ZeroDDesign | Mode::OneFiveDEvolve => {
            let t_start = cfg.time.t_start_s.unwrap_or(0.0);
            let t_end = cfg.time.t_end_s.unwrap_or(if cfg.mode == Mode::ZeroDDesign { 0.1 } else { 0.7 });
            let dt = cfg.time.dt_s.unwrap_or(0.02);
            let max_steps = cfg.time.maximum_steps.unwrap_or(400);
            if !(t_start.is_finite() && t_end > t_start && dt > 0.0) {
                return Err(format!(
                    "invalid time window: require t_end_s ({t_end}) > t_start_s ({t_start}) and dt_s ({dt}) > 0"
                ));
            }
            let tier = if cfg.mode == Mode::ZeroDDesign { "fast" } else { "normal" };
            let p_ec = cfg.heating.p_ec_w.unwrap_or(2.0e6);
            let p_nbi = cfg.heating.p_nbi_w.unwrap_or(0.0);
            let p_icrh = cfg.heating.p_icrh_w.unwrap_or(0.0);
            let p_lh = cfg.heating.p_lh_w.unwrap_or(0.0);
            if [p_ec, p_nbi, p_icrh, p_lh].iter().any(|p| *p < 0.0 || !p.is_finite()) {
                return Err("heating powers (p_ec_w, p_nbi_w, p_icrh_w, p_lh_w) must be non-negative and finite".into());
            }

            let mut channels = serde_json::Map::new();
            channels.insert(
                "d_gas".into(),
                serde_json::json!({
                    "kind": "gas",
                    "actuator": "gas_d",
                    "species": "D",
                    "waveforms": {
                        "particles_per_s": {
                            "interpolation": "linear",
                            "samples": [[t_start, 5.0e19], [t_end, 5.0e19]]
                        }
                    }
                }),
            );
            channels.insert(
                "t_gas".into(),
                serde_json::json!({
                    "kind": "gas",
                    "actuator": "gas_t",
                    "species": "T",
                    "waveforms": {
                        "particles_per_s": {
                            "interpolation": "linear",
                            "samples": [[t_start, 5.0e19], [t_end, 5.0e19]]
                        }
                    }
                }),
            );
            if p_ec > 0.0 || (p_nbi == 0.0 && p_icrh == 0.0 && p_lh == 0.0) {
                channels.insert(
                    "ec".into(),
                    serde_json::json!({
                        "kind": "ec_launcher",
                        "actuator": "gyrotron",
                        "waveforms": {
                            "power_w": { "interpolation": "linear", "samples": [[t_start, p_ec], [t_end, p_ec]] },
                            "poloidal_angle_rad": { "interpolation": "hold", "samples": [[t_start, 0.0], [t_end, 0.0]] },
                            "toroidal_angle_rad": { "interpolation": "hold", "samples": [[t_start, 0.15], [t_end, 0.15]] }
                        }
                    }),
                );
            }
            if p_nbi > 0.0 {
                channels.insert(
                    "nbi".into(),
                    serde_json::json!({
                        "kind": "nbi_energy_component",
                        "actuator": "nbi1",
                        "waveforms": {
                            "power_w": { "interpolation": "linear", "samples": [[t_start, p_nbi], [t_end, p_nbi]] },
                            "energy_ev": { "interpolation": "hold", "samples": [[t_start, 8.0e4], [t_end, 8.0e4]] }
                        }
                    }),
                );
            }
            if p_icrh > 0.0 {
                channels.insert(
                    "icrf".into(),
                    serde_json::json!({
                        "kind": "icrh_launcher",
                        "actuator": "icrh",
                        "waveforms": {
                            "power_w": { "interpolation": "linear", "samples": [[t_start, p_icrh], [t_end, p_icrh]] }
                        }
                    }),
                );
            }
            if p_lh > 0.0 {
                channels.insert(
                    "lh".into(),
                    serde_json::json!({
                        "kind": "lhcd_launcher",
                        "actuator": "lh",
                        "waveforms": {
                            "power_w": { "interpolation": "linear", "samples": [[t_start, p_lh], [t_end, p_lh]] }
                        }
                    }),
                );
            }

            let t_mid = t_start + 0.5 * (t_end - t_start);
            let mut launch = serde_json::json!({
                "tier": tier,
                "shape": {
                    "r0_m": r0_m,
                    "z0_m": 0.0,
                    "a_m": a_m,
                    "elongation": elongation,
                    "delta_upper": delta_upper,
                    "delta_lower": delta_lower
                },
                "reference_field_t": if cfg.mode == Mode::ZeroDDesign { b0_t.abs() } else { b0_t },
                "n_cells": n_cells,
                "initial_ip_a": ip_a,
                "target_ip_waveform": [[t_start, ip_a], [t_mid, ip_a], [t_end, ip_a]],
                "initial_te_ev": te0_ev,
                "initial_ti_ev": ti0_ev,
                "initial_ne_m3": ne0_m3,
                "impurities": [["Ne", 0.001]],
                "wall_reflectivity": 0.80,
                "gs_drift_tol": 0.25,
                "divertor_ip_threshold_a": (0.3 * ip_a).min(3.5e5),
                "superconducting_pf": true,
                "coil_names": coil_names
            });
            if !cfg.fidelity.is_empty() {
                launch["fidelity"] = serde_json::json!(cfg.fidelity);
            }
            if let Some(pc) = cfg.physics_closure {
                launch["physics_closure"] = serde_json::json!({
                    "predictive_particle_transport": pc.predictive_particle_transport,
                    "multispecies_impurity_transport": pc.multispecies_impurity_transport,
                    "coupled_sol_divertor": pc.coupled_sol_divertor,
                    "eped_pedestal_coupling": pc.eped_pedestal_coupling,
                    "allow_pedestal_fallback": pc.allow_pedestal_fallback,
                    "disruption_quench_handoff": pc.disruption_quench_handoff,
                });
            }
            if let Some(st) = cfg.startup {
                if st.burnthrough {
                    if cfg.mode != Mode::OneFiveDEvolve {
                        return Err("startup.burnthrough is supported only in mode = \"1.5d-evolve\"".into());
                    }
                    if t_start.abs() > 1.0e-12 {
                        return Err("startup.burnthrough requires time.t_start_s = 0.0".into());
                    }
                    let bt_t_end = (0.08_f64).min(0.25 * (t_end - t_start));
                    launch["burnthrough_startup"] = serde_json::json!({
                        "r0": r0_m,
                        "a": a_m * 0.8,
                        "kappa": elongation.min(1.4),
                        "b_tor": b0_t.abs(),
                        "b_stray": 2.0e-4,
                        "v_loop": st.v_loop_v.unwrap_or(12.0),
                        "p_prefill_pa": st.prefill_pa.unwrap_or(1.2e-3),
                        "p_ec_assist_w": p_ec.max(5.0e5),
                        "impurity_species": "Ne",
                        "impurity_fraction": 0.001,
                        "li": 0.5,
                        "t_end": bt_t_end,
                        "dt": 1.0e-4,
                    });
                }
            }

            let mut integration = serde_json::json!({
                "initial_dt_s": dt.min(t_end - t_start),
                "minimum_dt_s": 1.0e-5,
                "maximum_dt_s": (dt * 4.0).max(dt),
                "maximum_steps": max_steps,
                "relative_tolerance": 0.25,
                "absolute_tolerance": 1.0e-9,
                "event_tolerance_s": 1.0e-4
            });
            let _ = &mut integration;

            let bind = |port: &str, doc: serde_json::Value| {
                serde_json::json!({
                    "binds_port": { "port_name": port, "port_direction": "input" },
                    "bound_to": doc
                })
            };
            serde_json::json!({
                "@id": format!("plan/l1-{}-{}", cfg.mode.as_str(), cfg.device),
                "@type": "spo:ComputationPlan",
                "title": { "en": format!("L1 {} on {}", cfg.mode.as_str(), cfg.device) },
                "prescribes_code": { "id": "code/universal_pulse", "type": "spo:Code", "name": "fylite" },
                "inputs": [
                    bind("device", device_bound),
                    bind("pulse_schedule", serde_json::json!({
                        "start_s": t_start,
                        "end_s": t_end,
                        "channels": channels
                    })),
                    bind("universal_launch", launch),
                    bind("universal_integration", integration)
                ]
            })
        }
        Mode::Reconstruct => {
            let mut params = vec![
                serde_json::json!({
                    "type": "spo:ParameterSetting",
                    "sets_parameter": "code/dida_reconstruct#probes",
                    "literal_value": if cfg.reconstruct.probes.unwrap_or(true) { 1 } else { 0 }
                }),
            ];
            if let Some(curv) = cfg.reconstruct.curvature_prior {
                params.push(serde_json::json!({
                    "type": "spo:ParameterSetting",
                    "sets_parameter": "code/dida_reconstruct#curv_p",
                    "literal_value": curv
                }));
            }
            let mut inputs = vec![serde_json::json!({
                "binds_port": { "port_name": "device", "port_direction": "input" },
                "bound_to": device_bound
            })];
            if let Some(obs_path) = &cfg.reconstruct.observations {
                inputs.push(serde_json::json!({
                    "binds_port": { "port_name": "measurements", "port_direction": "input" },
                    "bound_endpoint": { "endpoint_uri": obs_path }
                }));
            }
            serde_json::json!({
                "@id": format!("plan/l1-reconstruct-{}", cfg.device),
                "@type": "fyo:ScenarioSpecification",
                "title": { "en": format!("L1 equilibrium reconstruction on {}", cfg.device) },
                "prescribed_task_kind": "fyo:ExperimentAnalysisTask",
                "prescribes_code": { "id": "code/dida_reconstruct", "type": "spo:Code", "name": "fylite" },
                "parameters": params,
                "inputs": inputs
            })
        }
        Mode::FixedBoundary => {
            let nr = cfg.fixed_boundary.nr.unwrap_or(65);
            let nz = cfg.fixed_boundary.nz.unwrap_or(nr);
            if nr < 17 || nz < 17 {
                return Err(format!("fixed_boundary grid nr={nr}, nz={nz} must both be >= 17"));
            }
            let method = cfg
                .fixed_boundary
                .method
                .clone()
                .unwrap_or_else(|| "uniform_fdm".into());
            let pprime = cfg.fixed_boundary.pprime_pa_wb.unwrap_or(5.0e4);
            let ffprim = cfg.fixed_boundary.ffprim_t2m2_wb.unwrap_or(0.05);
            let hold_ip = cfg.fixed_boundary.hold_ip.unwrap_or(true);
            let n_pts = 180usize;
            let mut rs = Vec::with_capacity(n_pts);
            let mut zs = Vec::with_capacity(n_pts);
            for i in 0..n_pts {
                let th = std::f64::consts::TAU * (i as f64) / (n_pts as f64);
                let delta = if th.sin() >= 0.0 { delta_upper } else { delta_lower };
                let s_delta = delta.clamp(-0.99, 0.99).asin();
                rs.push(r0_m + a_m * (th + s_delta * th.sin()).cos());
                zs.push(a_m * elongation * th.sin());
            }
            let mut params = vec![
                serde_json::json!({
                    "type": "spo:ParameterSetting",
                    "sets_parameter": "code/fixed_boundary#nr",
                    "literal_value": nr as f64
                }),
                serde_json::json!({
                    "type": "spo:ParameterSetting",
                    "sets_parameter": "code/fixed_boundary#nz",
                    "literal_value": nz as f64
                }),
                serde_json::json!({
                    "type": "spo:ParameterSetting",
                    "sets_parameter": "code/fixed_boundary#method",
                    "literal_value": method
                }),
            ];
            if hold_ip {
                params.push(serde_json::json!({
                    "type": "spo:ParameterSetting",
                    "sets_parameter": "code/fixed_boundary#ip",
                    "literal_value": ip_a
                }));
                params.push(serde_json::json!({
                    "type": "spo:ParameterSetting",
                    "sets_parameter": "code/fixed_boundary#hold_ip",
                    "literal_value": 1.0
                }));
            }
            serde_json::json!({
                "@id": format!("plan/l1-fixed-boundary-{}", cfg.device),
                "@type": "spo:ComputationPlan",
                "title": { "en": format!("L1 fixed-boundary equilibrium on {}", cfg.device) },
                "prescribes_code": { "id": "code/fixed_boundary", "type": "spo:Code", "name": "fylite" },
                "parameters": params,
                "inputs": [
                    {
                        "binds_port": { "port_name": "equilibrium", "port_direction": "input" },
                        "bound_to": {
                            "@type": "fyo:equilibrium",
                            "vacuum_toroidal_field": { "r0": [r0_m], "b0": [b0_t] },
                            "time_slice": {
                                "boundary": { "outline": { "r": rs, "z": zs } },
                                "profiles_1d": {
                                    "psi_norm": [0.0, 1.0],
                                    "dpressure_dpsi": [pprime, pprime],
                                    "f_df_dpsi": [ffprim, ffprim]
                                }
                            }
                        }
                    }
                ]
            })
        }
    };

    crate::json::parse(&plan_val.to_string())
        .map_err(|e| format!("internal L1->L2 plan serialization error: {e:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_toml_and_yaml_l1_configs_strictly() {
        let toml = r#"
mode = "0d-design"
device = "generic-d"

[plasma]
ip_a = 6.0e5
b0_t = -2.5
te0_ev = 3.2e3
ne0_m3 = 5.0e19

[heating]
p_ec_w = 2.0e6

[time]
t_start_s = 0.0
t_end_s = 0.2
dt_s = 0.02
"#;
        let cfg = parse_text(toml, false, "test.toml").expect("valid L1 toml");
        assert_eq!(cfg.mode, Mode::ZeroDDesign);
        assert_eq!(cfg.device, "generic-d");
        assert_eq!(cfg.plasma.ip_a, Some(6.0e5));
        assert_eq!(cfg.heating.p_ec_w, Some(2.0e6));

        let yaml = "mode: 1.5d-evolve\ndevice: generic-st\nplasma:\n  ip_a: 800000\n";
        let ycfg = parse_text(yaml, true, "test.yaml").expect("valid L1 yaml");
        assert_eq!(ycfg.mode, Mode::OneFiveDEvolve);
        assert_eq!(ycfg.device, "generic-st");
        assert_eq!(ycfg.plasma.ip_a, Some(8.0e5));
    }

    #[test]
    fn rejects_unknown_keys_and_legacy_abbreviations_with_hints() {
        let bad = r#"
mode = "0d-design"
[plasma]
te0 = 3.0
"#;
        let err = parse_text(bad, false, "legacy.toml").unwrap_err();
        assert!(err.contains("te0_ev") && err.contains("1 keV = 1e3 eV"), "got: {err}");

        let typo = r#"
mode = "0d-design"
[time]
dt_ss = 0.01
"#;
        let err2 = parse_text(typo, false, "typo.toml").unwrap_err();
        assert!(err2.contains("dt_s"), "got: {err2}");
    }

    #[test]
    fn parses_and_validates_physics_closure_presets_and_tables() {
        let full = parse_text(
            "mode = \"1.5d-evolve\"\ndevice = \"generic-d\"\nphysics_closure = \"full\"\n",
            false,
            "full.toml",
        )
        .expect("full physics_closure preset");
        assert_eq!(full.physics_closure, Some(PhysicsClosureSection::full()));

        let dev_doc = crate::json::parse(
            r#"{"tf":{"r0":1.85,"b_field_phi_vacuum_r":{"data":[-4.625]}}}"#,
        )
        .expect("synthetic EAST device doc");
        let plan = compile_to_plan_node(&full, &dev_doc).expect("compile L1 full physics closure");
        let plan_json: serde_json::Value =
            serde_json::from_str(&crate::json::to_string(&plan, false)).expect("plan json");
        let inputs = plan_json["inputs"].as_array().expect("plan inputs");
        let launch = inputs
            .iter()
            .find(|item| item["binds_port"]["port_name"].as_str() == Some("universal_launch"))
            .expect("universal_launch input");
        assert_eq!(
            launch["bound_to"]["physics_closure"]["predictive_particle_transport"].as_bool(),
            Some(true)
        );
        assert_eq!(
            launch["bound_to"]["physics_closure"]["disruption_quench_handoff"].as_bool(),
            Some(true)
        );

        let table = parse_text(
            "mode = \"1.5d-evolve\"\n[physics_closure]\npredictive_particle_transport = true\ncoupled_sol_divertor = true\n",
            false,
            "table.toml",
        )
        .expect("physics_closure table");
        let pc = table.physics_closure.unwrap();
        assert!(pc.predictive_particle_transport && pc.coupled_sol_divertor);
        assert!(!pc.eped_pedestal_coupling);

        let bad_preset = parse_text(
            "mode = \"1.5d-evolve\"\nphysics_closure = \"ultra\"\n",
            false,
            "bad.toml",
        )
        .unwrap_err();
        assert!(bad_preset.contains("standard") && bad_preset.contains("full"), "got: {bad_preset}");

        let bad_flag = parse_text(
            "mode = \"1.5d-evolve\"\n[physics_closure]\nunknown_flag = true\n",
            false,
            "bad_flag.toml",
        )
        .unwrap_err();
        assert!(bad_flag.contains("physics_closure"), "got: {bad_flag}");
    }

    #[test]
    fn parses_and_validates_startup_burnthrough_section() {
        let cfg = parse_text(
            "mode = \"1.5d-evolve\"\ndevice = \"generic-d\"\n[startup]\nburnthrough = true\nv_loop_v = 14.0\nprefill_pa = 1.5e-3\n",
            false,
            "startup.toml",
        )
        .expect("valid startup section");
        let st = cfg.startup.expect("startup parsed");
        assert!(st.burnthrough);
        assert_eq!(st.v_loop_v, Some(14.0));
        assert_eq!(st.prefill_pa, Some(1.5e-3));

        let dev_doc = crate::json::parse(
            r#"{"tf":{"r0":1.85,"b_field_phi_vacuum_r":{"data":[-4.625]}}}"#,
        )
        .expect("synthetic device doc");
        let plan = compile_to_plan_node(&cfg, &dev_doc).expect("compile L1 with startup");
        let plan_json: serde_json::Value =
            serde_json::from_str(&crate::json::to_string(&plan, false)).expect("plan json");
        let launch = plan_json["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["binds_port"]["port_name"].as_str() == Some("universal_launch"))
            .unwrap();
        assert_eq!(launch["bound_to"]["burnthrough_startup"]["v_loop"].as_f64(), Some(14.0));
        assert_eq!(launch["bound_to"]["burnthrough_startup"]["p_prefill_pa"].as_f64(), Some(1.5e-3));
        assert_eq!(launch["bound_to"]["burnthrough_startup"]["impurity_species"].as_str(), Some("Ne"));

        let bad_mode = parse_text(
            "mode = \"0d-design\"\n[startup]\nburnthrough = true\n",
            false,
            "bad_mode.toml",
        )
        .unwrap();
        assert!(compile_to_plan_node(&bad_mode, &dev_doc)
            .unwrap_err()
            .contains("1.5d-evolve"));

        let bad_vloop = parse_text(
            "mode = \"1.5d-evolve\"\n[startup]\nburnthrough = true\nv_loop_v = 0.1\n",
            false,
            "bad_vloop.toml",
        )
        .unwrap_err();
        assert!(bad_vloop.contains("v_loop_v"));
    }

    #[test]
    fn parses_and_compiles_fixed_boundary_l1_mode() {
        let cfg = parse_text(
            "mode = \"fixed-boundary\"\ndevice = \"generic-d\"\n[plasma]\nip_a = 5.0e5\n[fixed_boundary]\nnr = 33\nmethod = \"uniform_fdm\"\n",
            false,
            "fb.toml",
        )
        .expect("fixed-boundary L1 parse");
        assert_eq!(cfg.mode, Mode::FixedBoundary);
        assert_eq!(cfg.fixed_boundary.nr, Some(33));
        let dev_doc = crate::json::parse(
            r#"{"tf":{"r0":1.85,"b_field_phi_vacuum_r":{"data":[-4.625]}}}"#,
        )
        .unwrap();
        let plan = compile_to_plan_node(&cfg, &dev_doc).expect("compile fixed-boundary");
        let plan_json: serde_json::Value =
            serde_json::from_str(&crate::json::to_string(&plan, false)).unwrap();
        assert_eq!(plan_json["prescribes_code"]["id"], "code/fixed_boundary");
        assert_eq!(plan_json["inputs"][0]["binds_port"]["port_name"], "equilibrium");
    }
}

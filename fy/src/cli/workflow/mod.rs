//! `fy run` workflow & operator orchestration ( unified `WorkflowGraph` DAG and standalone physics-operator orchestration
//! (`ops`, `op`, `validate`, `plan`, `run`, `resume`, `inspect` via `<file>`, `-c`, or `-` stdin).

use super::external_ops::{inferred_fyo_kind, normalize_kind, ExternalRegistry};
use super::Args;

pub(crate) mod engine;
pub(crate) mod ops;
use crate::checksum::sha256_hex;
use crate::host::case;
use crate::json;
use crate::node::{Map, Node};
#[cfg(feature = "builtin-kernel")]
use fy_kernel::document::module_catalog::find_module;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn die(msg: &str) -> ! {
    eprintln!("fy run: {msg}");
    std::process::exit(2);
}

pub(crate) struct LoadedWorkflow {
    pub raw_text: String,
    pub doc: Node,
    #[allow(dead_code)]
    pub origin: String,
    pub file_path: Option<PathBuf>,
}

pub(crate) struct SingleOpSpec {
    pub name: String,
    pub settings: Vec<(String, Node)>,
    pub inputs: Vec<(String, Node)>,
}

pub(crate) struct BuiltinWorkflowSpec {
    pub name: &'static str,
    pub track: &'static str,
    pub operator: &'static str,
    pub summary: &'static str,
    pub cli_shortcut: &'static str,
    pub default_settings: &'static [(&'static str, &'static str)],
    pub default_inputs: &'static [(&'static str, &'static str)],
    pub graph_json: Option<&'static str>,
    pub recommended_views: &'static [&'static str],
    pub runnable_default: bool,
    pub required_overrides: &'static [&'static str],
    pub example_cmd: &'static str,
}

const BUILTIN_WORKFLOWS: &[BuiltinWorkflowSpec] = &[
    BuiltinWorkflowSpec {
        name: "design/point",
        track: "design",
        operator: "code/universal_pulse",
        summary: "0D operating-point design workflow (default tier=fast, device=generic-d)",
        cli_shortcut: "fy run design point",
        default_settings: &[("tier", "fast")],
        default_inputs: &[("device", "generic-d")],
        graph_json: None,
        recommended_views: &["summary", "profile"],
        runnable_default: true,
        required_overrides: &[],
        example_cmd: "fy run builtin:design/point",
    },
    BuiltinWorkflowSpec {
        name: "design/popcon",
        track: "design",
        operator: "code/scenario_design",
        summary: "2D POPCON operating-space scoping and constraint scan workflow (mode=scan2d)",
        cli_shortcut: "fy run design popcon",
        default_settings: &[("mode", "scan2d")],
        default_inputs: &[("device", "generic-d")],
        graph_json: None,
        recommended_views: &["sweep", "summary"],
        runnable_default: true,
        required_overrides: &[],
        example_cmd: "fy run builtin:design/popcon",
    },
    BuiltinWorkflowSpec {
        name: "design/breakdown",
        track: "design",
        operator: "code/breakdown",
        summary: "Ohmic breakdown vacuum field-null and PF coil supply check workflow",
        cli_shortcut: "fy run design breakdown",
        default_settings: &[("card_limits", "0"), ("r0", "1.85")],
        default_inputs: &[("device", "generic-d")],
        graph_json: None,
        recommended_views: &["summary"],
        runnable_default: true,
        required_overrides: &[],
        example_cmd: "fy run builtin:design/breakdown",
    },
    BuiltinWorkflowSpec {
        name: "design/check-device",
        track: "design",
        operator: "code/device_check",
        summary: "COCOS 17, T.m units, PF circuit, and magnetics readiness validation",
        cli_shortcut: "fy run design check-device",
        default_settings: &[],
        default_inputs: &[("device", "generic-d")],
        graph_json: None,
        recommended_views: &["summary"],
        runnable_default: true,
        required_overrides: &[],
        example_cmd: "fy run builtin:design/check-device",
    },
    BuiltinWorkflowSpec {
        name: "eq/solve",
        track: "eq",
        operator: "code/fixed_boundary",
        summary: "Forward fixed-boundary Grad-Shafranov equilibrium solver workflow",
        cli_shortcut: "fy run eq solve",
        default_settings: &[("method", "uniform_fdm")],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["eq2d", "profile"],
        runnable_default: false,
        required_overrides: &["--bind equilibrium=<file|seed:solovev-eq>"],
        example_cmd: "fy run builtin:eq/solve --bind equilibrium=seed:solovev-eq nr=33 nz=33",
    },
    BuiltinWorkflowSpec {
        name: "eq/analyze",
        track: "eq",
        operator: "code/equilibrium_analyze",
        summary: "Equilibrium shape, li(3), X-point, and COCOS check (pass wall port for clearance)",
        cli_shortcut: "fy run eq analyze",
        default_settings: &[("metrics", "shape,li3,xpoints,cocos")],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["eq2d", "summary"],
        runnable_default: false,
        required_overrides: &["--bind equilibrium=<file|seed:solovev-eq>"],
        example_cmd: "fy run builtin:eq/analyze --bind equilibrium=seed:solovev-eq",
    },
    BuiltinWorkflowSpec {
        name: "eq/solve-and-analyze",
        track: "eq",
        operator: "code/fixed_boundary -> code/equilibrium_analyze",
        summary: "Solve fixed-boundary Grad-Shafranov equilibrium then compute shape/li(3)/COCOS analysis",
        cli_shortcut: "fy run builtin:eq/solve-and-analyze",
        default_settings: &[],
        default_inputs: &[],
        graph_json: Some(
            r#"{
  "@context": {
    "@vocab": "https://fusion-yun.github.io/fyo/latest/",
    "fyo": "https://fusion-yun.github.io/fyo/latest/",
    "spo": "https://fusion-yun.github.io/spo/latest/"
  },
  "@type": "spo:Workflow",
  "@id": "workflow/eq/solve-and-analyze",
  "@graph": [
    {
      "@id": "step_1",
      "@type": "spo:Step",
      "operator": "code/fixed_boundary",
      "inputs": {},
      "settings": { "method": "uniform_fdm", "nr": 65, "nz": 65 },
      "spo:flows_to": {
        "@id": "step_2",
        "@annotation": { "from_port": "equilibrium", "to_port": "equilibrium" }
      }
    },
    {
      "@id": "step_2",
      "@type": "spo:Step",
      "operator": "code/equilibrium_analyze",
      "inputs": {},
      "settings": { "metrics": "shape,li3,xpoints,cocos" }
    }
  ]
}"#,
        ),
        recommended_views: &["eq2d", "summary"],
        runnable_default: false,
        required_overrides: &["--bind step_1.equilibrium=<file|seed:solovev-eq>"],
        example_cmd: "fy run builtin:eq/solve-and-analyze --bind step_1.equilibrium=seed:solovev-eq step_1.nr=33 step_1.nz=33",
    },
    BuiltinWorkflowSpec {
        name: "eq/free-boundary",
        track: "eq",
        operator: "code/forward",
        summary: "Free-boundary forward equilibrium from PF coil currents and analytic p'/FF' sources",
        cli_shortcut: "fy run builtin:eq/free-boundary",
        default_settings: &[
            ("method", "uniform_fdm"),
            ("ip", "500000"),
            ("beta0", "0.02"),
            ("r0", "1.8"),
            ("r_min", "1.0"),
            ("r_max", "2.5"),
            ("z_min", "-1.2"),
            ("z_max", "1.2"),
            ("nw", "33"),
            ("nh", "33"),
        ],
        default_inputs: &[("device", "generic-d")],
        graph_json: None,
        recommended_views: &["eq2d", "profile"],
        runnable_default: false,
        required_overrides: &["--bind discharge=<file|seed:pf-currents>"],
        example_cmd: "fy run builtin:eq/free-boundary --bind discharge=seed:pf-currents --bind equilibrium=seed:solovev-eq",
    },
    BuiltinWorkflowSpec {
        name: "eq/forces",
        track: "eq",
        operator: "code/forces",
        summary: "Electromagnetic Lorentz forces and peak conductor surface fields on PF coils",
        cli_shortcut: "fy run builtin:eq/forces",
        default_settings: &[],
        default_inputs: &[("device", "generic-d")],
        graph_json: None,
        recommended_views: &["summary"],
        runnable_default: false,
        required_overrides: &["--bind discharge=<file|seed:pf-currents>"],
        example_cmd: "fy run builtin:eq/forces --bind discharge=seed:pf-currents",
    },
    BuiltinWorkflowSpec {
        name: "eq/analyze-file",
        track: "eq",
        operator: "code/spdata_read -> code/equilibrium_analyze",
        summary: "Read EQDSK/FYO/IMAS equilibrium file and compute shape/li(3)/X-point/COCOS analysis",
        cli_shortcut: "fy run builtin:eq/analyze-file",
        default_settings: &[],
        default_inputs: &[],
        graph_json: Some(
            r#"{
  "@context": {
    "@vocab": "https://fusion-yun.github.io/fyo/latest/",
    "fyo": "https://fusion-yun.github.io/fyo/latest/",
    "spo": "https://fusion-yun.github.io/spo/latest/"
  },
  "@type": "spo:Workflow",
  "@id": "workflow/eq/analyze-file",
  "@graph": [
    {
      "@id": "step_1",
      "@type": "spo:Step",
      "operator": "code/spdata_read",
      "inputs": {},
      "settings": {},
      "spo:flows_to": {
        "@id": "step_2",
        "@annotation": { "from_port": "equilibrium", "to_port": "equilibrium" }
      }
    },
    {
      "@id": "step_2",
      "@type": "spo:Step",
      "operator": "code/equilibrium_analyze",
      "inputs": {},
      "settings": { "metrics": "shape,li3,xpoints,cocos" }
    }
  ]
}"#,
        ),
        recommended_views: &["eq2d", "summary"],
        runnable_default: false,
        required_overrides: &["step_1.path=<file|seed:solovev-eq>"],
        example_cmd: "fy run builtin:eq/analyze-file step_1.path=seed:solovev-eq",
    },
    BuiltinWorkflowSpec {
        name: "eq/em",
        track: "eq",
        operator: "code/vstab",
        summary: "Linearized n=0 vertical stability growth rate and PD feedback check (code/vstab)",
        cli_shortcut: "fy run eq em",
        default_settings: &[("mode", "control")],
        default_inputs: &[("device", "generic-d")],
        graph_json: None,
        recommended_views: &["summary"],
        runnable_default: false,
        required_overrides: &["--bind equilibrium=<file|seed:solovev-eq>"],
        example_cmd: "fy run builtin:eq/em --bind equilibrium=seed:solovev-eq",
    },
    BuiltinWorkflowSpec {
        name: "pulse/evolve",
        track: "pulse",
        operator: "code/universal_pulse",
        summary: "1.5D core transport discharge evolution workflow (default tier=normal, device=generic-d)",
        cli_shortcut: "fy run pulse evolve",
        default_settings: &[("tier", "normal")],
        default_inputs: &[("device", "generic-d")],
        graph_json: None,
        recommended_views: &["profile", "summary"],
        runnable_default: true,
        required_overrides: &[],
        example_cmd: "fy run builtin:pulse/evolve",
    },
    BuiltinWorkflowSpec {
        name: "pulse/hcd",
        track: "pulse",
        operator: "code/rf_ray",
        summary: "Auxiliary H&CD heating deposition and non-inductive current drive workflow",
        cli_shortcut: "fy run pulse hcd",
        default_settings: &[("mode", "ec")],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["profile", "eq2d"],
        runnable_default: false,
        required_overrides: &[
            "--bind equilibrium=<file|seed:solovev-eq>",
            "--bind core_profiles=<file|seed:core-profiles>",
            "--bind ec_launchers=<file|seed:ec-launchers>",
        ],
        example_cmd: "fy run builtin:pulse/hcd --bind equilibrium=seed:solovev-eq --bind core_profiles=seed:core-profiles --bind ec_launchers=seed:ec-launchers mode=ec deposit=true current_drive=true ec_vacuum_entry=true",
    },
    BuiltinWorkflowSpec {
        name: "pulse/nbi",
        track: "pulse",
        operator: "code/beam",
        summary: "Neutral beam injection (NBI) deposition, slowing-down, and current drive workflow",
        cli_shortcut: "fy run builtin:pulse/nbi",
        default_settings: &[("p_nbi_mw", "2.0"), ("e_beam_kev", "80.0")],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["profile", "summary"],
        runnable_default: false,
        required_overrides: &[
            "--bind equilibrium=<file|seed:solovev-eq>",
            "--bind core_profiles=<file|seed:core-profiles>",
            "--bind nbi=<file>",
        ],
        example_cmd: "fy run builtin:pulse/nbi --bind equilibrium=seed:solovev-eq --bind core_profiles=seed:core-profiles --bind nbi=nbi.fyo.jsonld",
    },
    BuiltinWorkflowSpec {
        name: "pulse/interpretive",
        track: "pulse",
        operator: "code/interpretive",
        summary: "Interpretive power-balance transport inversion workflow",
        cli_shortcut: "fy run pulse interpretive",
        default_settings: &[],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["profile", "summary"],
        runnable_default: false,
        required_overrides: &[
            "--bind equilibrium=<file|seed:solovev-eq>",
            "--bind core_profiles=<file|seed:core-profiles>",
        ],
        example_cmd: "fy run builtin:pulse/interpretive --bind equilibrium=seed:solovev-eq --bind core_profiles=seed:core-profiles",
    },
    BuiltinWorkflowSpec {
        name: "pulse/edge",
        track: "pulse",
        operator: "code/pedestal",
        summary: "Edge pedestal height and width surrogate via EPED1-NN (code/pedestal)",
        cli_shortcut: "fy run pulse edge",
        default_settings: &[
            ("a", "0.45"),
            ("r", "1.85"),
            ("bt", "2.4"),
            ("ip", "0.5"),
            ("kappa", "1.7"),
            ("delta", "0.4"),
            ("betan", "2.0"),
            ("neped", "4.0"),
            ("zeffped", "1.8"),
            ("mass", "2.0"),
        ],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["profile", "summary"],
        runnable_default: true,
        required_overrides: &[],
        example_cmd: "fy run builtin:pulse/edge",
    },
    BuiltinWorkflowSpec {
        name: "pulse/sol",
        track: "pulse",
        operator: "code/sol",
        summary: "Extended Lengyel two-point scrape-off-layer separatrix/target estimate (code/sol)",
        cli_shortcut: "fy run builtin:pulse/sol",
        default_settings: &[
            ("major_radius", "1.85"),
            ("minor_radius", "0.45"),
            ("elongation_psi95", "1.7"),
            ("triangularity_psi95", "0.4"),
            ("magnetic_field_on_axis", "2.4"),
            ("plasma_current", "500000"),
            ("separatrix_electron_density", "2e19"),
            ("power_crossing_separatrix", "3e6"),
            ("average_ion_mass", "2.0"),
            ("mean_ion_charge_state", "1.0"),
            ("connection_length_divertor", "15.0"),
            ("connection_length_target", "25.0"),
        ],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["summary"],
        runnable_default: true,
        required_overrides: &[],
        example_cmd: "fy run builtin:pulse/sol",
    },
    BuiltinWorkflowSpec {
        name: "pulse/core-edge",
        track: "pulse",
        operator: "code/core_edge",
        summary: "Layered core-edge equilibrium-transport coupling with pedestal barrier (code/core_edge)",
        cli_shortcut: "fy run builtin:pulse/core-edge",
        default_settings: &[("chi_barrier", "0.15")],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["profile", "summary"],
        runnable_default: false,
        required_overrides: &["--bind equilibrium=<file>", "--bind core_profiles=<file>"],
        example_cmd: "fy run builtin:pulse/core-edge --bind equilibrium=eq.fyo.jsonld --bind core_profiles=cp.fyo.jsonld",
    },
    BuiltinWorkflowSpec {
        name: "pulse/fusion",
        track: "pulse",
        operator: "code/fast_nuclear_observe",
        summary: "Instantaneous DT/DD fusion reactivity and neutron emission profile (code/fast_nuclear_observe)",
        cli_shortcut: "fy run builtin:pulse/fusion",
        default_settings: &[],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["profile", "summary"],
        runnable_default: false,
        required_overrides: &["--bind core_profiles=<file>"],
        example_cmd: "fy run builtin:pulse/fusion --bind core_profiles=cp.fyo.jsonld",
    },
    BuiltinWorkflowSpec {
        name: "diag/reconstruct",
        track: "diag",
        operator: "code/dida_reconstruct",
        summary: "Diagnostic-driven equilibrium and kinetic profile reconstruction via DIDA",
        cli_shortcut: "fy run diag reconstruct",
        default_settings: &[],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["eq2d", "profile"],
        runnable_default: false,
        required_overrides: &["--device <name|file>", "--bind measurements=<file>"],
        example_cmd: "fy run builtin:diag/reconstruct --device generic-d --bind measurements=diag.json",
    },
    BuiltinWorkflowSpec {
        name: "diag/assimilate",
        track: "diag",
        operator: "code/dida_assimilate",
        summary: "Universal M/D/K/Stage-C integrated diagnostic assimilation via DIDA",
        cli_shortcut: "fy run diag assimilate",
        default_settings: &[],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["eq2d", "profile"],
        runnable_default: false,
        required_overrides: &["--device <name|file>", "--bind measurements=<file>"],
        example_cmd: "fy run builtin:diag/assimilate --device generic-d --bind measurements=diag.json",
    },
    BuiltinWorkflowSpec {
        name: "diag/uq",
        track: "diag",
        operator: "code/dida_uq",
        summary: "Full Bayesian uncertainty quantification (NUTS/ADVI/multi-model) via DIDA",
        cli_shortcut: "fy run diag uq",
        default_settings: &[],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["dida_uq", "summary"],
        runnable_default: false,
        required_overrides: &["--device <name|file>", "--bind measurements=<file>"],
        example_cmd: "fy run builtin:diag/uq --device generic-d --bind measurements=diag.json",
    },
    BuiltinWorkflowSpec {
        name: "data/convert",
        track: "data",
        operator: "code/spdata_read -> code/spdata_convert -> code/spdata_write",
        summary: "Read physics data file, normalize layout/slice (FYO <-> IMAS), and write target format",
        cli_shortcut: "fy run builtin:data/convert",
        default_settings: &[],
        default_inputs: &[],
        graph_json: Some(
            r#"{
  "@context": {
    "@vocab": "https://fusion-yun.github.io/fyo/latest/",
    "fyo": "https://fusion-yun.github.io/fyo/latest/",
    "spo": "https://fusion-yun.github.io/spo/latest/"
  },
  "@type": "spo:Workflow",
  "@id": "workflow/data/convert",
  "@graph": [
    {
      "@id": "step_1",
      "@type": "spo:Step",
      "operator": "code/spdata_read",
      "inputs": {},
      "settings": {},
      "spo:flows_to": {
        "@id": "step_2",
        "@annotation": { "from_port": "documents", "to_port": "documents" }
      }
    },
    {
      "@id": "step_2",
      "@type": "spo:Step",
      "operator": "code/spdata_convert",
      "inputs": {},
      "settings": { "layout": "fyo" },
      "spo:flows_to": {
        "@id": "step_3",
        "@annotation": { "from_port": "documents", "to_port": "documents" }
      }
    },
    {
      "@id": "step_3",
      "@type": "spo:Step",
      "operator": "code/spdata_write",
      "inputs": {},
      "settings": { "output": "output.fyo.jsonld", "format": "auto", "layout": "fyo" }
    }
  ]
}"#,
        ),
        recommended_views: &["summary"],
        runnable_default: false,
        required_overrides: &["step_1.path=<file|seed:solovev-eq>"],
        example_cmd: "fy run builtin:data/convert step_1.path=seed:solovev-eq step_2.layout=imas step_3.output=out.imas.jsonld step_3.layout=imas",
    },
    BuiltinWorkflowSpec {
        name: "data/merge",
        track: "data",
        operator: "code/spdata_merge -> code/spdata_write",
        summary: "Merge multiple IDS documents/files with conflict policy and write unified output",
        cli_shortcut: "fy run builtin:data/merge",
        default_settings: &[],
        default_inputs: &[],
        graph_json: Some(
            r#"{
  "@context": {
    "@vocab": "https://fusion-yun.github.io/fyo/latest/",
    "fyo": "https://fusion-yun.github.io/fyo/latest/",
    "spo": "https://fusion-yun.github.io/spo/latest/"
  },
  "@type": "spo:Workflow",
  "@id": "workflow/data/merge",
  "@graph": [
    {
      "@id": "step_1",
      "@type": "spo:Step",
      "operator": "code/spdata_merge",
      "inputs": {},
      "settings": { "policy": "overwrite", "merge_key": "name" },
      "spo:flows_to": {
        "@id": "step_2",
        "@annotation": { "from_port": "documents", "to_port": "documents" }
      }
    },
    {
      "@id": "step_2",
      "@type": "spo:Step",
      "operator": "code/spdata_write",
      "inputs": {},
      "settings": { "output": "merged.fyo.jsonld", "format": "auto", "layout": "fyo" }
    }
  ]
}"#,
        ),
        recommended_views: &["summary"],
        runnable_default: false,
        required_overrides: &["--bind step_1.a=<file>", "--bind step_1.b=<file>"],
        example_cmd: "fy run builtin:data/merge --bind step_1.a=a.jsonld --bind step_1.b=b.jsonld step_2.output=merged.fyo.jsonld",
    },
    BuiltinWorkflowSpec {
        name: "eq/evolve-fb",
        track: "eq",
        operator: "code/evolve_free_boundary",
        summary: "Time-dependent free-boundary equilibrium evolution coupled with PF and passive circuits (code/evolve_free_boundary)",
        cli_shortcut: "fy run builtin:eq/evolve-fb",
        default_settings: &[
            ("drive", "current"),
            ("r_min", "1.0"),
            ("r_max", "2.5"),
            ("z_min", "-1.2"),
            ("z_max", "1.2"),
            ("nw", "33"),
            ("nh", "33"),
        ],
        default_inputs: &[("device", "generic-d")],
        graph_json: None,
        recommended_views: &["eq2d", "summary"],
        runnable_default: false,
        required_overrides: &["--bind pulse=<file>"],
        example_cmd: "fy run builtin:eq/evolve-fb --bind pulse=pulse_march.fyo.jsonld",
    },
    BuiltinWorkflowSpec {
        name: "pulse/icrh",
        track: "pulse",
        operator: "code/icrh",
        summary: "ICRH fundamental minority heating absorption and mode conversion estimate (code/icrh)",
        cli_shortcut: "fy run builtin:pulse/icrh",
        default_settings: &[
            ("minority", "H"),
            ("gas", "D"),
            ("frequency", "50e6"),
            ("c_min", "0.05"),
            ("r0", "1.8"),
            ("a", "0.5"),
            ("kappa", "1.6"),
            ("b0", "3.3"),
            ("q0", "1.1"),
            ("q_min", "1.1"),
            ("q_a", "3.5"),
            ("volume", "14.0"),
            ("area_pol", "1.2"),
            ("te", "3500"),
            ("ti", "3200"),
            ("ne", "5e19"),
            ("n_background", "4.5e19"),
            ("zeff", "1.6"),
            ("p_launched", "2e6"),
        ],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["profile", "summary"],
        runnable_default: true,
        required_overrides: &[],
        example_cmd: "fy run builtin:pulse/icrh",
    },
    BuiltinWorkflowSpec {
        name: "pulse/adas",
        track: "pulse",
        operator: "code/adas_species",
        summary: "Shipped ADAS coronal impurity radiation cooling species catalog (code/adas_species)",
        cli_shortcut: "fy run builtin:pulse/adas",
        default_settings: &[],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["summary"],
        runnable_default: true,
        required_overrides: &[],
        example_cmd: "fy run builtin:pulse/adas",
    },
    BuiltinWorkflowSpec {
        name: "pulse/bootstrap",
        track: "pulse",
        operator: "code/bootstrap",
        summary: "Neoclassical bootstrap current and parallel conductivity (Sauter/Redl) on flux surfaces (code/bootstrap)",
        cli_shortcut: "fy run builtin:pulse/bootstrap",
        default_settings: &[
            ("ne0", "6e19"),
            ("peaking", "1.0"),
            ("zeff", "1.8"),
            ("r_min", "1.0"),
            ("r_max", "2.5"),
            ("z_min", "-1.2"),
            ("z_max", "1.2"),
            ("nw", "33"),
            ("nh", "33"),
        ],
        default_inputs: &[("device", "generic-d")],
        graph_json: None,
        recommended_views: &["profile", "summary"],
        runnable_default: false,
        required_overrides: &["--bind equilibrium=<file|seed:solovev-eq>"],
        example_cmd: "fy run builtin:pulse/bootstrap --bind equilibrium=seed:solovev-eq",
    },
    BuiltinWorkflowSpec {
        name: "pulse/turbulence",
        track: "pulse",
        operator: "code/turbulence",
        summary: "Isolated turbulent transport closure evaluation (TGLF) on Miller or ladder geometry (code/turbulence)",
        cli_shortcut: "fy run builtin:pulse/turbulence",
        default_settings: &[
            ("rmaj", "3.0"),
            ("amin", "0.5"),
            ("b0", "2.0"),
            ("q95", "3.5"),
            ("kappa", "1.6"),
            ("delta", "0.3"),
        ],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["profile", "summary"],
        runnable_default: false,
        required_overrides: &["--bind transport=<file>"],
        example_cmd: "fy run builtin:pulse/turbulence --bind transport=transport_grid.fyo.jsonld",
    },
    BuiltinWorkflowSpec {
        name: "pulse/transport-1d",
        track: "pulse",
        operator: "code/graph_transport",
        summary: "Matrix-free JFNK multi-channel 1D core transport solve with L/H transition control (code/graph_transport)",
        cli_shortcut: "fy run builtin:pulse/transport-1d",
        default_settings: &[
            ("physics_mode", "reduced"),
            ("solver", "anderson"),
            ("n_cells", "8"),
            ("t_start", "0.0"),
            ("t_stop", "0.12"),
            ("dt_init", "0.04"),
        ],
        default_inputs: &[],
        graph_json: None,
        recommended_views: &["profile", "summary"],
        runnable_default: true,
        required_overrides: &[],
        example_cmd: "fy run builtin:pulse/transport-1d",
    },
    BuiltinWorkflowSpec {
        name: "eq/breakdown-and-forces",
        track: "eq",
        operator: "code/breakdown -> code/forces",
        summary: "Synthesize null-field PF coil currents and immediately audit electromagnetic Lorentz forces and B_max",
        cli_shortcut: "fy run builtin:eq/breakdown-and-forces",
        default_settings: &[],
        default_inputs: &[("device", "generic-d")],
        graph_json: Some(
            r#"{
  "@context": {
    "@vocab": "https://fusion-yun.github.io/fyo/latest/",
    "fyo": "https://fusion-yun.github.io/fyo/latest/",
    "spo": "https://fusion-yun.github.io/spo/latest/"
  },
  "@type": "spo:Workflow",
  "@id": "workflow/eq/breakdown-and-forces",
  "@graph": [
    {
      "@id": "step_1",
      "@type": "spo:Step",
      "operator": "code/breakdown",
      "inputs": { "device": "generic-d" },
      "settings": { "card_limits": 0, "r0": 1.85 },
      "spo:flows_to": {
        "@id": "step_2",
        "@annotation": { "from_port": "discharge", "to_port": "discharge" }
      }
    },
    {
      "@id": "step_2",
      "@type": "spo:Step",
      "operator": "code/forces",
      "inputs": { "device": "generic-d" },
      "settings": {}
    }
  ]
}"#,
        ),
        recommended_views: &["summary"],
        runnable_default: true,
        required_overrides: &[],
        example_cmd: "fy run builtin:eq/breakdown-and-forces",
    },
    BuiltinWorkflowSpec {
        name: "eq/solve-and-bootstrap",
        track: "eq",
        operator: "code/fixed_boundary -> code/bootstrap",
        summary: "Solve fixed-boundary equilibrium and compute flux-surface neoclassical bootstrap current and conductivity",
        cli_shortcut: "fy run builtin:eq/solve-and-bootstrap",
        default_settings: &[],
        default_inputs: &[],
        graph_json: Some(
            r#"{
  "@context": {
    "@vocab": "https://fusion-yun.github.io/fyo/latest/",
    "fyo": "https://fusion-yun.github.io/fyo/latest/",
    "spo": "https://fusion-yun.github.io/spo/latest/"
  },
  "@type": "spo:Workflow",
  "@id": "workflow/eq/solve-and-bootstrap",
  "@graph": [
    {
      "@id": "step_1",
      "@type": "spo:Step",
      "operator": "code/fixed_boundary",
      "inputs": {},
      "settings": { "method": "uniform_fdm", "nr": 33, "nz": 33 },
      "spo:flows_to": {
        "@id": "step_2",
        "@annotation": { "from_port": "equilibrium", "to_port": "equilibrium" }
      }
    },
    {
      "@id": "step_2",
      "@type": "spo:Step",
      "operator": "code/bootstrap",
      "inputs": { "device": "generic-d" },
      "settings": {
        "ne0": 6e19,
        "peaking": 1.0,
        "zeff": 1.8,
        "r_min": 1.0,
        "r_max": 2.5,
        "z_min": -1.2,
        "z_max": 1.2,
        "nw": 33,
        "nh": 33
      }
    }
  ]
}"#,
        ),
        recommended_views: &["eq2d", "profile", "summary"],
        runnable_default: false,
        required_overrides: &["--bind step_1.equilibrium=<file|seed:solovev-eq>"],
        example_cmd: "fy run builtin:eq/solve-and-bootstrap --bind step_1.equilibrium=seed:solovev-eq",
    },
    BuiltinWorkflowSpec {
        name: "eq/solve-and-ec",
        track: "eq",
        operator: "code/fixed_boundary -> code/rf_ray",
        summary: "Solve fixed-boundary equilibrium and launch 110 GHz X-mode ECRH/ECCD ray-tracing with seed profiles",
        cli_shortcut: "fy run builtin:eq/solve-and-ec",
        default_settings: &[],
        default_inputs: &[],
        graph_json: Some(
            r#"{
  "@context": {
    "@vocab": "https://fusion-yun.github.io/fyo/latest/",
    "fyo": "https://fusion-yun.github.io/fyo/latest/",
    "spo": "https://fusion-yun.github.io/spo/latest/"
  },
  "@type": "spo:Workflow",
  "@id": "workflow/eq/solve-and-ec",
  "@graph": [
    {
      "@id": "step_1",
      "@type": "spo:Step",
      "operator": "code/fixed_boundary",
      "inputs": {},
      "settings": { "method": "uniform_fdm", "nr": 33, "nz": 33 },
      "spo:flows_to": {
        "@id": "step_2",
        "@annotation": { "from_port": "equilibrium", "to_port": "equilibrium" }
      }
    },
    {
      "@id": "step_2",
      "@type": "spo:Step",
      "operator": "code/rf_ray",
      "inputs": {
        "core_profiles": "seed:core-profiles",
        "ec_launchers": "seed:ec-launchers"
      },
      "settings": {
        "mode": "ec",
        "deposit": true,
        "current_drive": true,
        "ec_vacuum_entry": true
      }
    }
  ]
}"#,
        ),
        recommended_views: &["eq2d", "profile", "summary"],
        runnable_default: false,
        required_overrides: &["--bind step_1.equilibrium=<file|seed:solovev-eq>"],
        example_cmd: "fy run builtin:eq/solve-and-ec --bind step_1.equilibrium=seed:solovev-eq",
    },
];

pub(crate) fn find_builtin_workflow(raw: &str) -> Option<&'static BuiltinWorkflowSpec> {
    let name = raw.strip_prefix("builtin:").unwrap_or(raw).trim();
    BUILTIN_WORKFLOWS.iter().find(|b| b.name == name)
}

fn parse_scalar(raw: &str) -> Node {
    json::parse(raw).unwrap_or_else(|_| Node::Str(raw.to_string()))
}

pub(crate) fn build_single_step_workflow_node(
    wf_id: &str,
    operator: &str,
    settings: Vec<(String, Node)>,
    inputs: Vec<(String, Node)>,
) -> Node {
    let mut settings_map = Map::new();
    for (k, v) in settings {
        settings_map.insert(k, v);
    }
    let mut inputs_map = Map::new();
    for (k, v) in inputs {
        inputs_map.insert(k, v);
    }
    let code_iri = if operator.starts_with("dida_") || operator.starts_with("code/") {
        operator.to_string()
    } else {
        format!("code/{operator}")
    };
    let mut step = Map::new();
    step.insert("@id", Node::Str("step_1".to_string()));
    step.insert("operator", Node::Str(code_iri));
    step.insert("inputs", Node::Map(inputs_map));
    step.insert("settings", Node::Map(settings_map));

    let mut root = Map::new();
    root.insert("@type", Node::Str("spo:Workflow".to_string()));
    root.insert("id", Node::Str(format!("workflow/{wf_id}")));
    root.insert("@graph", Node::List(vec![Node::Map(step)]));
    Node::Map(root)
}

pub(crate) fn builtin_workflow_node(spec: &BuiltinWorkflowSpec) -> Node {
    if let Some(raw) = spec.graph_json {
        return json::parse(raw).expect("valid builtin workflow graph JSON");
    }
    let settings: Vec<(String, Node)> = spec
        .default_settings
        .iter()
        .map(|(k, v)| ((*k).to_string(), parse_scalar(v)))
        .collect();
    let inputs: Vec<(String, Node)> = spec
        .default_inputs
        .iter()
        .map(|(k, v)| ((*k).to_string(), parse_scalar(v)))
        .collect();
    build_single_step_workflow_node(spec.name, spec.operator, settings, inputs)
}

/// Build a canonical 1-node `WorkflowGraph` document from domain track CLI flags & open args.
pub(crate) fn build_single_step_workflow_from_args(
    wf_id: &str,
    operator: &str,
    args: &Args,
    extra_settings: &[(&str, String)],
) -> Node {
    let mut settings: Vec<(String, Node)> = extra_settings
        .iter()
        .map(|(k, v)| ((*k).to_string(), parse_scalar(v)))
        .collect();
    for o in &args.open {
        settings.push((o.key.replace('-', "_"), parse_scalar(o.literal())));
    }
    if let Some(p) = args.flag("preset") {
        settings.push(("preset".to_string(), Node::Str(p.to_string())));
    }
    if let Some(cfg) = args.flag("config") {
        settings.push(("config".to_string(), Node::Str(cfg.to_string())));
    }

    let mut inputs: Vec<(String, Node)> = Vec::new();
    if let Some(dev) = args.flag("device") {
        inputs.push(("device".to_string(), Node::Str(dev.to_string())));
    }
    if let Some(inp) = args.flag("input") {
        inputs.push(("input".to_string(), Node::Str(inp.to_string())));
    }
    if let Some(req) = args.flag("request") {
        inputs.push(("request".to_string(), Node::Str(req.to_string())));
    }
    for b in args.all("bind") {
        if let Some((port, path)) = b.split_once('=') {
            inputs.push((port.trim().to_string(), Node::Str(path.trim().to_string())));
        }
    }

    build_single_step_workflow_node(wf_id, operator, settings, inputs)
}

/// Emit an equivalent 1-node `WorkflowGraph` JSON-LD document for `--emit-workflow`.
pub(crate) fn emit_single_step_workflow(
    wf_id: &str,
    operator: &str,
    args: &Args,
    extra_settings: &[(&str, String)],
) {
    let doc = build_single_step_workflow_from_args(wf_id, operator, args, extra_settings);
    println!("{}", json::to_string(&doc, true));
}

pub(crate) struct BuiltinViewSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub view_kind: &'static str,
    pub scenario: &'static str,
    pub description: &'static str,
    pub supports_slices: bool,
    pub binds_ports: &'static [&'static str],
    pub artifacts: &'static [&'static str],
}

pub(crate) const BUILTIN_VIEWS: &[BuiltinViewSpec] = &[
    BuiltinViewSpec {
        id: "equilibrium",
        label: "查看平衡",
        view_kind: "eq2d",
        scenario: "eq",
        description: "2D ψ(R,Z) 等值线、磁轴/边界轮廓与 q(ψ_N) 剖面",
        supports_slices: true,
        binds_ports: &["equilibrium"],
        artifacts: &["equilibrium.fyo.jsonld", "workflow_record.jsonld"],
    },
    BuiltinViewSpec {
        id: "radial-profiles",
        label: "查看剖面",
        view_kind: "profile",
        scenario: "pulse",
        description: "1.5D 径向剖面（Te/Ti/ne/q）与时间片切换",
        supports_slices: true,
        binds_ports: &["core_profiles", "equilibrium"],
        artifacts: &["core_profiles.fyo.jsonld", "equilibrium.fyo.jsonld", "workflow_record.jsonld"],
    },
    BuiltinViewSpec {
        id: "pulse-summary",
        label: "查看时序",
        view_kind: "summary",
        scenario: "design",
        description: "0D/1.5D 脉冲时序演化（Ip、W_th、P_aux、P_rad）与 KPI",
        supports_slices: false,
        binds_ports: &["summary"],
        artifacts: &["summary.fyo.jsonld", "workflow_record.jsonld"],
    },
    BuiltinViewSpec {
        id: "diag-uq",
        label: "查看诊断 UQ",
        view_kind: "dida_uq",
        scenario: "diag",
        description: "DIDA 诊断同化/时序预测与 ±1σ 后验不确定度带",
        supports_slices: false,
        binds_ports: &["door_record", "diag_reconstruct"],
        artifacts: &["door_record.json", "diag_reconstruct.json", "workflow_record.jsonld", "record.jsonld"],
    },
    BuiltinViewSpec {
        id: "param-sweep",
        label: "查看扫参",
        view_kind: "sweep",
        scenario: "workflow",
        description: "1D 敏感性扫参曲线或 2D 参数扫描等值线（sweep.jsonld / scan.jsonld）",
        supports_slices: false,
        binds_ports: &["sweep", "scan"],
        artifacts: &["sweep.jsonld", "scan.jsonld"],
    },
    BuiltinViewSpec {
        id: "axisymmetric-boundary",
        label: "查看三维边界",
        view_kind: "mesh3d",
        scenario: "eq",
        description: "固定边界求解的 R–Z 轮廓旋转形成的轴对称显示网格",
        supports_slices: false,
        binds_ports: &["boundary_mesh"],
        artifacts: &["equilibrium-boundary.mesh.json"],
    },
];

fn builtin_view_node(spec: &BuiltinViewSpec) -> Node {
    let mut m = Map::new();
    m.insert("@id", Node::Str(format!("fylite:view/{}", spec.id)));
    m.insert("@type", Node::Str("spo:View".into()));
    m.insert("id", Node::Str(spec.id.to_string()));
    m.insert("label", Node::Str(spec.label.to_string()));
    m.insert("display_label", Node::Str(spec.label.to_string()));
    m.insert("plot_kind", Node::Str(spec.view_kind.to_string()));
    m.insert("view_kind", Node::Str(spec.view_kind.to_string()));
    m.insert("scenario", Node::Str(spec.scenario.to_string()));
    m.insert("description", Node::Str(spec.description.to_string()));
    m.insert("supports_slices", Node::Bool(spec.supports_slices));
    m.insert(
        "binds_ports",
        Node::List(spec.binds_ports.iter().map(|p| Node::Str((*p).to_string())).collect()),
    );
    m.insert(
        "artifacts",
        Node::List(spec.artifacts.iter().map(|a| Node::Str((*a).to_string())).collect()),
    );
    Node::Map(m)
}

pub(crate) fn recommended_views_for_outputs(outputs: &[&str]) -> Vec<&'static str> {
    let mut views = Vec::new();
    for spec in BUILTIN_VIEWS {
        if spec.binds_ports.iter().any(|port| outputs.contains(port))
            && !views.contains(&spec.view_kind)
        {
            views.push(spec.view_kind);
        }
    }
    views
}

#[cfg(test)]
pub(crate) fn scientific_views_catalog() -> Result<Vec<Node>, String> {
    Ok(BUILTIN_VIEWS.iter().map(builtin_view_node).collect())
}

pub(crate) fn scientific_views_manifest_node() -> Node {
    let mut ctx = Map::new();
    ctx.insert("spo", Node::Str("https://fusion-yun.github.io/spo/latest/".into()));
    ctx.insert("fylite", Node::Str("https://simpla-fusion.org/ns/fylite/".into()));

    let mut root = Map::new();
    root.insert("@context", Node::Map(ctx));
    root.insert("@id", Node::Str("fylite:presentation/scientific-views".into()));
    root.insert("@type", Node::Str("spo:PresentationSpecification".into()));
    root.insert("schema_version", Node::Int(1));
    root.insert("id", Node::Str("fylite.scientific-views".into()));
    root.insert("views", Node::List(BUILTIN_VIEWS.iter().map(builtin_view_node).collect()));
    Node::Map(root)
}

pub(crate) fn scientific_views_manifest_json() -> String {
    json::to_string(&scientific_views_manifest_node(), true)
}

fn builtin_presentation_annex(spec: &BuiltinWorkflowSpec, doc: &Node) -> Option<Node> {
    let terminal_step = match doc.get("@graph") {
        Some(Node::List(steps)) => steps
            .last()
            .and_then(|s| s.get("@id").or_else(|| s.get("id")))
            .and_then(Node::as_str)
            .unwrap_or("step_1")
            .to_string(),
        _ => "step_1".to_string(),
    };

    let mut projected = Vec::new();
    for kind in spec.recommended_views {
        let Some(item) = BUILTIN_VIEWS.iter().find(|view| view.view_kind == *kind) else {
            continue;
        };
        let mut v = Map::new();
        v.insert("@id", Node::Str(format!("fylite:view/{}", item.id)));
        v.insert("@type", Node::Str("spo:View".into()));
        v.insert("view_kind", Node::Str(item.view_kind.to_string()));
        v.insert("display_label", Node::Str(item.label.to_string()));
        v.insert(
            "binds_ports",
            Node::List(item.binds_ports.iter().map(|p| Node::Str((*p).to_string())).collect()),
        );
        v.insert(
            "artifacts",
            Node::List(item.artifacts.iter().map(|a| Node::Str((*a).to_string())).collect()),
        );
        v.insert("supports_slices", Node::Bool(item.supports_slices));
        v.insert("source_step", Node::Str(terminal_step.clone()));
        projected.push(Node::Map(v));
    }

    if projected.is_empty() {
        return None;
    }

    let mut ctx = Map::new();
    ctx.insert("spo", Node::Str("https://fusion-yun.github.io/spo/latest/".into()));
    ctx.insert("fylite", Node::Str("https://simpla-fusion.org/ns/fylite/".into()));

    let wf_id = doc
        .get("@id")
        .and_then(Node::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("workflow/{}", spec.name));

    let mut pres = Map::new();
    pres.insert("@context", Node::Map(ctx));
    pres.insert("@type", Node::Str("spo:PresentationSpecification".into()));
    pres.insert("presents", Node::Str(wf_id));
    pres.insert("has_view", Node::List(projected));
    Some(Node::Map(pres))
}

fn builtin_json_entry(b: &BuiltinWorkflowSpec) -> Node {
    let doc = builtin_workflow_node(b);
    let step_count = match doc.get("@graph") {
        Some(Node::List(steps)) => steps.len(),
        _ => 1,
    };
    let mut m = Map::new();
    m.insert("name", Node::Str(b.name.to_string()));
    m.insert("ref", Node::Str(format!("builtin:{}", b.name)));
    m.insert("track", Node::Str(b.track.to_string()));
    m.insert("operator", Node::Str(b.operator.to_string()));
    m.insert("cli_shortcut", Node::Str(b.cli_shortcut.to_string()));
    m.insert("summary", Node::Str(b.summary.to_string()));
    m.insert("step_count", Node::Int(step_count as i64));
    m.insert("runnable_default", Node::Bool(b.runnable_default));
    m.insert(
        "required_overrides",
        Node::List(
            b.required_overrides
                .iter()
                .map(|r| Node::Str((*r).to_string()))
                .collect(),
        ),
    );
    m.insert("example_cmd", Node::Str(b.example_cmd.to_string()));
    m.insert(
        "recommended_views",
        Node::List(
            b.recommended_views
                .iter()
                .map(|v| Node::Str((*v).to_string()))
                .collect(),
        ),
    );
    if let Some(pres) = builtin_presentation_annex(b, &doc) {
        m.insert("presentation", pres);
    }
    m.insert("document", doc);
    Node::Map(m)
}

fn cmd_builtins(args: &Args) {
    let track_filter = args.flag("track");
    let items: Vec<&BuiltinWorkflowSpec> = BUILTIN_WORKFLOWS
        .iter()
        .filter(|b| track_filter.is_none_or(|t| b.track == t))
        .collect();

    if args.has("json") {
        let nodes = items.iter().map(|b| builtin_json_entry(b)).collect();
        let mut root = Map::new();
        root.insert("builtins", Node::List(nodes));
        println!("{}", json::to_string(&Node::Map(root), true));
        return;
    }

    println!(
        "{:<22} {:<8} {:<5} {:<8} {:<36} {}",
        "BUILTIN", "TRACK", "STEPS", "DEFAULT", "OPERATOR", "REQUIRED"
    );
    for b in &items {
        let doc = builtin_workflow_node(b);
        let step_count = match doc.get("@graph") {
            Some(Node::List(steps)) => steps.len(),
            _ => 1,
        };
        let default_tag = if b.runnable_default { "runnable" } else { "needs-in" };
        let req_col = if b.required_overrides.is_empty() {
            "-".to_string()
        } else {
            b.required_overrides.join(", ")
        };
        println!(
            "{:<22} {:<8} {:<5} {:<8} {:<36} {}",
            b.name, b.track, step_count, default_tag, b.operator, req_col
        );
    }
}

fn split_top_level_commas(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0usize;
    for (idx, ch) in input.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' && q == '"' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(input[start..idx].trim());
                start = idx + 1;
            }
            _ => {}
        }
    }
    let tail = input[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

/// Parse inline JSON, multi-line YAML, or single-line comma shorthand (`operator: rf_ray, toroidal_angle_deg: 15`).
pub(crate) fn parse_inline_or_yaml(text: &str) -> Result<Node, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("empty workflow specification".into());
    }
    if let Ok(node) = json::parse(trimmed) {
        if node.as_map().is_some() {
            return Ok(node);
        }
    }
    if !trimmed.contains('\n') && !trimmed.starts_with('{') && trimmed.contains(',') {
        let joined = split_top_level_commas(trimmed).join("\n");
        if let Some(node) = crate::data_ops::read_raw_text(&joined) {
            if node.as_map().is_some() {
                return Ok(node);
            }
        }
    }
    if let Some(node) = crate::data_ops::read_raw_text(trimmed) {
        if node.as_map().is_some() {
            return Ok(node);
        }
    }
    Err("expected a JSON or YAML workflow/operator mapping".into())
}

pub(crate) fn is_single_operator_doc(doc: &Node) -> bool {
    doc.as_map().is_some_and(|m| {
        m.get("operator").and_then(Node::as_str).is_some()
            && !m.contains_key("@graph")
            && !m.contains_key("has_occurrent_part")
            && !m.contains_key("fylite:steps")
    })
}

pub(crate) fn is_workflow_or_operator_doc(doc: &Node) -> bool {
    if is_single_operator_doc(doc) {
        return true;
    }
    let Some(m) = doc.as_map() else {
        return false;
    };
    if m.contains_key("has_occurrent_part") || m.contains_key("fylite:steps") {
        return false;
    }
    if m.get("@graph").is_some_and(|g| matches!(g, Node::List(_))) {
        return true;
    }
    matches!(m.get("@type"), Some(Node::Str(t)) if t == "spo:Workflow")
        || matches!(
            m.get("@type"),
            Some(Node::List(items)) if items.iter().any(|item| item.as_str() == Some("spo:Workflow"))
        )
}

/// Read workflow/operator specification from `-c/--spec`, `<file>`, `-` (stdin), or piped stdin.
pub(crate) fn load_workflow_input(
    args: &Args,
    positional_key: &str,
) -> Result<LoadedWorkflow, String> {
    let inline = args.flag("spec");
    let pos = args.all(positional_key);
    if inline.is_some() && !pos.is_empty() {
        return Err("pass either a positional <file>|`-` or `-c`/`--spec`, not both".into());
    }
    if let Some(raw) = inline {
        let doc = parse_inline_or_yaml(raw)?;
        return Ok(LoadedWorkflow {
            raw_text: raw.to_string(),
            doc,
            origin: "inline(-c)".into(),
            file_path: None,
        });
    }
    if pos.as_slice() == ["-"] {
        let mut raw = String::new();
        std::io::stdin()
            .read_to_string(&mut raw)
            .map_err(|e| format!("stdin: {e}"))?;
        let doc = parse_inline_or_yaml(&raw)?;
        return Ok(LoadedWorkflow {
            raw_text: raw,
            doc,
            origin: "stdin(-)".into(),
            file_path: None,
        });
    }
    if pos.is_empty() {
        if !std::io::stdin().is_terminal() {
            let mut raw = String::new();
            std::io::stdin()
                .read_to_string(&mut raw)
                .map_err(|e| format!("stdin: {e}"))?;
            if !raw.trim().is_empty() {
                let doc = parse_inline_or_yaml(&raw)?;
                return Ok(LoadedWorkflow {
                    raw_text: raw,
                    doc,
                    origin: "stdin".into(),
                    file_path: None,
                });
            }
        }
        return Err("give `<file>`, `-c <spec>`, or pipe a document via `-` (stdin)".into());
    }
    if pos.len() > 1 {
        return Err(format!("expected a single workflow document, got {}", pos.len()));
    }
    if let Some(builtin_name) = pos[0].strip_prefix("builtin:") {
        let Some(spec) = find_builtin_workflow(builtin_name) else {
            let available: Vec<&str> = BUILTIN_WORKFLOWS.iter().map(|b| b.name).collect();
            return Err(format!(
                "unknown built-in workflow `{}` (available: {})",
                pos[0],
                available.join(", ")
            ));
        };
        let doc = builtin_workflow_node(spec);
        let raw_text = json::to_string(&doc, true);
        return Ok(LoadedWorkflow {
            raw_text,
            doc,
            origin: format!("builtin:{}", spec.name),
            file_path: None,
        });
    }
    let path = PathBuf::from(pos[0]);
    let raw_text =
        std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let doc = match case::read_source(&path) {
        Ok((_src, node)) => node,
        Err(orig_err) => parse_inline_or_yaml(&raw_text).map_err(|_| orig_err.0)?,
    };
    Ok(LoadedWorkflow {
        raw_text,
        doc,
        origin: path.display().to_string(),
        file_path: Some(path),
    })
}

/// Normalize single-operator shorthand (`operator: rf_ray, ...`) or a 1-node `@graph`
/// with `"operator"` and no graph edges into `(canonical_graph, Some(SingleOpSpec))`.
#[cfg_attr(not(any(feature = "serve", test)), allow(dead_code))]
pub(crate) fn normalize_workflow_doc(doc: &Node) -> Result<(Node, Option<SingleOpSpec>), String> {
    normalize_workflow_doc_with_registry(doc, &ExternalRegistry::default())
}

pub(crate) fn normalize_workflow_doc_with_registry(
    doc: &Node,
    registry: &ExternalRegistry,
) -> Result<(Node, Option<SingleOpSpec>), String> {
    case::reject_static_vpl(doc)?;
    let Some(m) = doc.as_map() else {
        return Ok((doc.clone(), None));
    };
    if let Some(Node::List(graph_nodes)) = m.get("@graph") {
        if graph_nodes.len() == 1
            && !m.contains_key("has_occurrent_part")
            && !m.contains_key("fylite:steps")
        {
            if let Some(sm) = graph_nodes[0].as_map() {
                let has_edges = sm.contains_key("spo:flows_to")
                    || sm.contains_key("spo:precedes")
                    || sm.contains_key("flows_to")
                    || sm.contains_key("precedes");
                if !has_edges && !sm.contains_key("prescribes_code") {
                    if let Some(raw_op) = sm.get("operator").and_then(Node::as_str) {
                        let trimmed = raw_op.trim();
                        let name = trimmed.strip_prefix("code/").unwrap_or(trimmed).trim();
                        if !name.is_empty() {
                            let mut settings: Vec<(String, Node)> = Vec::new();
                            if let Some(s_map) = sm.get("settings").and_then(Node::as_map) {
                                for (k, v) in s_map {
                                    settings.push((k.to_string(), v.clone()));
                                }
                            }
                            let mut inputs: Vec<(String, Node)> = Vec::new();
                            if let Some(in_map) = sm.get("inputs").and_then(Node::as_map) {
                                for (k, v) in in_map {
                                    inputs.push((k.to_string(), v.clone()));
                                }
                            }
                            return Ok((
                                doc.clone(),
                                Some(SingleOpSpec {
                                    name: name.to_string(),
                                    settings,
                                    inputs,
                                }),
                            ));
                        }
                    }
                }
            }
        }
        return Ok((doc.clone(), None));
    }
    if m.contains_key("has_occurrent_part") || m.contains_key("fylite:steps") {
        return Ok((doc.clone(), None));
    }
    let Some(raw_op) = m.get("operator").and_then(Node::as_str) else {
        return Ok((doc.clone(), None));
    };
    let trimmed = raw_op.trim();
    let name = trimmed.strip_prefix("code/").unwrap_or(trimmed).trim();
    if name.is_empty() {
        return Err("single-operator spec has empty `operator`".into());
    }
    let is_ext = registry.get(trimmed).is_some();
    #[cfg(feature = "builtin-kernel")]
    let kernel_known =
        find_module(name).is_some() || fy_kernel::fyo::CASE_CODES.iter().any(|r| r[0] == name);
    #[cfg(not(feature = "builtin-kernel"))]
    let kernel_known = false;
    let known = is_ext
        || kernel_known
        || ops::find_spdata_op(name).is_some()
        || name.starts_with("dida_");
    if !known {
        return Err(format!(
            "unknown operator `{name}` (`fy list ops` lists registered operators)"
        ));
    }
    let code_iri = if is_ext {
        trimmed.to_string()
    } else if name.starts_with("dida_") {
        name.to_string()
    } else {
        format!("code/{name}")
    };
    let single_name = if is_ext {
        trimmed.to_string()
    } else {
        name.to_string()
    };

    let mut settings: Vec<(String, Node)> = Vec::new();
    let mut settings_map = Map::new();
    if let Some(s_val) = m.get("settings") {
        let Some(s_map) = s_val.as_map() else {
            return Err("single-operator `settings` must be a mapping".into());
        };
        for (k, v) in s_map {
            settings.push((k.to_string(), v.clone()));
            settings_map.insert(k.to_string(), v.clone());
        }
    }
    for (k, v) in m {
        if matches!(
            k.as_str(),
            "operator"
                | "inputs"
                | "settings"
                | "@type"
                | "type"
                | "@id"
                | "id"
                | "@context"
                | "outputs"
        ) {
            continue;
        }
        settings.push((k.to_string(), v.clone()));
        settings_map.insert(k.to_string(), v.clone());
    }

    let mut inputs: Vec<(String, Node)> = Vec::new();
    if let Some(in_map) = m.get("inputs").and_then(Node::as_map) {
        for (k, v) in in_map {
            inputs.push((k.to_string(), v.clone()));
        }
    }

    let mut step = Map::new();
    step.insert("@id", Node::Str("step_1".to_string()));
    step.insert("operator", Node::Str(code_iri));
    if let Some(inp) = m.get("inputs") {
        step.insert("inputs", inp.clone());
    } else {
        step.insert("inputs", Node::Map(Map::new()));
    }
    step.insert("settings", Node::Map(settings_map));

    let mut root = Map::new();
    root.insert("@type", Node::Str("spo:Workflow".to_string()));
    root.insert("@graph", Node::List(vec![Node::Map(step)]));
    Ok((
        Node::Map(root),
        Some(SingleOpSpec {
            name: single_name,
            settings,
            inputs,
        }),
    ))
}

fn execute_workflow_sweep_dry_run(
    wf: &sp_data::workflow_graph::WorkflowGraph,
    axes: &[engine::SweepAxis],
    args: &Args,
) {
    if axes.len() > 2 {
        die(&format!(
            "--param supports 1 or 2 sweep axes, got {}",
            axes.len()
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut point_count = 1usize;
    for ax in axes {
        let sid = match &ax.step_id {
            Some(s) => {
                if !wf.steps.iter().any(|st| &st.id == s) {
                    die(&format!("--param: workflow has no step `{s}`"));
                }
                s.clone()
            }
            None if wf.steps.len() == 1 => wf.steps[0].id.clone(),
            None => die(&format!(
                "--param `{}`: multi-step workflow ({} steps) requires `<step_id>.{}=...`",
                ax.param,
                wf.steps.len(),
                ax.param
            )),
        };
        if !seen.insert((sid, ax.param.clone())) {
            die(&format!("--param: duplicate sweep target `{}`", ax.param));
        }
        point_count *= ax.values.len();
    }
    if args.has("json") {
        let mut out = Map::new();
        out.insert("ok", Node::Bool(true));
        out.insert("mode", Node::Str("sweep-dry-run".to_string()));
        out.insert("point_count", Node::Int(point_count as i64));
        out.insert("step_count", Node::Int(wf.steps.len() as i64));
        println!("{}", json::to_string(&Node::Map(out), true));
    } else {
        println!(
            "PASS: workflow sweep dry-run ({point_count} point(s), {} step(s))",
            wf.steps.len()
        );
    }
}

fn execute_workflow_sweep(
    wf: &sp_data::workflow_graph::WorkflowGraph,
    raw_params: &[&str],
    args: &Args,
    opts: &engine::WorkflowRunOptions<'_>,
    registry: &Arc<ExternalRegistry>,
) {
    let mut axes = Vec::with_capacity(raw_params.len());
    for raw in raw_params {
        axes.push(engine::parse_sweep_axis(raw).unwrap_or_else(|e| die(&e)));
    }
    if args.has("dry-run") {
        execute_workflow_sweep_dry_run(wf, &axes, args);
        return;
    }
    let executor =
        engine::CompositeExecutor::with_builtin_and_external(Some(Arc::clone(
            registry,
        )));
    let sweep = engine::sweep_workflow_graph(wf, &axes, &executor, args, opts)
        .unwrap_or_else(|e| die(&e));
    let all_ok = matches!(sweep.get("all_ok"), Some(Node::Bool(true)));
    if args.has("json") {
        println!("{}", json::to_string(&sweep, true));
    } else {
        let pts = sweep.get("point_count").and_then(Node::as_i64).unwrap_or(0);
        println!("workflow sweep: points={pts} all_ok={all_ok}");
    }
    if !all_ok {
        std::process::exit(1);
    }
}

fn execute_workflow_dry_run(
    wf: &sp_data::workflow_graph::WorkflowGraph,
    single_op: Option<&SingleOpSpec>,
    base_dir: Option<&Path>,
    args: &Args,
    registry: &ExternalRegistry,
) {
    if wf.steps.len() == 1 && registry.get(&wf.steps[0].operator).is_none() {
        let cur_clean = wf.steps[0]
            .operator
            .strip_prefix("code/")
            .unwrap_or(&wf.steps[0].operator)
            .trim();
        if let Some(op) = single_op.filter(|op| op.name == cur_clean) {
            if !op.name.starts_with("dida_") && ops::find_spdata_op(&op.name).is_none() {
                let (_name, _iri, plan_node, _) = ops::build_module_plan_node(
                    &op.name,
                    args,
                    &op.settings,
                    &op.inputs,
                    &[],
                    &[],
                    base_dir,
                )
                .unwrap_or_else(|e| die(&e));
                if args.has("json") {
                    println!("{}", json::to_string(&plan_node, true));
                } else {
                    println!("PASS: workflow dry-run (1 step: {})", op.name);
                }
                return;
            }
        }
    }
    let emitted = sp_data::workflow_graph::emit_workflow_graph(wf);
    if args.has("json") {
        println!("{}", json::to_string(&emitted, true));
    } else {
        println!(
            "PASS: workflow dry-run ({} step(s): {})",
            wf.steps.len(),
            wf.topo_order.join(" -> ")
        );
    }
}

fn format_metric_value(val: f64) -> String {
    let abs = val.abs();
    if abs != 0.0 && (abs >= 1e5 || abs < 1e-3) {
        format!("{val:.3e}")
    } else if (val - val.round()).abs() < 1e-9 && abs < 1e5 {
        format!("{val:.0}")
    } else {
        format!("{val:.4}")
    }
}

fn format_step_physics_summary(step_entry: &Node) -> Option<String> {
    const PRIORITY_KEYS: &[&str] = &[
        "ip",
        "q0",
        "q95",
        "beta_p",
        "beta_t",
        "li3",
        "r0",
        "a",
        "kappa",
        "delta_upper",
        "delta_lower",
        "p_fus",
        "p_fus_dt",
        "q_gain",
        "te_sep",
        "te_target",
        "te_sep_ev",
        "te_target_ev",
        "q_parallel",
        "p_ped",
        "t_ped",
        "b_max",
        "feasible_points",
        "converged",
        "volume",
    ];
    let step_rec = step_entry.get("record").unwrap_or(step_entry);
    let mut scalars: Vec<(String, f64, String)> = Vec::new();

    if let Some(bindings) = step_rec.get("inputs").and_then(Node::as_list) {
        for b in bindings {
            let port_node = b.get("binds_port").or_else(|| b.get("spo:binds_port"));
            let dir = port_node
                .and_then(|p| p.get("port_direction"))
                .and_then(Node::as_str)
                .unwrap_or("");
            if dir != "output" {
                continue;
            }
            let Some(name) = port_node
                .and_then(|p| p.get("port_name"))
                .and_then(Node::as_str)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if let Some(bound) = b.get("bound_to") {
                if let Some(val) = bound
                    .get("numeric_value")
                    .and_then(Node::as_f64)
                    .or_else(|| bound.as_f64())
                    .filter(|v| v.is_finite())
                {
                    let unit = bound
                        .get("has_unit")
                        .and_then(Node::as_str)
                        .unwrap_or("")
                        .trim();
                    scalars.push((name.to_string(), val, unit.to_string()));
                }
            }
        }
    }

    if let Some(outputs) = step_entry.get("outputs").and_then(Node::as_map) {
        let single_scalar = |n: &Node| -> Option<f64> {
            n.get("numeric_value")
                .and_then(Node::as_f64)
                .or_else(|| n.as_f64())
                .or_else(|| match n {
                    Node::List(items) if items.len() == 1 => items[0].as_f64(),
                    _ => None,
                })
                .filter(|x| x.is_finite())
        };
        for (k, v) in outputs {
            if let Some(val) = single_scalar(v) {
                if !scalars.iter().any(|(name, _, _)| name == k) {
                    let unit = v.get("has_unit").and_then(Node::as_str).unwrap_or("").trim();
                    scalars.push((k.clone(), val, unit.to_string()));
                }
            }
        }
        if let Some(entry_map) = outputs.get("entry").and_then(Node::as_map) {
            for (k, v) in entry_map {
                if let Some(val) = single_scalar(v) {
                    if !scalars.iter().any(|(name, _, _)| name == k) {
                        scalars.push((k.clone(), val, String::new()));
                    }
                }
            }
        }
    }

    let push_metric = |chosen: &mut Vec<String>, name: &str, val: f64, unit: &str| {
        if unit.is_empty() || unit == "1" {
            chosen.push(format!("{name}={}", format_metric_value(val)));
        } else {
            chosen.push(format!("{name}={} {unit}", format_metric_value(val)));
        }
    };

    let mut chosen: Vec<String> = Vec::new();
    for key in PRIORITY_KEYS {
        if chosen.len() >= 6 {
            break;
        }
        if let Some((name, val, unit)) = scalars.iter().find(|(n, _, _)| n == key) {
            push_metric(&mut chosen, name, *val, unit);
        }
    }
    for (name, val, unit) in &scalars {
        if chosen.len() >= 6 {
            break;
        }
        if PRIORITY_KEYS.contains(&name.as_str()) {
            continue;
        }
        push_metric(&mut chosen, name, *val, unit);
    }

    if chosen.is_empty() {
        if let Some(art_path) = step_entry
            .get("outputs")
            .and_then(|o| o.get("artifact"))
            .and_then(|a| a.get("path"))
            .and_then(Node::as_str)
        {
            chosen.push(format!("artifact={art_path}"));
        } else if let Some(ports) = step_rec.get("output_ports").and_then(Node::as_list) {
            let names: Vec<&str> = ports.iter().filter_map(Node::as_str).collect();
            if !names.is_empty() {
                chosen.push(format!("ports=[{}]", names.join(", ")));
            }
        }
    }

    if chosen.is_empty() {
        if let Some(refusal) = step_rec.get("comment").and_then(|c| {
            c.as_str_list()
                .into_iter()
                .find(|line| line.starts_with("refused:"))
        }) {
            chosen.push(refusal.to_string());
        }
    }

    if chosen.is_empty() {
        None
    } else {
        Some(chosen.join(", "))
    }
}

fn print_workflow_run_result(
    wf: &sp_data::workflow_graph::WorkflowGraph,
    res: &engine::WorkflowRunResult,
    args: &Args,
    is_resume: bool,
) {
    if args.has("json") {
        if !is_resume && wf.steps.len() == 1 {
            if let Some(step_rec) = res
                .summary
                .get("steps")
                .and_then(|s| s.get(&wf.steps[0].id))
                .and_then(|e| e.get("record"))
            {
                println!("{}", json::to_string(step_rec, true));
                return;
            }
        }
        println!("{}", json::to_string(&res.summary, true));
    } else {
        let state = if res.refused { "rejected" } else { "succeeded" };
        let verb = if is_resume { "workflow resume" } else { "workflow" };
        println!(
            "{verb}: steps={} run_state={} reused_steps={} order=[{}]",
            wf.steps.len(),
            state,
            res.reused_steps,
            wf.topo_order.join(", ")
        );
        if let Some(steps_map) = res.summary.get("steps").and_then(Node::as_map) {
            for sid in &wf.topo_order {
                if let Some(entry) = steps_map.get(sid) {
                    let op = entry
                        .get("operator")
                        .and_then(Node::as_str)
                        .unwrap_or("?");
                    let s_state = entry
                        .get("run_state")
                        .and_then(Node::as_str)
                        .unwrap_or(state);
                    match format_step_physics_summary(entry) {
                        Some(metrics) => println!("  - {sid} ({op}): {s_state} | {metrics}"),
                        None => println!("  - {sid} ({op}): {s_state}"),
                    }
                }
            }
        }
    }
}

fn find_step_mut<'a>(
    wf: &'a mut sp_data::workflow_graph::WorkflowGraph,
    sid: &str,
) -> Result<&'a mut sp_data::workflow_graph::WorkflowStep, String> {
    wf.steps
        .iter_mut()
        .find(|s| s.id == sid)
        .ok_or_else(|| format!("unknown step id `{sid}` in workflow override"))
}

pub(crate) fn is_builtin_operator(operator: &str) -> bool {
    let clean = operator.strip_prefix("code/").unwrap_or(operator).trim();
    if ops::find_spdata_op(clean).is_some()
        || matches!(clean, "dida_assimilate" | "dida_reconstruct" | "dida_uq")
    {
        return true;
    }
    #[cfg(feature = "builtin-kernel")]
    if find_module(clean).is_some() || fy_kernel::fyo::CASE_CODES.iter().any(|r| r[0] == clean) {
        return true;
    }
    false
}

fn normalize_operator_ref(raw_op: &str, registry: &ExternalRegistry) -> Result<String, String> {
    let trimmed = raw_op.trim();
    if trimmed.is_empty() {
        return Err("--replace-op: empty operator name".into());
    }
    if registry.get(trimmed).is_some() {
        return Ok(trimmed.to_string());
    }
    let clean = trimmed.strip_prefix("code/").unwrap_or(trimmed).trim();
    if is_builtin_operator(clean) {
        if trimmed.starts_with("code/") {
            Ok(trimmed.to_string())
        } else {
            Ok(format!("code/{clean}"))
        }
    } else {
        Err(format!(
            "--replace-op: unknown operator `{trimmed}` (not in internal catalog or loaded --plugin manifests)"
        ))
    }
}

pub(crate) fn validate_workflow_port_contracts(
    wf: &sp_data::workflow_graph::WorkflowGraph,
    registry: &ExternalRegistry,
) -> Result<(), String> {
    let step_map: std::collections::BTreeMap<&str, &sp_data::workflow_graph::WorkflowStep> =
        wf.steps.iter().map(|s| (s.id.as_str(), s)).collect();

    for step in &wf.steps {
        if registry.get(&step.operator).is_none() && !is_builtin_operator(&step.operator) {
            return Err(format!(
                "step `{}`: unknown or unregistered operator `{}`",
                step.id, step.operator
            ));
        }
    }

    for edge in &wf.edges {
        if edge.predicate != sp_data::document::vocab::FLOWS_TO {
            continue;
        }
        let from_port = edge.from_port.as_deref().unwrap_or("");
        let to_port = edge.to_port.as_deref().unwrap_or("");
        let src_step = step_map
            .get(edge.source.as_str())
            .ok_or_else(|| format!("missing source step `{}`", edge.source))?;
        let dst_step = step_map
            .get(edge.target.as_str())
            .ok_or_else(|| format!("missing target step `{}`", edge.target))?;

        let src_kind: Option<String> = if let Some(src_ext) = registry.get(&src_step.operator) {
            if matches!(from_port, "record" | "documents") {
                None
            } else {
                let port = src_ext
                    .outputs
                    .iter()
                    .find(|p| p.port_name == from_port)
                    .ok_or_else(|| {
                        format!(
                            "step `{}` (`{}`) does not declare output port `{from_port}` required by edge to `{}`",
                            src_step.id, src_ext.capability_id, dst_step.id
                        )
                    })?;
                port.expects_kind.as_deref().map(normalize_kind)
            }
        } else {
            inferred_fyo_kind(from_port).map(str::to_string)
        };

        let dst_kind: Option<String> = if let Some(dst_ext) = registry.get(&dst_step.operator) {
            let port = dst_ext
                .inputs
                .iter()
                .find(|p| p.port_name == to_port)
                .ok_or_else(|| {
                    format!(
                        "step `{}` (`{}`) does not declare input port `{to_port}` required by edge from `{}`",
                        dst_step.id, dst_ext.capability_id, src_step.id
                    )
                })?;
            port.expects_kind.as_deref().map(normalize_kind)
        } else {
            inferred_fyo_kind(to_port).map(str::to_string)
        };

        if let (Some(sk), Some(dk)) = (src_kind, dst_kind) {
            if sk != dk {
                return Err(format!(
                    "port kind mismatch on edge `{}`.`{from_port}` ({sk}) -> `{}`.`{to_port}` ({dk})",
                    src_step.id, dst_step.id
                ));
            }
        }
    }

    Ok(())
}

fn apply_cli_step_overrides_with_registry(
    wf: &mut sp_data::workflow_graph::WorkflowGraph,
    args: &Args,
    registry: &ExternalRegistry,
) -> Result<(), String> {
    let is_multi = wf.steps.len() > 1;

    for item in args.all("replace-op") {
        let (step, raw_op) = if let Some((sid, op)) = item.split_once('=') {
            let sid = sid.trim();
            if sid.is_empty() {
                return Err(format!("invalid --replace-op target `{item}`"));
            }
            (find_step_mut(wf, sid)?, op)
        } else if !is_multi {
            (&mut wf.steps[0], item)
        } else {
            return Err(format!(
                "--replace-op `{item}` on a multi-step workflow requires `<step_id>=<operator>`"
            ));
        };
        step.operator = normalize_operator_ref(raw_op, registry)?;
    }

    if let Some(dev) = args.flag("device") {
        if wf.steps.len() == 1 {
            wf.steps[0]
                .inputs
                .insert("device", Node::Str(dev.to_string()));
        } else {
            return Err(format!(
                "--device {dev} is ambiguous on a {}-step workflow; pass `--bind <step_id>.device=...` or `<step_id>.inputs.device=...`",
                wf.steps.len()
            ));
        }
    }

    for item in args.all("bind") {
        let Some((lhs, path)) = item.split_once('=') else {
            return Err(format!(
                "--bind `{item}` must use `<port>=<path>` or `<step_id>.<port>=<path>`"
            ));
        };
        let (step, port) = if let Some((sid, port)) = lhs.split_once('.') {
            if sid.is_empty() || port.is_empty() {
                return Err(format!("invalid --bind target `{lhs}`"));
            }
            (find_step_mut(wf, sid)?, port)
        } else if !is_multi && !lhs.is_empty() {
            (&mut wf.steps[0], lhs)
        } else {
            return Err(format!(
                "--bind `{item}` on a multi-step workflow requires `<step_id>.<port>=<path>`"
            ));
        };
        step.inputs
            .insert(port.replace('-', "_"), Node::Str(path.to_string()));
    }

    for o in &args.open {
        let val = parse_scalar(o.literal());
        let (step, field) = if let Some((sid, field)) = o.key.split_once('.') {
            if sid.is_empty() || field.is_empty() {
                return Err(format!("invalid step override `{}`", o.as_written()));
            }
            (find_step_mut(wf, sid)?, field)
        } else if !is_multi {
            (&mut wf.steps[0], o.key.as_str())
        } else {
            return Err(format!(
                "override `{}` on a multi-step workflow requires `<step_id>.<field>=<value>`",
                o.as_written()
            ));
        };
        if let Some(port) = field.strip_prefix("inputs.") {
            if port.is_empty() {
                return Err(format!("invalid input override `{}`", o.as_written()));
            }
            step.inputs.insert(port.replace('-', "_"), val);
        } else {
            step.settings.insert(field.replace('-', "_"), val);
        }
    }

    Ok(())
}

#[cfg(test)]
fn apply_cli_step_overrides(
    wf: &mut sp_data::workflow_graph::WorkflowGraph,
    args: &Args,
) -> Result<(), String> {
    apply_cli_step_overrides_with_registry(wf, args, &ExternalRegistry::default())
}

pub(crate) fn execute_loaded_workflow(loaded: LoadedWorkflow, args: &Args) {
    let registry = Arc::new(
        super::external_ops::ExternalRegistry::load_from_args(args).unwrap_or_else(|e| die(&e)),
    );
    execute_loaded_workflow_with_registry(loaded, args, &registry);
}

pub(crate) fn execute_loaded_workflow_with_registry(
    loaded: LoadedWorkflow,
    args: &Args,
    registry: &Arc<ExternalRegistry>,
) {
    let (canonical, single_op) =
        normalize_workflow_doc_with_registry(&loaded.doc, registry).unwrap_or_else(|e| die(&e));

    if let Ok(mut wf) = sp_data::workflow_graph::parse_workflow_graph(&canonical) {
        if let Err(e) = apply_cli_step_overrides_with_registry(&mut wf, args, registry) {
            die(&e);
        }
        if let Err(e) = validate_workflow_port_contracts(&wf, registry) {
            die(&e);
        }
        let effective_doc = sp_data::workflow_graph::emit_workflow_graph(&wf);
        let base_dir = loaded.file_path.as_deref().and_then(Path::parent);
        let opts = engine::WorkflowRunOptions {
            out_dir: args.flag("record").map(Path::new),
            base_dir,
            resume_from: args.flag("resume-from").map(Path::new),
            raw_source: Some(&loaded.raw_text),
            canonical_doc: Some(&effective_doc),
            offline: super::run::offline(args),
        };
        let raw_params = args.all("param");
        if !raw_params.is_empty() {
            execute_workflow_sweep(&wf, &raw_params, args, &opts, registry);
            return;
        }
        if args.has("dry-run") {
            execute_workflow_dry_run(&wf, single_op.as_ref(), base_dir, args, registry);
            return;
        }
        let executor =
            engine::CompositeExecutor::with_builtin_and_external(Some(Arc::clone(
                registry,
            )));
        let res = engine::run_workflow_graph(&wf, &executor, args, &opts)
            .unwrap_or_else(|e| die(&e));
        print_workflow_run_result(&wf, &res, args, false);
        if res.refused {
            std::process::exit(1);
        }
        return;
    }

    if !args.all("replace-op").is_empty() {
        die("--replace-op requires a WorkflowGraph (`@graph`) or single-operator spec");
    }

    if let Some(ref op) = single_op {
        if !op.name.starts_with("dida_") && registry.get(&op.name).is_none() {
            let base_dir = loaded.file_path.as_deref().and_then(Path::parent);
            if !args.all("param").is_empty() {
                ops::run_single_module_sweep(
                    &op.name,
                    args,
                    &op.settings,
                    &op.inputs,
                    base_dir,
                    Some((&loaded.raw_text, &canonical)),
                );
            } else {
                ops::run_single_module_with_spec(
                    &op.name,
                    args,
                    &op.settings,
                    &op.inputs,
                    &[],
                    base_dir,
                    Some((&loaded.raw_text, &canonical)),
                );
            }
            return;
        }
    }

    if !args.all("param").is_empty() {
        die("--param sweep currently requires a single-operator spec (`operator: <name>`)");
    }

    let steps = validate_document_with_registry(&canonical, registry).unwrap_or_else(|e| {
        eprintln!("fy run: {e}");
        std::process::exit(1);
    });

    if args.has("dry-run") && single_op.as_ref().is_some_and(|op| op.name.starts_with("dida_")) {
        if args.has("json") {
            println!("{}", json::to_string(&canonical, true));
        } else {
            println!(
                "workflow dry-run: {} step ({})",
                steps.len(),
                single_op.as_ref().map(|o| o.name.as_str()).unwrap_or("dida")
            );
        }
        return;
    }

    #[cfg(feature = "diag")]
    if has_dida_operator(&canonical, &steps) && !args.has("dry-run") {
        let out_dir = args.flag("record").map(Path::new);
        if let Some(dir) = out_dir {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(dir.join("input_spec.txt"), &loaded.raw_text);
            let _ = std::fs::write(
                dir.join("input_spec.sha256"),
                format!("{}\n", sha256_hex(loaded.raw_text.as_bytes())),
            );
            let _ = std::fs::write(
                dir.join("workflow.jsonld"),
                json::to_string(&canonical, true) + "\n",
            );
        }
        let rec = fy_dida::workflow::run_workflow_graph(&canonical, out_dir).unwrap_or_else(|e| {
            eprintln!("fy run: {e}");
            std::process::exit(1);
        });
        if args.has("json") {
            println!("{}", json::to_string(&rec, true));
        } else {
            println!(
                "workflow run: completed {} DIDA workflow step(s)",
                steps.len()
            );
        }
        return;
    }

    let mut temp_file: Option<PathBuf> = None;
    let file_for_run = if let Some(ref p) = loaded.file_path {
        p.display().to_string()
    } else if let Some(dir) = args.flag("record") {
        let out = Path::new(dir);
        let _ = std::fs::create_dir_all(out);
        let wf_path = out.join("workflow.jsonld");
        let _ = std::fs::write(out.join("input_spec.txt"), &loaded.raw_text);
        let _ = std::fs::write(
            out.join("input_spec.sha256"),
            format!("{}\n", sha256_hex(loaded.raw_text.as_bytes())),
        );
        if let Err(e) = std::fs::write(&wf_path, json::to_string(&canonical, true) + "\n") {
            die(&format!("{}: {e}", wf_path.display()));
        }
        wf_path.display().to_string()
    } else {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp = std::env::temp_dir()
            .join(format!("fy_workflow_{}_{}.jsonld", std::process::id(), nanos));
        if let Err(e) = std::fs::write(&tmp, json::to_string(&canonical, true) + "\n") {
            die(&format!("{}: {e}", tmp.display()));
        }
        let s = tmp.display().to_string();
        temp_file = Some(tmp);
        s
    };

    let mut argv = vec!["run".to_string(), file_for_run];
    for f in args.all("facts") {
        argv.push("--facts".into());
        argv.push(f.to_string());
    }
    for c in args.all("cases") {
        argv.push("--cases".into());
        argv.push(c.to_string());
    }
    if let Some(d) = args.flag("device") {
        argv.push("--device".into());
        argv.push(d.to_string());
    }
    for b in args.all("bind") {
        argv.push("--bind".into());
        argv.push(b.to_string());
    }
    if let Some(r) = args.flag("record") {
        argv.push("--record".into());
        argv.push(r.to_string());
    }
    if args.has("offline") {
        argv.push("--offline".into());
    }
    if args.has("dry-run") {
        argv.push("--dry-run".into());
    }
    if args.has("json") {
        argv.push("--json".into());
    }
    super::dispatch_spec_argv(&argv, super::run::run);
    if let Some(tmp) = temp_file {
        let _ = std::fs::remove_file(tmp);
    }
}

fn step_summary(step: &Node) -> Node {
    let id = step
        .get("id")
        .or_else(|| step.get("@id"))
        .and_then(Node::as_str)
        .unwrap_or("?")
        .to_string();
    let code = step
        .get("prescribes_code")
        .and_then(|c| c.get("id").or_else(|| c.get("@id")))
        .and_then(Node::as_str)
        .unwrap_or("?")
        .to_string();
    let mut m = Map::new();
    m.insert("id", Node::Str(id));
    m.insert("code", Node::Str(code));
    Node::Map(m)
}

/// Validate a JSON-LD workflow document via `case::workflow_steps_of` and return its resolved steps.
#[allow(dead_code)]
pub(crate) fn validate_document(doc: &Node) -> Result<Vec<Node>, String> {
    validate_document_with_registry(doc, &ExternalRegistry::default())
}

pub(crate) fn validate_document_with_registry(
    doc: &Node,
    registry: &ExternalRegistry,
) -> Result<Vec<Node>, String> {
    let (canonical, _) = normalize_workflow_doc_with_registry(doc, registry)?;
    match case::workflow_steps_of(&canonical) {
        Ok(Some(steps)) => Ok(steps),
        Ok(None) => Err("document contains no WorkflowGraph (`@graph`) or stepped parts".into()),
        Err(e) => Err(e.0),
    }
}

fn validate_or_plan_workflow(
    doc: &Node,
    args: &Args,
    registry: &ExternalRegistry,
) -> Result<Vec<Node>, String> {
    let (canonical, _) = normalize_workflow_doc_with_registry(doc, registry)?;
    if let Ok(mut wf) = sp_data::workflow_graph::parse_workflow_graph(&canonical) {
        apply_cli_step_overrides_with_registry(&mut wf, args, registry)?;
        validate_workflow_port_contracts(&wf, registry)?;
        let effective = sp_data::workflow_graph::emit_workflow_graph(&wf);
        return validate_document_with_registry(&effective, registry);
    }
    if !args.all("replace-op").is_empty() {
        return Err("--replace-op requires a WorkflowGraph (`@graph`) or single-operator spec".into());
    }
    validate_document_with_registry(&canonical, registry)
}

#[cfg(feature = "diag")]
fn has_dida_operator(doc: &Node, steps: &[Node]) -> bool {
    let _ = doc;
    steps.iter().any(|s| {
        s.get("prescribes_code")
            .and_then(|c| c.get("id").or_else(|| c.get("@id")))
            .and_then(Node::as_str)
            .is_some_and(|c| c.contains("dida_"))
    })
}

pub(crate) fn run_builtins(args: &Args) {
    super::apply_facts(args);
    cmd_builtins(args);
}

pub(crate) fn run_ops(args: &Args) {
    super::apply_facts(args);
    let registry = Arc::new(
        super::external_ops::ExternalRegistry::load_from_args(args).unwrap_or_else(|e| die(&e)),
    );
    ops::cmd_ops(args, &registry);
}

pub(crate) fn run_validate(args: &Args) {
    super::apply_facts(args);
    let registry = Arc::new(
        super::external_ops::ExternalRegistry::load_from_args(args).unwrap_or_else(|e| die(&e)),
    );
    run_validate_or_plan(args, &registry, false);
}

fn run_validate_or_plan(args: &Args, registry: &Arc<ExternalRegistry>, is_plan: bool) {
    let loaded = load_workflow_input(args, "file").unwrap_or_else(|e| die(&e));
    let steps = validate_or_plan_workflow(&loaded.doc, args, registry).unwrap_or_else(|e| {
        if args.has("json") {
            let mut out = Map::new();
            out.insert("ok", Node::Bool(false));
            out.insert("error", Node::Str(e.clone()));
            println!("{}", json::to_string(&Node::Map(out), true));
        } else {
            eprintln!("fy validate workflow: FAIL: {e}");
        }
        std::process::exit(1);
    });
    if args.has("json") {
        let mut out = Map::new();
        out.insert("ok", Node::Bool(true));
        out.insert("step_count", Node::Int(steps.len() as i64));
        out.insert(
            "steps",
            Node::List(steps.iter().map(step_summary).collect()),
        );
        println!("{}", json::to_string(&Node::Map(out), true));
    } else {
        println!("PASS: workflow valid ({} step(s))", steps.len());
        for (i, s) in steps.iter().enumerate() {
            let sum = step_summary(s);
            println!(
                "  {:>2}. {}  {}",
                i + 1,
                sum.get("id").and_then(Node::as_str).unwrap_or("?"),
                sum.get("code").and_then(Node::as_str).unwrap_or("?"),
            );
        }
        if is_plan {
            if let Some(spec) = loaded
                .origin
                .strip_prefix("builtin:")
                .and_then(find_builtin_workflow)
            {
                if !spec.required_overrides.is_empty() {
                    println!("  Required: {}", spec.required_overrides.join(" "));
                }
                if !spec.example_cmd.is_empty() {
                    println!("  Example:  {}", spec.example_cmd);
                }
            }
        }
    }
}

pub fn run(args: &Args) {
    super::apply_facts(args);
    let registry = Arc::new(
        super::external_ops::ExternalRegistry::load_from_args(args).unwrap_or_else(|e| die(&e)),
    );
    match args.word(1) {
        "builtins" => cmd_builtins(args),
        "ops" => ops::cmd_ops(args, &registry),
        "op" => ops::cmd_op(args, &registry),
        "validate" => run_validate_or_plan(args, &registry, false),
        "plan" => run_validate_or_plan(args, &registry, true),
        "run" => {
            let loaded = load_workflow_input(args, "file").unwrap_or_else(|e| die(&e));
            execute_loaded_workflow_with_registry(loaded, args, &registry);
        }
        "resume" => {
            if let Some(rf) = args.flag("resume-from") {
                let p = Path::new(rf);
                let wf_file = p.join("workflow.jsonld");
                let wf_rec = p.join("workflow_record.jsonld");
                if p.is_dir() && wf_file.is_file() && wf_rec.is_file() {
                    let raw = std::fs::read_to_string(&wf_file).unwrap_or_else(|e| {
                        die(&format!("--resume-from {}: {e}", wf_file.display()))
                    });
                    let doc = parse_inline_or_yaml(&raw).unwrap_or_else(|e| die(&e));
                    let (canonical, _) = normalize_workflow_doc_with_registry(&doc, &registry)
                        .unwrap_or_else(|e| die(&e));
                    if let Ok(wf) = sp_data::workflow_graph::parse_workflow_graph(&canonical) {
                        if let Err(e) = validate_workflow_port_contracts(&wf, &registry) {
                            die(&e);
                        }
                        let executor =
                            engine::CompositeExecutor::with_builtin_and_external(
                                Some(Arc::clone(&registry)),
                            );
                        let original_base = engine::recorded_workflow_base(p);
                        let opts = engine::WorkflowRunOptions {
                            out_dir: Some(args.flag("record").map(Path::new).unwrap_or(p)),
                            base_dir: original_base.as_deref().or(Some(p)),
                            resume_from: Some(p),
                            raw_source: Some(&raw),
                            canonical_doc: Some(&canonical),
                            offline: super::run::offline(args),
                        };
                        let res =
                            engine::run_workflow_graph(&wf, &executor, args, &opts)
                                .unwrap_or_else(|e| die(&e));
                        print_workflow_run_result(&wf, &res, args, true);
                        if res.refused {
                            std::process::exit(1);
                        }
                        return;
                    }
                }
            }
            let mut argv = vec!["run".to_string()];
            if let Some(rf) = args.flag("resume-from") {
                let p = Path::new(rf);
                let plan_target = if p.is_dir() {
                    if p.join("plan.jsonld").is_file() {
                        p.join("plan.jsonld").display().to_string()
                    } else if p.join("workflow.jsonld").is_file() {
                        p.join("workflow.jsonld").display().to_string()
                    } else {
                        die(&format!(
                            "--resume-from {}: directory contains no stepped plan (`plan.jsonld` / `workflow.jsonld`)",
                            p.display()
                        ));
                    }
                } else {
                    rf.to_string()
                };
                argv.push(plan_target);
                argv.push("--resume-from".into());
                argv.push(rf.to_string());
            }
            if let Some(r) = args.flag("record") {
                argv.push("--record".into());
                argv.push(r.to_string());
            }
            if args.has("json") {
                argv.push("--json".into());
            }
            super::dispatch_spec_argv(&argv, super::run::run);
        }
        "inspect" => {
            let target = args.flag("record").unwrap_or_else(|| die("give --record <DIR|FILE>"));
            let p = Path::new(target);
            let file = if p.is_dir() {
                let rec = p.join("record.jsonld");
                if rec.is_file() { rec } else { p.join("workflow_record.jsonld") }
            } else {
                p.to_path_buf()
            };
            let text = std::fs::read_to_string(&file).unwrap_or_else(|e| {
                eprintln!("fy run inspect {}: {e}", file.display());
                std::process::exit(1);
            });
            let node = json::parse(&text).unwrap_or_else(|e| {
                eprintln!("fy run inspect {}: {e:?}", file.display());
                std::process::exit(1);
            });
            if args.has("json") {
                print!("{text}");
            } else {
                let id = node.get("id").and_then(Node::as_str).unwrap_or("workflow");
                let state = node
                    .get("run_state")
                    .and_then(Node::as_str)
                    .unwrap_or("completed");
                println!("run inspect: id={id} run_state={state} path={}", file.display());
            }
        }
        other => die(&format!("unknown subcommand `{other}`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_document_rejects_static_vpl_before_workflow_planning() {
        let doc = json::parse(r#"{"@type":["spo:Workflow","spo:VPLWorkflow"],"@graph":[]}"#).unwrap();
        let error = validate_document(&doc).unwrap_err();
        assert!(error.contains("Static VPL"));
        let doc = json::parse(r#"{"@type":"spo:Workflow","spo:vpl_profile_version":1,"@graph":[]}"#).unwrap();
        assert!(validate_document(&doc).unwrap_err().contains("Static VPL"));
    }

    #[test]
    fn validate_document_rejects_legacy_edges_and_orders_dag() {
        let bad = json::parse(r#"{"@type": "spo:Workflow", "$edges": []}"#).unwrap();
        assert!(validate_document(&bad).is_err());

        let good = json::parse(
            r#"{
              "@type": "spo:Workflow",
              "@graph": [
                {
                  "@id": "step_b",
                  "operator": "code/pedestal",
                  "inputs": {},
                  "settings": {}
                },
                {
                  "@id": "step_a",
                  "operator": "code/sol",
                  "spo:flows_to": {
                    "@id": "step_b",
                    "@annotation": { "from_port": "te_sep", "to_port": "te" }
                  },
                  "inputs": {},
                  "settings": {}
                }
              ]
            }"#,
        )
        .unwrap();
        let steps = validate_document(&good).unwrap();
        assert_eq!(steps.len(), 2);
        let id0 = steps[0].get("@id").or_else(|| steps[0].get("id")).and_then(Node::as_str);
        let id1 = steps[1].get("@id").or_else(|| steps[1].get("id")).and_then(Node::as_str);
        assert_eq!(id0, Some("step_a"));
        assert_eq!(id1, Some("step_b"));
    }

    #[cfg(feature = "builtin-kernel")]
    #[test]
    fn inline_shorthand_and_yaml_lift_to_one_node_workflow_graph() {
        let yaml_node = parse_inline_or_yaml("operator: rf_ray, toroidal_angle_deg: 15").unwrap();
        let (canonical, single) = normalize_workflow_doc(&yaml_node).unwrap();
        let single = single.expect("single-op metadata");
        assert_eq!(single.name, "rf_ray");
        assert_eq!(
            single.settings.iter().find(|(k, _)| k == "toroidal_angle_deg").and_then(|(_, v)| v.as_i64()),
            Some(15)
        );
        let steps = validate_document(&canonical).unwrap();
        assert_eq!(steps.len(), 1);
        let code = steps[0]
            .get("prescribes_code")
            .and_then(|c| c.get("@id").or_else(|| c.get("id")))
            .and_then(Node::as_str);
        assert_eq!(code, Some("code/rf_ray"));

        let json_node = parse_inline_or_yaml(r#"{"operator": "pedestal", "ne_ped": 0.6}"#).unwrap();
        let (canonical2, single2) = normalize_workflow_doc(&json_node).unwrap();
        assert_eq!(single2.unwrap().name, "pedestal");
        assert_eq!(validate_document(&canonical2).unwrap().len(), 1);
    }

    #[test]
    fn builtin_workflows_are_unique_and_validate_through_dag_gate() {
        assert_eq!(BUILTIN_WORKFLOWS.len(), 33);
        let multi_count = BUILTIN_WORKFLOWS.iter().filter(|b| b.graph_json.is_some()).count();
        assert_eq!(multi_count, 7);
        let mut seen = std::collections::BTreeSet::new();
        for b in BUILTIN_WORKFLOWS {
            assert!(seen.insert(b.name), "duplicate builtin workflow {}", b.name);
            assert!(
                !b.recommended_views.is_empty(),
                "builtin {} must declare at least one recommended view",
                b.name
            );
            assert!(
                !b.example_cmd.is_empty(),
                "builtin {} must declare non-empty example_cmd",
                b.name
            );
            assert_eq!(
                b.runnable_default,
                b.required_overrides.is_empty(),
                "builtin {} runnable_default must match empty required_overrides",
                b.name
            );
            let node = builtin_workflow_node(b);
            let steps = validate_document(&node).expect(b.name);
            let (canon, single) = normalize_workflow_doc(&node).expect(b.name);
            let parsed = sp_data::workflow_graph::parse_workflow_graph(&canon).expect(b.name);

            if b.graph_json.is_some() {
                assert!(
                    steps.len() >= 2,
                    "multi-step builtin {} expected >=2 steps, got {}",
                    b.name,
                    steps.len()
                );
                assert_eq!(parsed.steps.len(), steps.len());
                assert!(single.is_none(), "multi-step builtin {} must not flatten", b.name);
            } else {
                assert_eq!(steps.len(), 1, "builtin {} step count", b.name);
                assert!(
                    b.operator.starts_with("code/"),
                    "builtin {} operator IRI must be canonical code/*: {}",
                    b.name,
                    b.operator
                );
                let single = single.expect("single-op extraction on 1-node @graph");
                let expect_name = b.operator.strip_prefix("code/").unwrap_or(b.operator);
                assert_eq!(single.name, expect_name);
            }
        }
    }

    #[test]
    fn step_physics_summary_formats_priority_scalars_and_artifacts() {
        let entry = json::parse(
            r#"{
              "operator": "code/equilibrium_analyze",
              "run_state": "succeeded",
              "record": {
                "inputs": [
                  {
                    "binds_port": { "port_name": "q0", "port_direction": "output" },
                    "bound_to": { "numeric_value": 0.8346, "has_unit": "1" }
                  },
                  {
                    "binds_port": { "port_name": "li3", "port_direction": "output" },
                    "bound_to": { "numeric_value": 0.6512, "has_unit": "1" }
                  },
                  {
                    "binds_port": { "port_name": "ip", "port_direction": "output" },
                    "bound_to": { "numeric_value": 3452667.0, "has_unit": "A" }
                  }
                ]
              },
              "outputs": {}
            }"#,
        )
        .unwrap();
        let line = format_step_physics_summary(&entry).unwrap();
        assert!(line.contains("ip=3.453e6 A"), "got: {line}");
        assert!(line.contains("q0=0.8346"), "got: {line}");
        assert!(line.contains("li3=0.6512"), "got: {line}");

        let art_entry = json::parse(
            r#"{
              "operator": "code/spdata_write",
              "run_state": "succeeded",
              "record": {},
              "outputs": { "artifact": { "path": "/tmp/out.imas.jsonld" } }
            }"#,
        )
        .unwrap();
        assert_eq!(
            format_step_physics_summary(&art_entry).as_deref(),
            Some("artifact=/tmp/out.imas.jsonld")
        );
    }

    #[test]
    fn cli_step_overrides_apply_to_single_and_multi_step_workflows() {
        use crate::cli::{parse, spec, Parsed, HOST};

        let single_spec = find_builtin_workflow("pulse/edge").unwrap();
        let (canon1, _) = normalize_workflow_doc(&builtin_workflow_node(single_spec)).unwrap();
        let mut wf1 = sp_data::workflow_graph::parse_workflow_graph(&canon1).unwrap();
        let argv1: Vec<String> = [
            "run",
            "builtin:pulse/edge",
            "delta=0.38",
            "--device",
            "east",
            "--bind",
            "equilibrium=seed.jsonld",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        let args1 = match parse(spec(), HOST, "fy", &argv1) {
            Parsed::Run(a) => a,
            other => panic!("unexpected parse outcome: {other:?}"),
        };
        apply_cli_step_overrides(&mut wf1, &args1).unwrap();
        assert_eq!(wf1.steps[0].settings.get("delta").and_then(Node::as_f64), Some(0.38));
        assert_eq!(wf1.steps[0].inputs.get("device").and_then(Node::as_str), Some("east"));
        assert_eq!(
            wf1.steps[0].inputs.get("equilibrium").and_then(Node::as_str),
            Some("seed.jsonld")
        );

        let multi_spec = find_builtin_workflow("data/convert").unwrap();
        let (canon_m, _) = normalize_workflow_doc(&builtin_workflow_node(multi_spec)).unwrap();
        let mut wfm = sp_data::workflow_graph::parse_workflow_graph(&canon_m).unwrap();
        let argv_m: Vec<String> = [
            "run",
            "builtin:data/convert",
            "step_1.path=input.geqdsk",
            "step_2.layout=imas",
            "step_3.output=out.imas.jsonld",
            "--bind",
            "step_1.extra=extra.jsonld",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        let args_m = match parse(spec(), HOST, "fy", &argv_m) {
            Parsed::Run(a) => a,
            other => panic!("unexpected parse outcome: {other:?}"),
        };
        apply_cli_step_overrides(&mut wfm, &args_m).unwrap();
        assert_eq!(
            wfm.steps[0].settings.get("path").and_then(Node::as_str),
            Some("input.geqdsk")
        );
        assert_eq!(
            wfm.steps[0].inputs.get("extra").and_then(Node::as_str),
            Some("extra.jsonld")
        );
        assert_eq!(
            wfm.steps[1].settings.get("layout").and_then(Node::as_str),
            Some("imas")
        );
        assert_eq!(
            wfm.steps[2].settings.get("output").and_then(Node::as_str),
            Some("out.imas.jsonld")
        );

        // Unqualified override on a multi-step DAG must error cleanly.
        let mut wfm_err = sp_data::workflow_graph::parse_workflow_graph(&canon_m).unwrap();
        let argv_bad: Vec<String> = ["run", "builtin:data/convert", "layout=imas"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let args_bad = match parse(spec(), HOST, "fy", &argv_bad) {
            Parsed::Run(a) => a,
            other => panic!("unexpected parse outcome: {other:?}"),
        };
        assert!(apply_cli_step_overrides(&mut wfm_err, &args_bad).is_err());
    }

    #[test]
    fn spdata_operators_and_sweep_step_prefixes_normalize_and_parse() {
        for op in ["spdata_read", "spdata_convert", "spdata_merge", "spdata_write"] {
            let doc = parse_inline_or_yaml(&format!("operator: {op}, format: json")).unwrap();
            let (canonical, single) = normalize_workflow_doc(&doc).unwrap();
            assert_eq!(single.unwrap().name, op);
            let wf = sp_data::workflow_graph::parse_workflow_graph(&canonical).unwrap();
            assert_eq!(wf.steps.len(), 1);
            assert_eq!(wf.steps[0].operator, format!("code/{op}"));
        }
        let ax = super::engine::parse_sweep_axis("step_a.delta=0.25:0.45:3").unwrap();
        assert_eq!(ax.step_id.as_deref(), Some("step_a"));
        assert_eq!(ax.param, "delta");
        assert_eq!(ax.values.len(), 3);
        assert!(super::engine::parse_sweep_axis(".delta=0.25:0.45:3").is_err());
    }

    #[cfg(feature = "builtin-kernel")]
    #[test]
    fn replace_op_and_port_contract_validation_on_builtins() {
        use crate::cli::{parse, spec, Parsed, HOST};

        let tmp = std::env::temp_dir().join(format!(
            "fy_wf_replace_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let script = tmp.join("noop.py");
        std::fs::write(&script, "print('noop')\n").unwrap();

        let good_manifest = tmp.join("good.op.jsonld");
        std::fs::write(
            &good_manifest,
            r#"{
              "@type": "spo:CapabilityDeclaration",
              "capability_id": "ext/test/good_gs",
              "capability_version": "0.1.0",
              "exposed_port": [
                {"@type": "spo:PortDefinition", "port_name": "equilibrium", "port_direction": "input", "expects_kind": "fyo:equilibrium", "required": true},
                {"@type": "spo:PortDefinition", "port_name": "equilibrium", "port_direction": "output", "expects_kind": "fyo:equilibrium", "required": true}
              ],
              "execution": { "transport": "cli", "command": ["python3", "noop.py"], "digest_files": ["noop.py"] }
            }"#,
        )
        .unwrap();

        let bad_kind_manifest = tmp.join("bad_kind.op.jsonld");
        std::fs::write(
            &bad_kind_manifest,
            r#"{
              "@type": "spo:CapabilityDeclaration",
              "capability_id": "ext/test/wrong_kind",
              "capability_version": "0.1.0",
              "exposed_port": [
                {"@type": "spo:PortDefinition", "port_name": "equilibrium", "port_direction": "input", "expects_kind": "fyo:equilibrium", "required": true},
                {"@type": "spo:PortDefinition", "port_name": "equilibrium", "port_direction": "output", "expects_kind": "fyo:core_profiles", "required": true}
              ],
              "execution": { "transport": "cli", "command": ["python3", "noop.py"] }
            }"#,
        )
        .unwrap();

        let bad_port_manifest = tmp.join("bad_port.op.jsonld");
        std::fs::write(
            &bad_port_manifest,
            r#"{
              "@type": "spo:CapabilityDeclaration",
              "capability_id": "ext/test/wrong_port",
              "capability_version": "0.1.0",
              "exposed_port": [
                {"@type": "spo:PortDefinition", "port_name": "core_profiles", "port_direction": "output", "expects_kind": "fyo:core_profiles", "required": true}
              ],
              "execution": { "transport": "cli", "command": ["python3", "noop.py"] }
            }"#,
        )
        .unwrap();

        let registry = ExternalRegistry::load_from_paths(&[tmp.clone()]).unwrap();

        // 1. Replace step_1 on multi-step builtin `eq/solve-and-analyze` with compatible external op.
        let multi_spec = find_builtin_workflow("eq/solve-and-analyze").unwrap();
        let doc = builtin_workflow_node(multi_spec);
        let argv_ok: Vec<String> = [
            "run",
            "plan",
            "builtin:eq/solve-and-analyze",
            "--replace-op",
            "step_1=ext/test/good_gs",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        let args_ok = match parse(spec(), HOST, "fy", &argv_ok) {
            Parsed::Run(a) => a,
            other => panic!("unexpected parse: {other:?}"),
        };
        let steps = validate_or_plan_workflow(&doc, &args_ok, &registry).unwrap();
        assert_eq!(steps.len(), 2);
        let step0_code = steps[0]
            .get("prescribes_code")
            .and_then(|c| c.get("@id").or_else(|| c.get("id")))
            .and_then(Node::as_str);
        assert_eq!(step0_code, Some("ext/test/good_gs"));

        // 2. Replace step_1 with incompatible output kind -> must fail validation.
        let argv_bad_kind: Vec<String> = [
            "validate",
            "workflow",
            "builtin:eq/solve-and-analyze",
            "--replace-op",
            "step_1=ext/test/wrong_kind",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        let args_bad_kind = match parse(spec(), HOST, "fy", &argv_bad_kind) {
            Parsed::Run(a) => a,
            other => panic!("unexpected parse: {other:?}"),
        };
        let err_kind = validate_or_plan_workflow(&doc, &args_bad_kind, &registry).unwrap_err();
        assert!(err_kind.contains("port kind mismatch"), "{err_kind}");

        // 3. Replace step_1 with missing output port -> must fail validation.
        let argv_bad_port: Vec<String> = [
            "validate",
            "workflow",
            "builtin:eq/solve-and-analyze",
            "--replace-op",
            "step_1=ext/test/wrong_port",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        let args_bad_port = match parse(spec(), HOST, "fy", &argv_bad_port) {
            Parsed::Run(a) => a,
            other => panic!("unexpected parse: {other:?}"),
        };
        let err_port = validate_or_plan_workflow(&doc, &args_bad_port, &registry).unwrap_err();
        assert!(err_port.contains("does not declare output port `equilibrium`"), "{err_port}");

        // 4. Single-step builtin replacement works without `<step_id>=` prefix.
        let single_spec = find_builtin_workflow("eq/solve").unwrap();
        let doc_single = builtin_workflow_node(single_spec);
        let argv_single: Vec<String> = [
            "run",
            "plan",
            "builtin:eq/solve",
            "--replace-op",
            "ext/test/good_gs",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        let args_single = match parse(spec(), HOST, "fy", &argv_single) {
            Parsed::Run(a) => a,
            other => panic!("unexpected parse: {other:?}"),
        };
        let steps_single = validate_or_plan_workflow(&doc_single, &args_single, &registry).unwrap();
        assert_eq!(steps_single.len(), 1);
        assert_eq!(
            steps_single[0]
                .get("prescribes_code")
                .and_then(|c| c.get("@id").or_else(|| c.get("id")))
                .and_then(Node::as_str),
            Some("ext/test/good_gs")
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn scientific_views_catalog_is_valid_spo_and_covers_all_builtin_recommended_views() {
        let manifest = scientific_views_manifest_node();
        assert_eq!(manifest.get("@type").and_then(Node::as_str), Some("spo:PresentationSpecification"));
        assert_eq!(manifest.get("id").and_then(Node::as_str), Some("fylite.scientific-views"));
        let views = scientific_views_catalog().expect("converged BUILTIN_VIEWS");
        assert_eq!(views.len(), 6);
        assert_eq!(recommended_views_for_outputs(&["equilibrium"]), vec!["eq2d", "profile"]);
        let mut view_ids = std::collections::BTreeSet::new();
        let mut view_kinds = std::collections::BTreeSet::new();
        for view in &views {
            assert_eq!(view.get("@type").and_then(Node::as_str), Some("spo:View"));
            let id = view.get("id").and_then(Node::as_str).expect("view id");
            assert!(view_ids.insert(id.to_string()), "duplicate view id {id}");
            let plot_kind = view.get("plot_kind").and_then(Node::as_str).expect("plot_kind");
            let view_kind = view.get("view_kind").and_then(Node::as_str).expect("view_kind");
            assert_eq!(view_kind, plot_kind, "view {id} view_kind must match plot_kind");
            assert!(
                view.get("display_label").and_then(Node::as_str).is_some(),
                "view {id} missing display_label"
            );
            let has_ports = match view.get("binds_ports") {
                Some(Node::List(ports)) => !ports.is_empty(),
                Some(Node::Array(arr)) => arr.as_str().map_or(false, |ports| !ports.is_empty()),
                _ => false,
            };
            assert!(has_ports, "view {id} missing non-empty binds_ports");
            view_kinds.insert(view_kind.to_string());
        }

        for b in BUILTIN_WORKFLOWS {
            for rec in b.recommended_views {
                assert!(
                    view_kinds.contains(*rec),
                    "builtin {} recommends unknown view `{rec}` missing from scientific-views.json",
                    b.name
                );
            }
        }
    }

    #[test]
    fn builtins_json_emits_presentation_annex_without_mutating_workflow() {
        let spec = find_builtin_workflow("eq/solve-and-analyze").unwrap();
        let entry = builtin_json_entry(spec);
        let doc = entry.get("document").expect("document");
        assert_eq!(doc.get("@type").and_then(Node::as_str), Some("spo:Workflow"));
        assert!(doc.get("presentation").is_none());

        let pres = entry.get("presentation").expect("presentation annex");
        assert_eq!(
            pres.get("@type").and_then(Node::as_str),
            Some("spo:PresentationSpecification")
        );
        assert_eq!(
            pres.get("presents").and_then(Node::as_str),
            Some("workflow/eq/solve-and-analyze")
        );
        let Some(Node::List(has_view)) = pres.get("has_view") else {
            panic!("presentation.has_view must be list");
        };
        assert_eq!(has_view.len(), 2);
        assert_eq!(
            has_view[0].get("view_kind").and_then(Node::as_str),
            Some("eq2d")
        );
        assert_eq!(
            has_view[0].get("source_step").and_then(Node::as_str),
            Some("step_2")
        );
    }
}

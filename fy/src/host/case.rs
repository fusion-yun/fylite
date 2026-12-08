//! CLI adapter to the shared document execution library.
use crate::{checksum::sha256_hex, document::Array, document::Node, json};
#[cfg(feature = "builtin-kernel")]
pub use fy_kernel::document::case::*;
#[cfg(all(feature = "builtin-kernel", test))]
use crate::{fyo_interface as fi, kernel::RawOutcome};
#[cfg(not(feature = "builtin-kernel"))]
pub use generic_case::*;

#[cfg(not(feature = "builtin-kernel"))]
mod generic_case {
    use crate::document::{Map, Node};
    use std::path::PathBuf;

    #[derive(Debug, Clone)]
    pub struct Source {
        pub path: PathBuf,
        pub id: Option<String>,
        pub sha256: String,
        pub bytes: usize,
    }

    #[derive(Debug, Clone)]
    pub struct CaseError(pub String);
    impl std::fmt::Display for CaseError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }
    impl std::error::Error for CaseError {}

    #[derive(Debug, Clone)]
    pub struct JsonRun {
        pub refused: bool,
        pub record_json: String,
    }

    #[derive(Debug, Clone)]
    pub struct JsonError {
        pub code: i32,
        pub message: String,
    }

    pub fn get<'a>(m: &'a Map, keys: &[&str]) -> Option<&'a Node> {
        keys.iter().find_map(|k| m.get(k))
    }

    pub fn workflow_steps_of(node: &Node) -> Result<Option<Vec<Node>>, CaseError> {
        if let Some(m) = node.as_map() {
            if m.contains_key("$nodes") || m.contains_key("$edges") {
                return Err(CaseError(
                    "legacy `$nodes`/`$edges` edge-list dialect is rejected; use JSON-LD-star @graph"
                        .into(),
                ));
            }
            if m.contains_key("@graph") {
                let wf = sp_data::workflow_graph::parse_workflow_graph(node)
                    .map_err(|e| CaseError(e.to_string()))?;
                let mut steps = Vec::with_capacity(wf.topo_order.len());
                for sid in &wf.topo_order {
                    if let Some(st) = wf.steps.iter().find(|s| &s.id == sid) {
                        let mut sm = Map::new();
                        sm.insert("id", Node::Str(st.id.clone()));
                        sm.insert("operator", Node::Str(st.operator.clone()));
                        steps.push(Node::Map(sm));
                    }
                }
                return Ok(Some(steps));
            }
            if let Some(Node::List(parts)) = m.get("has_occurrent_part").or_else(|| m.get("fylite:steps")) {
                return Ok(Some(parts.clone()));
            }
        }
        Ok(None)
    }

    pub fn run_json(
        _text: &str,
        _base: Option<&std::path::Path>,
        _kernel: Option<&std::path::Path>,
    ) -> Result<JsonRun, JsonError> {
        Err(JsonError {
            code: sp_doc::dispatch::ERR_SCOPE,
            message: "built-in kernel execution requires feature `builtin-kernel` or `--plugin` external operators".into(),
        })
    }
}
use std::path::Path;
#[cfg(all(test, feature = "builtin-kernel"))]
use std::path::PathBuf;
const STATIC_VPL: &str =
    "Static VPL declarations are editable documents and cannot be executed by FyLite";

pub(crate) fn reject_static_vpl(node: &Node) -> Result<(), String> {
    let is_type = |value: &Node| {
        value.as_str().is_some_and(|name| {
            matches!(
                name,
                "spo:VPLWorkflow" | "https://fusion-yun.github.io/spo/latest/VPLWorkflow"
            )
        })
    };
    let marked = ["@type", "type"]
        .iter()
        .filter_map(|key| node.get(key))
        .any(|value| {
            is_type(value)
                || value
                    .as_list()
                    .is_some_and(|items| items.iter().any(is_type))
                || value
                    .as_array()
                    .and_then(Array::as_str)
                    .is_some_and(|items| {
                        items.iter().any(|name| {
                            matches!(
                                name.as_str(),
                                "spo:VPLWorkflow"
                                    | "https://fusion-yun.github.io/spo/latest/VPLWorkflow"
                            )
                        })
                    })
        })
        || [
            "spo:vpl_profile_version",
            "https://fusion-yun.github.io/spo/latest/vpl_profile_version",
        ]
        .iter()
        .any(|key| node.get(key).is_some());
    if marked {
        Err(STATIC_VPL.into())
    } else if let Some(sources) = node.as_list() {
        sources.iter().try_for_each(reject_static_vpl)
    } else {
        Ok(())
    }
}

pub fn read_source(path: &Path) -> Result<(Source, Node), CaseError> {
    let bytes = std::fs::read(path).map_err(|e| CaseError(format!("{}: {e}", path.display())))?;
    let text = String::from_utf8(bytes.clone())
        .map_err(|_| CaseError(format!("{}: not UTF-8", path.display())))?;
    let is_yaml = matches!(
        path.extension().and_then(|s| s.to_str()),
        Some("yaml") | Some("yml")
    );
    let node = if is_yaml {
        crate::data_ops::read_raw_text(&text)
            .ok_or_else(|| CaseError(format!("{}: invalid YAML/document", path.display())))?
    } else {
        json::parse(&text).map_err(|e| CaseError(format!("{}: {e:?}", path.display())))?
    };
    reject_static_vpl(&node).map_err(CaseError)?;
    let id = node
        .as_map()
        .and_then(|m| get(m, &["id", "@id"]))
        .and_then(Node::as_str)
        .map(str::to_string);
    Ok((
        Source {
            path: path.to_path_buf(),
            id,
            sha256: sha256_hex(&bytes),
            bytes: bytes.len(),
        },
        node,
    ))
}

/// Compose the plan documents, in order of increasing precedence.

#[cfg(feature = "builtin-kernel")]
pub fn resolve_inputs(plan: &Plan, base: &Path) -> Result<ResolvedInputs, CaseError> {
    super::inputs::resolve_inputs(plan, base)
}
#[cfg(feature = "builtin-kernel")]
pub fn resolve_inputs_any(plan: &Plan, bases: &[&Path]) -> Result<ResolvedInputs, CaseError> {
    super::inputs::resolve_inputs_any(plan, bases)
}
#[cfg(feature = "builtin-kernel")]
pub fn run_json(
    text: &str,
    base: Option<&Path>,
    kernel: Option<&Path>,
) -> Result<JsonRun, JsonError> {
    if let Ok(node) = json::parse(text) {
        reject_static_vpl(&node).map_err(|message| JsonError { code: -2, message })?;
    }
    fy_kernel::document::case::run_json(text, base, kernel, &super::services::CliServices)
}
#[cfg(feature = "builtin-kernel")]
pub fn run_steps(
    root: &Node,
    steps: &[Node],
    base: Option<&Path>,
    kernel: Option<&Path>,
) -> Result<StepsRun, JsonError> {
    reject_static_vpl(root).map_err(|message| JsonError { code: -2, message })?;
    fy_kernel::document::case::run_steps(root, steps, base, kernel, &super::services::CliServices)
}
#[cfg(feature = "builtin-kernel")]
pub fn run_steps_resuming(
    root: &Node,
    steps: &[Node],
    base: Option<&Path>,
    kernel: Option<&Path>,
    resume: Option<&Node>,
) -> Result<StepsRun, JsonError> {
    reject_static_vpl(root).map_err(|message| JsonError { code: -2, message })?;
    fy_kernel::document::case::run_steps_resuming(
        root,
        steps,
        base,
        kernel,
        resume,
        &super::services::CliServices,
    )
}
#[cfg(all(feature = "builtin-kernel", test))]
include!("case_tests.rs");

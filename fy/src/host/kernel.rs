//! Execution door wrapper: optional in-process `fyKernel` (`builtin-kernel`) or neutral `ERR_SCOPE`.

use std::path::Path;

pub use sp_doc::door::{Door, KernelError, RawOutcome};

/// CLI loader with the library's backend and record representation.
pub struct Kernel {
    common: sp_doc::door::Kernel,
}

impl std::ops::Deref for Kernel {
    type Target = sp_doc::door::Kernel;

    fn deref(&self) -> &Self::Target {
        &self.common
    }
}

impl Kernel {
    /// Load the optional built-in pure-Rust physics kernel (`builtin-kernel`).
    #[cfg(feature = "builtin-kernel")]
    pub fn load(path: Option<&Path>) -> Result<Self, KernelError> {
        fy_kernel::document::kernel::in_process(path).map(|common| Self { common })
    }

    #[cfg(not(feature = "builtin-kernel"))]
    pub fn load(_path: Option<&Path>) -> Result<Self, KernelError> {
        Err(KernelError {
            code: sp_doc::dispatch::ERR_SCOPE as i64,
            message: "built-in fyKernel is disabled (enable `builtin-kernel` or use external `--plugin` operators)".into(),
        })
    }

    /// Unwrap into the shared document kernel handle.
    pub fn into_shared(self) -> sp_doc::door::Kernel {
        self.common
    }

    /// Whether `fyKernel` is compiled directly into this host binary.
    pub fn is_linked_in() -> bool {
        cfg!(feature = "builtin-kernel")
    }

    /// Historical fingerprint sidecar for externally linked static archives (retired).
    pub fn linked_fingerprint() -> Option<&'static str> {
        None
    }
}

/// Refuse `code/dida_*` document operators with `ERR_SCOPE` when `fy` was built
/// without `builtin-dida` (`diag`).
pub fn check_dida_scope_refusal(code: &str) -> Result<(), KernelError> {
    #[cfg(not(feature = "diag"))]
    if code.starts_with("code/dida_") {
        return Err(KernelError {
            code: sp_doc::dispatch::ERR_SCOPE as i64,
            message: format!(
                "{code}: diagnostic assimilation operator requires fy feature `diag` (ERR_SCOPE)"
            ),
        });
    }
    let _ = code;
    Ok(())
}

#[cfg(all(test, feature = "builtin-kernel"))]
mod tree_door_tests {
    use super::*;
    use crate::document::{Map, Node};

    #[test]
    fn transport_completes_through_the_tree_door_and_refusals_come_back_as_sentences() {
        let k = Kernel::load(None).expect("in-process kernel");
        assert!(k.has_tree_door(), "in-process kernel must provide the tree door");
        let mut s = Map::new();
        for (key, v) in [
            ("power", 12.0),
            ("width", 0.36),
            ("pinch", 0.0),
            ("edge", 3.0),
            ("dpc", 0.0),
            ("n", 41.0),
            ("amin", 2.0),
            ("rmaj", 3.1),
            ("kappa", 1.86),
            ("delta", 0.48),
            ("q95", 3.0),
            ("chi0", 0.4),
        ] {
            s.insert(key, Node::Float(v));
        }
        s.insert("closure", Node::Str("0".into()));
        let mut plan = Map::new();
        plan.insert("settings", Node::Map(s));
        let rec = k
            .run_tree("code/transport", &Node::Map(plan))
            .expect("transport completes");
        assert_eq!(rec.get("entry").and_then(Node::as_str), Some("transport"));
        assert_eq!(
            rec.get("facts/converged/value").and_then(Node::as_f64),
            Some(1.0)
        );
        let te = rec
            .get("fields/core_profiles/profiles_1d/electrons/temperature/data")
            .and_then(Node::as_array)
            .expect("Te is a field");
        assert_eq!(te.len(), 41);
        let e = k
            .run_tree("code/nowhere", &Node::Map(Map::new()))
            .unwrap_err();
        assert_eq!(e.code, -30);
        assert!(e.message.contains("no code"), "{}", e.message);
    }
}

#[cfg(all(test, not(feature = "diag")))]
mod dida_scope_tests {
    use super::*;

    #[test]
    fn cli_core_refuses_dida_code_with_err_scope() {
        let err = check_dida_scope_refusal("code/dida_assimilate").unwrap_err();
        assert_eq!(err.code, sp_doc::dispatch::ERR_SCOPE as i64);
        assert!(err.message.contains("diag"));
        assert!(check_dida_scope_refusal("code/transport").is_ok());
    }
}

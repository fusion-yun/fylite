//! CLI-owned external data and dynamic kernel services.
use crate::node::Node;
use fy_kernel::document::{
    self as shared,
    case::{CaseError, Plan, ResolvedInputs},
    kernel::{Door, Kernel, KernelError, RawOutcome},
};
use std::path::{Path, PathBuf};

#[cfg(feature = "diag")]
pub(crate) fn fyo_error_to_kernel(err: fy_dida::fyo::FyoError) -> KernelError {
    use sp_doc::dispatch::{ERR_BAD_VALUE, ERR_MISSING, ERR_UNKNOWN_CODE};
    let code = match err.kind {
        fy_dida::fyo::FyoErrorKind::UnknownCode => ERR_UNKNOWN_CODE as i64,
        fy_dida::fyo::FyoErrorKind::MissingField => ERR_MISSING as i64,
        fy_dida::fyo::FyoErrorKind::BadValue => ERR_BAD_VALUE as i64,
    };
    KernelError {
        code,
        message: err.message,
    }
}

struct CliDoor {
    inner: Result<Kernel, KernelError>,
}

impl Door for CliDoor {
    fn has_tree_door(&self) -> bool {
        match &self.inner {
            Ok(k) => k.has_tree_door() || cfg!(feature = "diag"),
            Err(_) => cfg!(feature = "diag"),
        }
    }

    fn document_interface(&self, _sha256: &str) -> Option<(u32, String)> {
        self.inner.as_ref().ok()?.document_interface()
    }

    fn run_tree(&self, code: &str, plan: &Node) -> Result<Node, KernelError> {
        crate::kernel::check_dida_scope_refusal(code)?;
        #[cfg(feature = "diag")]
        if matches!(
            code,
            "code/dida_assimilate" | "code/dida_reconstruct" | "code/dida_uq"
        ) {
            return fy_dida::fyo::run_tree_node(code, plan).map_err(fyo_error_to_kernel);
        }
        match &self.inner {
            Ok(k) => k.run_tree(code, plan),
            Err(e) => Err(e.clone()),
        }
    }

    fn run_case(
        &self,
        code: &str,
        numbers: &[(String, f64)],
        texts: &[(String, String)],
        slots: &[(String, Vec<f64>)],
    ) -> Result<RawOutcome, KernelError> {
        crate::kernel::check_dida_scope_refusal(code)?;
        match &self.inner {
            Ok(k) => k.run_case(code, numbers, texts, slots),
            Err(e) => Err(e.clone()),
        }
    }
}

pub struct CliServices;
impl shared::Services for CliServices {
    fn kernel(&self, path: Option<&Path>) -> Result<Kernel, KernelError> {
        let loaded = crate::kernel::Kernel::load(path).map(|kernel| kernel.into_shared());
        if cfg!(feature = "diag") {
            let (resolved_path, abi, sha) = match &loaded {
                Ok(k) => (k.path.clone(), k.abi_version, k.sha256()),
                Err(_) => (PathBuf::from("<in-process-diag>"), None, None),
            };
            return Ok(Kernel::new(
                resolved_path,
                abi,
                sha,
                Box::new(CliDoor { inner: loaded }),
            ));
        }
        loaded
    }
    fn resolve(&self, plan: &Plan, bases: &[&Path]) -> Result<ResolvedInputs, CaseError> {
        super::inputs::resolve_inputs_any(plan, bases)
    }
    fn spdata_identity(&self) -> Option<&'static str> {
        Some(sp_data::IDENTITY)
    }
    fn device(&self, id: &str, facts: Option<&str>) -> Result<serde_json::Value, String> {
        if let Some(roots) = facts {
            crate::data_ops::set_roots(Some(crate::data_ops::parse_roots([roots])));
        }
        let card = crate::data_ops::facts_doc("device", id)
            .ok_or("device unavailable in selected facts")?;
        let original = crate::json::to_string(&card, false);
        let resolved = if let Some(resolution) = crate::data_ops::facts_resolution("device", id) {
            let request = serde_json::json!({"card":{"text":original},"resolution":{"text":crate::json::to_string(&resolution,false)},"form":"document"});
            let request = crate::json::parse(&request.to_string()).map_err(|e| e.to_string())?;
            crate::data_ops::resolve_device(&request)?
                .get("document")
                .cloned()
                .ok_or("device resolution returned no document")?
        } else {
            card
        };
        let document: serde_json::Value =
            serde_json::from_str(&crate::json::to_string(&resolved, false))
                .map_err(|e| e.to_string())?;
        Ok(
            serde_json::json!({"document":document,"card_sha256":crate::checksum::sha256_hex(original.as_bytes())}),
        )
    }
}

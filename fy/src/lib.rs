//! `fy`'s host: the data layer (`sp-doc` + `sp-data`) + generic `spo:Workflow` & tight-coupling
//! engine, with optional built-in `fyKernel` (`builtin-kernel`) and `fyDIDA` (`builtin-dida`) operators.

pub use sp_doc::{checkpoint, checksum, dispatch, door, tree};
#[cfg(feature = "builtin-kernel")]
pub use fy_kernel::document::{fyo_interface, plan_ops};
pub mod node {
    pub use sp_doc::{json, Array, ArrayData, DocError, Map, MergePolicy, Node};
    pub use sp_doc::json::{parse, to_string_null_nonfinite as to_string};
}
pub use node as document;
pub use node as json;
#[forbid(unsafe_code)]
pub mod data_ops;
pub mod embedded_facts;
pub mod host;
pub use host::{banner, case, corpus, kernel};
#[cfg(feature = "builtin-kernel")]
pub use host::{bridge, resume};
pub mod cli;
#[cfg(feature = "builtin-kernel")]
pub mod eq_workflow;
#[cfg(feature = "builtin-kernel")]
pub mod graph_lifecycle;
pub mod l1_config;
pub mod sdk;
pub mod tight_coupling;
#[cfg(feature = "serve")]
#[forbid(unsafe_code)]
pub mod serve;

#[cfg(feature = "builtin-kernel")]
mod pulse_snapshot;

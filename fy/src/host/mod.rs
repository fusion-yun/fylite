//! Host orchestration, data-layer bindings, dynamic/external operator doors, and resume.

pub mod banner;
#[cfg(feature = "builtin-kernel")]
pub mod bridge;
pub mod case;
pub mod corpus;
#[cfg(feature = "builtin-kernel")]
#[forbid(unsafe_code)]
pub(crate) mod inputs;
pub mod kernel;
#[cfg(feature = "builtin-kernel")]
pub mod resume;
#[cfg(feature = "builtin-kernel")]
#[forbid(unsafe_code)]
pub(crate) mod services;

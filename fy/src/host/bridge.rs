//! CLI transport adapter to the library's operation dispatcher.
pub fn dispatch(request: &serde_json::Value) -> Result<serde_json::Value, String> {
    fy_kernel::document::bridge::dispatch(request, &super::services::CliServices)
}

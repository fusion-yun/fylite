//! SpO `PresentationSpecification` / `View` catalog adapter for the workbench HTTP host.

#[cfg(test)]
use crate::cli::workflow::scientific_views_catalog;
use crate::cli::workflow::scientific_views_manifest_json;
#[cfg(test)]
use crate::node::Node;
use std::sync::OnceLock;

static SCIENTIFIC_VIEWS_CACHE: OnceLock<String> = OnceLock::new();

pub(crate) fn scientific_views_json() -> &'static str {
    SCIENTIFIC_VIEWS_CACHE
        .get_or_init(scientific_views_manifest_json)
        .as_str()
}

#[cfg(test)]
pub(crate) fn find_view_by_kind(kind: &str) -> Option<Node> {
    scientific_views_catalog()
        .ok()?
        .into_iter()
        .find(|view| {
            view.get("view_kind")
                .or_else(|| view.get("plot_kind"))
                .and_then(Node::as_str)
                == Some(kind)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scientific_views_asset_exposes_all_spo_views() {
        let items = scientific_views_catalog().expect("valid SpO view catalog");
        assert_eq!(items.len(), 6);
        assert!(find_view_by_kind("eq2d").is_some());
        assert!(find_view_by_kind("mesh3d").is_some());
        assert!(!scientific_views_json().is_empty());
    }
}

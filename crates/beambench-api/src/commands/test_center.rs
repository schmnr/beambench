//! Developer builds only. No transport or controller is opened by the simulator.
use beambench_service::{
    ServiceContext,
    ops::test_center::{self, Catalog, Row, Trace},
};
use std::sync::Arc;

/// List simulator targets, fixtures and availability of a current design.
pub fn virtual_machine_catalog(svc: Arc<ServiceContext>) -> Result<Catalog, String> {
    test_center::catalog(&svc)
}

/// Simulate a target and fixture or the current project.
pub fn virtual_machine_trace(
    svc: Arc<ServiceContext>,
    target_id: String,
    fixture_id: String,
) -> Result<Trace, String> {
    test_center::trace(&svc, &target_id, &fixture_id)
}

/// Run the offline fixture matrix for one to twelve targets.
pub fn virtual_machine_matrix(
    svc: Arc<ServiceContext>,
    target_ids: Vec<String>,
) -> Result<Vec<Row>, String> {
    test_center::matrix(&svc, &target_ids)
}

/// Save a validated simulation-only report at an explicit JSON path.
pub fn save_virtual_machine_report_to(path: String, contents: String) -> Result<(), String> {
    test_center::save_report(std::path::Path::new(&path), &contents)
}

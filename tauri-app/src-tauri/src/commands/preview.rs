use std::sync::Arc;
use std::time::Instant;

use beambench_service::ops::planning::{self, SessionJobOptions};
use beambench_service::{ServiceContext, ServiceError};
use tauri::{Manager, Resource, ResourceId, State, Webview, ipc::Response};

const CHUNK_BYTES: usize = 1024 * 1024;

// One immutable snapshot per request, scoped to the calling webview. Pulling
// one chunk at a time keeps a large path or bitmap out of a single IPC reply.
struct PreviewBytes(Vec<u8>);
impl Resource for PreviewBytes {}

impl PreviewBytes {
    fn chunk(&self, offset: usize) -> Result<Vec<u8>, ServiceError> {
        let bytes = self
            .0
            .get(offset..)
            .filter(|b| !b.is_empty())
            .ok_or_else(|| ServiceError::invalid_input("Invalid preview offset"))?;
        Ok(bytes[..bytes.len().min(CHUNK_BYTES)].to_vec())
    }
}

#[tauri::command]
pub fn read_preview_chunk(
    webview: Webview,
    rid: ResourceId,
    offset: usize,
) -> Result<Response, ServiceError> {
    let preview = webview
        .resources_table()
        .get::<PreviewBytes>(rid)
        .map_err(|_| ServiceError::invalid_input("Preview is no longer available"))?;
    preview.chunk(offset).map(Response::new)
}

#[tauri::command]
pub async fn generate_preview(
    webview: Webview,
    svc: State<'_, Arc<ServiceContext>>,
    job_options: Option<SessionJobOptions>,
) -> Result<Response, ServiceError> {
    let svc = svc.inner().clone();
    let job_options = job_options.unwrap_or_default();
    let started_at = Instant::now();
    let json = tokio::task::spawn_blocking(move || {
        let preview = planning::generate_preview_with_options(&svc, &job_options)?;
        serde_json::to_string(&preview)
            .map_err(|e| ServiceError::internal(format!("Preview encoding failed: {e}")))
    })
    .await
    .map_err(|e| ServiceError::internal(format!("Preview task failed: {e}")))??;
    tracing::info!(target: "perf", operation = "generate_preview", duration_ms = started_at.elapsed().as_millis());
    let size = json.len();
    if size <= CHUNK_BYTES {
        return Ok(Response::new(json));
    }
    let rid = webview
        .resources_table()
        .add(PreviewBytes(json.into_bytes()));
    Ok(Response::new(
        serde_json::json!({"preview_resource": rid, "size": size}).to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_preview_reads_preserve_split_unicode_and_reject_bad_offsets() {
        let mut data = vec![b'x'; CHUNK_BYTES - 1];
        data.extend_from_slice("加工".as_bytes());
        let bytes = PreviewBytes(data);
        let mut restored = bytes.chunk(0).unwrap();
        assert_eq!(restored.len(), CHUNK_BYTES);
        restored.extend(bytes.chunk(restored.len()).unwrap());
        assert_eq!(restored, bytes.0);
        assert!(bytes.chunk(restored.len()).is_err());
        assert!(bytes.chunk(usize::MAX).is_err());
    }
}

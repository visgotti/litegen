use super::*;

/// The request as its generation row records it (PixelGenie L2): enough to
/// audit the job and run it again, with each reference image identified by
/// its SHA-256 and size, never by its bytes. A URL reference keeps its URL.
pub(crate) fn request_record(
    base: &crate::types::BaseGenerationRequest,
    params: Option<serde_json::Value>,
    ctx: &crate::proxy::materializer::MaterializeContext,
) -> serde_json::Value {
    use base64::Engine;
    use sha2::Digest;
    // Every inline reference decoded and hashed: off the async workers (P15).
    let ref_bytes: usize = base
        .reference_images
        .iter()
        .map(|r| match r.kind {
            crate::types::RefImageKind::Base64 => r.value.len(),
            crate::types::RefImageKind::Blob => ctx.blob_parts.get(&r.value).map_or(0, |(bytes, _)| bytes.len()),
            _ => 0,
        })
        .sum();
    let refs: Vec<serde_json::Value> = crate::util::blocking::cpu_heavy(ref_bytes, || base.reference_images.iter().map(|r| {
        let digest = |bytes: &[u8]| serde_json::json!({
            "sha256": hex::encode(sha2::Sha256::digest(bytes)),
            "bytes": bytes.len(),
        });
        let mut entry = match r.kind {
            crate::types::RefImageKind::Url => serde_json::json!({ "url": r.value }),
            crate::types::RefImageKind::Generation => serde_json::json!({ "generation_id": r.value }),
            crate::types::RefImageKind::Upload => serde_json::json!({ "upload_id": r.value }),
            crate::types::RefImageKind::Base64 => {
                let raw = r.value.split_once(";base64,").map(|(_, b)| b).unwrap_or(&r.value);
                match base64::engine::general_purpose::STANDARD.decode(raw.trim()) {
                    Ok(bytes) => digest(&bytes),
                    Err(_) => serde_json::json!({ "undecodable": true }),
                }
            }
            crate::types::RefImageKind::Blob => match ctx.blob_parts.get(&r.value) {
                Some((bytes, _)) => digest(bytes),
                None => serde_json::json!({ "part": r.value }),
            },
        };
        entry["role"] = serde_json::json!(r.role);
        entry["type"] = serde_json::to_value(r.kind).unwrap_or(serde_json::Value::Null);
        entry
    }).collect());
    serde_json::json!({
        "model": base.model,
        "prompt": base.prompt,
        "negative_prompt": base.negative_prompt,
        "seed": base.seed,
        "n": base.n,
        "strict": base.strict,
        "params": params,
        "extra": base.extra,
        "reference_images": refs,
        "metadata": base.metadata,
    })
}

/// A generation that failed before anything was made (E7): what its
/// request-log row says.
pub(crate) struct FailedGeneration<'a> {
    /// `litegen-img`, `litegen-vid` or `litegen-3d`: the row's id prefix.
    pub(crate) id_prefix: &'static str,
    pub(crate) media_type: &'static str,
    pub(crate) schema: &'a crate::capabilities::ModelSchema,
    pub(crate) latency_ms: i64,
    pub(crate) error: &'a crate::proxy::router::ProxyError,
    pub(crate) prompt: &'a str,
    pub(crate) metadata: Option<&'a serde_json::Value>,
    pub(crate) attributed: &'a crate::management::types::Attribution,
}

/// Log a failed generation (E7): a `failed` row at no cost naming the
/// provider that failed (on a model route, the deployment the error names;
/// otherwise the model's own), its attribution, and an error artifact for the
/// logs' drill-down, both with the error's [`logged_message`]. Awaited, so the
/// row exists when the answer does (it counts in `/v1/stats` at once); a
/// write that fails is logged, never the request's error. Not for a job
/// litegen couldn't record: its own row says that. The writes run on a
/// tracked task the request waits for, so a request dropped mid-write (a
/// stop's cut) doesn't lose them, and a stop waits for them.
///
/// [`logged_message`]: crate::proxy::router::ProxyError::logged_message
pub(crate) async fn log_failed_generation(state: &AppState, key_ctx: Option<&KeyContext>, f: FailedGeneration<'_>) {
    let id = format!("{}-{}", f.id_prefix, Uuid::new_v4());
    let org_id = key_ctx.and_then(|c| c.org_id.clone());
    let app_id = key_ctx.and_then(|c| c.app_id.clone());
    // Never a panic's text: the row and its artifact are tenant-readable.
    let error = f.error.logged_message();
    // On a model route, the deployment that failed, as the error names it.
    let provider = f.error.provider().unwrap_or(&f.schema.provider).to_string();
    let (db, model, media_type, latency_ms) = (state.db.clone(), f.schema.id.clone(), f.media_type, f.latency_ms);
    let (metadata, attributed, prompt) = (f.metadata.cloned(), f.attributed.clone(), f.prompt.to_string());
    let request_id = id.clone();
    let written = crate::shutdown::spawn_tracked(async move {
        let logged = db
            .log_request(&id, &model, &provider, "failed", media_type, 0.0, latency_ms, Some(&error), metadata.as_ref(), org_id.as_deref(), app_id.as_deref())
            .await;
        if let Err(e) = logged {
            tracing::warn!(error = %e, request_id = %id, "failed to log a failed generation");
        }
        crate::management::enforce::attribute(&db, &id, &attributed).await;
        let artifact = RequestArtifact {
            request_id: id,
            media_type: media_type.to_string(),
            prompt: Some(prompt),
            negative_prompt: None,
            params_json: None,
            refs_meta_json: None,
            output_kind: "error".to_string(),
            output_value: None,
            output_mime: None,
            output_truncated: false,
            error_message: Some(error),
            created_at: chrono::Utc::now(),
            org_id,
            app_id,
        };
        if let Err(e) = db.insert_request_artifact(&artifact).await {
            tracing::warn!(error = %e, "Failed to store error artifact");
        }
    });
    if let Err(e) = written.await {
        tracing::warn!(error = %e, "a failed generation's log writes did not finish");
    }
    // Its org or app deleted while it ran: its rows go too.
    crate::proxy::tenant_files::forget_a_request_of_a_vanished_tenant(&*state.db, key_ctx, &request_id, None, &[]).await;
}

/// 500 for a submit the vendor accepted but whose row litegen could not write
/// (L2): answering with an id nothing can poll would hand the caller a job it
/// can neither follow nor resume. Marked as having reached the vendor, so a
/// retry with the same `Idempotency-Key` gets this answer back instead of a
/// second billed job.
pub(in crate::api::handlers) fn generation_record_failed_response(id: &str, vendor_job_id: Option<&str>) -> axum::response::Response {
    // The cause (a database error) is in the server log, never the body.
    let mut resp = (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(serde_json::json!({
            "error": {
                "message": format!("the vendor accepted the job, but litegen could not record generation {id}"),
                "type": "internal_error",
                "code": "generation_record_failed",
                "vendor_job_id": vendor_job_id,
            }
        })),
    )
        .into_response();
    resp.extensions_mut().insert(crate::api::middleware::idempotency::VendorAttempted);
    resp
}

#[cfg(test)]
mod request_record_tests {
    use super::*;

    /// P15 (timing; run alone): decoding and hashing a request's inline
    /// references holds no async worker. Today a task queued behind it
    /// waited as long as the digest took.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn digesting_a_large_reference_leaves_the_runtime_free() {
        use base64::Engine;
        use sha2::Digest;
        let raw = vec![7u8; 15 * 1024 * 1024];
        let reference = crate::types::ReferenceImage {
            kind: crate::types::RefImageKind::Base64,
            value: base64::engine::general_purpose::STANDARD.encode(&raw),
            role: Some("reference".into()),
            time_s: None,
        };
        let base = crate::types::BaseGenerationRequest {
            prompt: "p".into(),
            model: "m".into(),
            n: 1,
            negative_prompt: None,
            seed: None,
            reference_images: vec![reference; 4],
            strict: true,
            extra: None,
            metadata: None,
        };
        let ctx = crate::proxy::materializer::MaterializeContext::default();
        let started = std::time::Instant::now();
        let inline = request_record(&base, None, &ctx);
        let alone = started.elapsed();
        assert!(alone >= std::time::Duration::from_millis(200), "too light to show a stall: {alone:?}");
        let (record, stall) = crate::util::blocking::longest_stall_while(async move { request_record(&base, None, &ctx) }).await;
        assert_eq!(record, inline, "the same record, wherever it was made");
        let first = &record["reference_images"][0];
        assert_eq!(first["sha256"], hex::encode(sha2::Sha256::digest(&raw)), "{first}");
        assert_eq!(first["bytes"], raw.len(), "{first}");
        assert!(stall < alone / 4, "the runtime stalled {stall:?} while digesting (the digest alone takes {alone:?})");
    }
}

#[cfg(test)]
mod failed_row_tests {
    use super::*;
    use crate::db::sqlite::SqliteDatabase;
    use crate::db::prelude::*;
    use crate::proxy::router::{ProxyError, VendorError};

    /// The one request-log row `e` leaves when an image of `mock/image-gen`
    /// fails, and its error artifact's text.
    async fn row_for(e: &ProxyError) -> (crate::types::RequestLog, Option<String>) {
        let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let state = crate::api::handlers::tests::tenant_scoping_tests::build_state(db.clone(), crate::config::Mode::SingleTenant, None).await;
        let schema = state.registry.get("mock/image-gen").expect("the mock image model").clone();
        let attributed = crate::management::types::Attribution::default();
        log_failed_generation(&state, None, FailedGeneration {
            id_prefix: "litegen-img",
            media_type: "image",
            schema: &schema,
            latency_ms: 5,
            error: e,
            prompt: "a fox",
            metadata: None,
            attributed: &attributed,
        })
        .await;
        let (rows, _) = db.get_request_logs(1, 10).await.unwrap();
        assert_eq!(rows.len(), 1, "one failed row");
        let artifact = db.get_request_artifact(&rows[0].id).await.unwrap().and_then(|a| a.error_message);
        (rows[0].clone(), artifact)
    }

    /// Handlers review #7 (the SEC-DBERR class): a router's internal error
    /// carries a panic's text (file, line, the panic's message). The request
    /// log and its error artifact are tenant-readable (`/v1/logs`), so they
    /// keep a fixed text, as the response does; the detail is in the log.
    #[tokio::test]
    async fn a_failed_rows_text_names_no_internal_detail() {
        let e = ProxyError::Internal("mask normalisation stopped: task 7 panicked at src/proxy/x.rs:12".into());
        let (row, artifact) = row_for(&e).await;
        assert_eq!(
            (row.error.as_deref(), artifact.as_deref()),
            (Some("internal server error"), Some("internal server error")),
            "the request log keeps the panic's text"
        );
    }

    /// Handlers review #8: a routed request that failed on another
    /// deployment's vendor names that deployment's provider on its row, as
    /// its error does, not the model's own provider.
    #[tokio::test]
    async fn a_failed_row_names_the_deployment_that_failed() {
        let vendor = VendorError { status: Some(502), code: None, message: "upstream".into() };
        let e = ProxyError::VendorFailed { model: "mock/image-gen".into(), provider: "fal".into(), vendor, vendor_job_id: None, retryable: true };
        let (row, _) = row_for(&e).await;
        assert_eq!(row.provider, "fal", "the row names the model's provider, not the deployment that failed");
        let (row, _) = row_for(&ProxyError::Internal("x".into())).await;
        assert_eq!(row.provider, "mock", "an error that names no deployment keeps the model's provider");
    }
}

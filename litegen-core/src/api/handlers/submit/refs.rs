use super::*;

/// What a generation request that names a stored generation as an input
/// hands the operator's `file_access` hooks (SEC-FILEHOOK): the hooks the
/// router installed, if any, and the request's method and URI. Its headers
/// come from the handler's own `HeaderMap`.
pub struct ChainRequest {
    hooks: Option<Arc<crate::hooks::HookSet>>,
    method: axum::http::Method,
    uri: axum::http::Uri,
}

impl<S> axum::extract::FromRequestParts<S> for ChainRequest
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        let chain = ChainRequest {
            hooks: parts.extensions.get::<Arc<crate::hooks::HookSet>>().cloned(),
            method: parts.method.clone(),
            uri: parts.uri.clone(),
        };
        async move { Ok(chain) }
    }
}

/// What a `file_access` hook sees of a stored file: `gen`'s asset at `index`.
pub(in crate::api::handlers) fn file_view(gen: &crate::types::Generation, index: usize, asset: &crate::types::GenerationAsset) -> serde_json::Value {
    let end_user = gen.metadata.as_ref().and_then(|m| m.get("end_user")).and_then(|v| v.as_str());
    serde_json::json!({
        "generation_id": gen.id,
        "index": index,
        "kind": asset.kind,
        "format": asset.format,
        "size_bytes": asset.size_bytes,
        "media_type": gen.media_type,
        "model": gen.model,
        "created_at": gen.created_at,
        "created_by": {
            "key_id": gen.key_id.map(|k| k.to_string()),
            "app_id": gen.app_id,
            "org_id": gen.org_id,
            "end_user": end_user,
        },
    })
}

/// The operator's `file_access` hooks, for a request that names a stored
/// generation as an input (SEC-FILEHOOK): the hooks, if any, and the request
/// as `pre_call` left it.
pub(in crate::api::handlers) struct FileGate<'a> {
    hooks: Option<&'a crate::hooks::HookSet>,
    method: &'a axum::http::Method,
    uri: &'a axum::http::Uri,
    headers: &'a axum::http::HeaderMap,
}

impl<'a> FileGate<'a> {
    pub(in crate::api::handlers) fn of(chain: &'a ChainRequest, headers: &'a axum::http::HeaderMap) -> Self {
        FileGate { hooks: chain.hooks.as_deref(), method: &chain.method, uri: &chain.uri, headers }
    }

    /// May the caller read `asset`, the file of `gen` this request has chosen
    /// to read? Asked once litegen's own checks passed, as the file route
    /// asks; `Err` is the hook's own answer (`refused_by_hook`, `hook_failed`).
    pub(in crate::api::handlers) async fn allows(&self, key_ctx: Option<&KeyContext>, gen: &crate::types::Generation, asset: &crate::types::GenerationAsset) -> Result<(), axum::response::Response> {
        let Some(hooks) = self.hooks else { return Ok(()) };
        let file = file_view(gen, asset.index as usize, asset);
        crate::hooks::file_access(hooks, self.method, self.uri, self.headers, key_ctx, file).await
    }
}

/// Why a request can't use a stored generation it names as an input.
pub(in crate::api::handlers) enum ChainRefusal {
    /// litegen's own refusal, answered in the input's error shape.
    Source(crate::proxy::model3d_source::SourceError),
    /// The operator's `file_access` hook's answer, sent as it is.
    Hook(axum::response::Response),
}

impl From<crate::proxy::model3d_source::SourceError> for ChainRefusal {
    fn from(e: crate::proxy::model3d_source::SourceError) -> Self {
        ChainRefusal::Source(e)
    }
}

/// Build a small summary of reference images for artifact storage.
/// Intentionally omits actual bytes — just role, kind, and a size hint.
pub(in crate::api::handlers) fn build_refs_meta(refs: &[crate::types::ReferenceImage]) -> Option<serde_json::Value> {
    if refs.is_empty() {
        return None;
    }
    let summaries: Vec<serde_json::Value> = refs.iter().map(|r| {
        let source_summary = match r.kind {
            crate::types::RefImageKind::Url => format!("url {}", r.value.chars().take(80).collect::<String>()),
            crate::types::RefImageKind::Base64 => format!("blob {}KB", r.value.len() / 1024),
            crate::types::RefImageKind::Blob => format!("field {}", r.value.chars().take(40).collect::<String>()),
            crate::types::RefImageKind::Generation => format!("generation {}", r.value.chars().take(80).collect::<String>()),
            crate::types::RefImageKind::Upload => format!("upload {}", r.value.chars().take(80).collect::<String>()),
        };
        serde_json::json!({
            "role": r.role,
            "kind": format!("{:?}", r.kind).to_lowercase(),
            "source_summary": source_summary,
        })
    }).collect();
    Some(serde_json::json!(summaries))
}

/// Read every `reference_images` entry that names a stored image generation
/// or an upload back into bytes (3D doc §2 rule 2): a generation after the
/// same access check `GET /v1/generations/{id}` makes, an upload from the
/// caller's own app. The entry becomes an inline `base64` reference, so every
/// vendor form (`url`, `base64`, `multipart`) takes it.
pub(in crate::api::handlers) async fn resolve_generation_refs(
    state: &Arc<AppState>,
    key_ctx: Option<&crate::api::middleware::KeyContext>,
    refs: &[crate::types::ReferenceImage],
    gate: &FileGate<'_>,
) -> Result<Vec<crate::types::ReferenceImage>, ChainRefusal> {
    use crate::proxy::model3d_source::SourceError;
    use base64::Engine;
    let mut out = Vec::with_capacity(refs.len());
    for r in refs {
        if r.kind == crate::types::RefImageKind::Upload {
            let bytes = crate::api::handlers::uploads::read(state, key_ctx, &r.value).await?;
            let Some(content_type) = crate::util::content::image_content_type(&bytes) else {
                return Err(SourceError::FormatUnsupported(format!("upload {} is not a PNG, JPEG, WebP or GIF image", r.value)).into());
            };
            out.push(crate::types::ReferenceImage {
                kind: crate::types::RefImageKind::Base64,
                value: format!("data:{content_type};base64,{}", base64::engine::general_purpose::STANDARD.encode(&bytes)),
                role: r.role.clone(),
                time_s: r.time_s,
            });
            continue;
        }
        if r.kind != crate::types::RefImageKind::Generation {
            out.push(r.clone());
            continue;
        }
        let gen = chainable_generation(state, key_ctx, &r.value)
            .await
            .ok_or_else(|| SourceError::NotFound(format!("generation {} is not one you can read", r.value)))?;
        if gen.media_type != "image" {
            return Err(SourceError::NotFound(format!("generation {} is not an image", gen.id)).into());
        }
        if !gen.status.is_terminal() {
            return Err(SourceError::NotReady(format!("generation {} has not finished yet", gen.id)).into());
        }
        let asset = generation_assets(&gen)
            .into_iter()
            .find(|a| a.kind == "image")
            .ok_or_else(|| SourceError::NotFound(format!("generation {} has no stored image", gen.id)))?;
        gate.allows(key_ctx, &gen, &asset).await.map_err(ChainRefusal::Hook)?;
        let mut stores = vec![state.router.model3d_store.clone()];
        if let Some(app) = gen.app_id.as_deref() {
            if let Some((store, _)) = resolve_app_model3d_store(&state.db, state.secrets_key, &state.router.config.aws, tenant_bucket_of(state), app).await {
                stores.insert(0, store);
            }
        }
        let mut bytes = None;
        for store in &stores {
            if let Some(key) = store.key_of(&asset.url) {
                bytes = store.get(&key).await.ok().flatten();
                break;
            }
        }
        let (bytes, content_type) = bytes
            .ok_or_else(|| SourceError::NotFound(format!("generation {}'s image is no longer stored", gen.id)))?;
        out.push(crate::types::ReferenceImage {
            kind: crate::types::RefImageKind::Base64,
            value: format!("data:{content_type};base64,{}", base64::engine::general_purpose::STANDARD.encode(&bytes)),
            role: r.role.clone(),
            time_s: r.time_s,
        });
    }
    Ok(out)
}

/// The refusal for a reference image that names a generation litegen could not use.
pub(in crate::api::handlers) fn reference_error_response(e: &crate::proxy::model3d_source::SourceError, model: &str) -> axum::response::Response {
    let status = StatusCode::from_u16(e.status()).unwrap_or(StatusCode::UNPROCESSABLE_ENTITY);
    (status, Json(crate::api::middleware::validator::err_body(e.code(), &e.message(), Some("reference_images"), model))).into_response()
}

use super::*;
use crate::api::errors::error;
use crate::types::ImageGenerationState;

/// GET /v1/images/{id} — One image generation as it stands: what its call
/// answers, with `status`, `progress` and `error`.
///
/// For an image that runs on after its request (`Prefer: respond-async`, or a
/// `504 vendor_timeout` that names its `generation_id`): ask until `status` is
/// `completed`, `failed` or `cancelled`. One that was answered at once is read
/// the same way later. docs/async-images.md.
#[utoipa::path(
    get,
    path = "/v1/images/{id}",
    params(("id" = String, Path, description = "Image generation ID (`litegen-img-…`)")),
    responses(
        (status = 200, description = "The generation as it stands", body = ImageGenerationState),
        (status = 403, description = "`no_active_org`: the caller acts in no organization. `forbidden_permission`: somebody else made it, and the caller may read only their own", body = ErrorResponse),
        (status = 404, description = "`generation_not_found`: the caller has none by that id (an API key has its application's alone, unless another one's owner scope is `org`), or it isn't an image", body = ErrorResponse),
    ),
    tag = "Images"
)]
pub async fn get_image_status(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<String>,
) -> axum::response::Response {
    // Who may see it is settled before its row is read, which may be large.
    let owner = match readable_owner(&state, key_ctx.as_ref(), &id).await {
        Ok(owner) => owner,
        Err(resp) => return resp,
    };
    let gen = match state.db.get_generation(&id).await {
        Ok(Some(gen)) => gen.while_it_is_asked_about(),
        Ok(None) => return generation_not_found(),
        Err(e) => return internal_error_response("Failed to get an image generation", &e),
    };
    let elsewhere = match gen.media_type.as_str() {
        "image" => None,
        "video" => Some("/v1/videos/"),
        "model3d" => Some("/v1/models3d/"),
        _ => Some("/v1/generations/"),
    };
    if let Some(route) = elsewhere {
        return error(StatusCode::NOT_FOUND, "generation_not_found", &format!("generation {id} is no image: read it at GET {route}{id}"));
    }
    let (mut data, mut files_kept_until) = (Vec::new(), None);
    if gen.files_deleted_at.is_none() {
        let presenter = presenter_for(&state, key_ctx.as_ref(), &owner).await;
        files_kept_until = presenter.row_kept_until(&gen).await;
        for (at, kept) in generation_assets(&gen).into_iter().enumerate() {
            let (url, expires_at) = presenter.url(Some(at), &kept.url).await;
            data.push(ImageResult {
                url: Some(url),
                expires_at,
                b64_json: None,
                revised_prompt: None,
                view: None,
                yaw_deg: None,
                direction: None,
                content_type: crate::store::image_content_type(&kept.format).to_string(),
                width: kept.width,
                height: kept.height,
                index: kept.index,
            });
        }
    }
    let body = ImageGenerationState {
        status: gen.status,
        data,
        progress: gen.progress.clamp(0, 100) as u8,
        usage: Some(usage_from_row_cost(gen.cost_usd)),
        created: gen.created_at.timestamp(),
        files_kept_until,
        files_deleted_at: gen.files_deleted_at,
        metadata: gen.request_metadata(),
        id: gen.id,
        model: gen.model,
        provider: gen.provider,
        error: gen.error_message,
    };
    (StatusCode::OK, Json(body)).into_response()
}

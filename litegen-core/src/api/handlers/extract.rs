use super::*;

/// Extracts KeyContext from request extensions. None if auth is not configured.
pub struct OptionalKeyContext(pub Option<KeyContext>);

impl<S> axum::extract::FromRequestParts<S> for OptionalKeyContext
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        let ctx = parts.extensions.get::<KeyContext>().cloned();
        async move { Ok(OptionalKeyContext(ctx)) }
    }
}

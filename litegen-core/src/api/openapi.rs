//! OpenAPI aggregator. Drives `/openapi.json` which the first-party SDKs consume.
use utoipa::OpenApi;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "LiteGen API",
        version = env!("CARGO_PKG_VERSION"),
        description = "Universal proxy for AI image, video and 3D model generation.\n\nEvery answer has the header `X-Request-Id`: the one its request came with, if that is 1 to 128 visible ASCII characters, else a new one. The server's log has it on every line about the request."
    ),
    modifiers(&OnTheField, &OpenAllOfMembers, &ServedOnlyFields, &SharedAnswers, &EditsAsGenerations, &UnreadBodies, &ListsInTurn, &NamesInQueries, &WithoutADatabase, &Credentials),
    paths(
        crate::api::handlers::generate_image,
        crate::api::handlers::edit_image,
        crate::api::handlers::segment_image,
        crate::api::handlers::estimate_image_cost,
        crate::api::handlers::generate_video,
        crate::api::handlers::estimate_video_cost,
        crate::api::handlers::get_image_status,
        crate::api::handlers::get_video_status,
        crate::api::handlers::generate_3d,
        crate::api::handlers::estimate_3d_cost,
        crate::api::handlers::get_3d_status,
        crate::api::handlers::convert::convert_model3d,
        crate::api::handlers::convert::list_model3d_convert_formats,
        crate::api::handlers::list_models,
        crate::api::handlers::get_model_schema,
        crate::api::handlers::list_providers,
        crate::api::handlers::health_check,
        crate::api::handlers::liveness,
        crate::api::handlers::get_stats,
        crate::api::handlers::get_logs_filtered,
        crate::api::handlers::get_log,
        crate::api::handlers::create_api_key,
        crate::api::handlers::list_api_keys,
        crate::api::handlers::revoke_api_key,
        crate::api::handlers::get_api_key_handler,
        crate::api::handlers::patch_api_key_handler,
        crate::api::handlers::rotate_api_key,
        crate::api::handlers::test_webhook,
        crate::api::handlers::list_webhook_deliveries,
        crate::api::handlers::get_webhook_delivery,
        crate::api::handlers::redeliver_webhook_delivery,
        crate::api::handlers::clear_cache,
        crate::api::handlers::list_audit,
        crate::api::handlers::get_audit_entry,
        // Readiness probe
        crate::api::handlers::readiness,
        // Generations (DB-backed list / get / cancel) + log artifact
        crate::api::handlers::list_generations,
        crate::api::handlers::get_generation,
        crate::api::handlers::list_generation_assets,
        crate::api::handlers::get_generation_asset,
        crate::api::handlers::get_signed_generation_asset,
        crate::api::handlers::revoke_generation_links,
        // Files from the caller's machine, as inputs
        crate::api::handlers::uploads::create_upload,
        crate::api::handlers::uploads::put_upload,
        crate::api::handlers::delete_generation,
        crate::api::handlers::orgs::revoke_app_links,
        crate::api::handlers::management::admin::revoke_links,
        crate::api::handlers::cancel_generation,
        crate::api::handlers::get_log_artifact,
        // Auth — config + password
        crate::api::handlers::auth_password::auth_config,
        crate::api::handlers::auth_password::signup,
        crate::api::handlers::auth_password::login,
        crate::api::handlers::auth_password::logout,
        crate::api::handlers::auth_key::who_am_i,
        crate::api::handlers::auth_password::me,
        crate::api::handlers::auth_password::csrf_token,
        crate::api::handlers::auth_password::password_reset_request,
        crate::api::handlers::auth_password::password_reset_confirm,
        // Auth — OAuth
        crate::api::handlers::oauth::github_start,
        crate::api::handlers::oauth::google_start,
        crate::api::handlers::oauth::oauth_redirect,
        crate::api::handlers::oauth::connect_provider,
        crate::api::handlers::oauth::disconnect_provider,
        crate::api::handlers::users::accept_invitation_signed_in,
        // Users + invitations
        crate::api::handlers::users::list_users,
        crate::api::handlers::users::invite_user,
        crate::api::handlers::users::get_invitation,
        crate::api::handlers::users::accept_invitation,
        crate::api::handlers::users::patch_user,
        crate::api::handlers::users::delete_user,
        crate::api::handlers::users::transfer_owner,
        crate::api::handlers::users::issue_password_reset,
        // Account
        crate::api::handlers::account::get_account,
        crate::api::handlers::account::patch_account,
        crate::api::handlers::account::list_sessions,
        crate::api::handlers::account::revoke_session,
        // Organizations
        crate::api::handlers::orgs::create_org,
        crate::api::handlers::orgs::list_orgs,
        crate::api::handlers::orgs::get_org,
        crate::api::handlers::orgs::patch_org,
        crate::api::handlers::orgs::delete_org,
        // Organization members
        crate::api::handlers::orgs::list_members,
        crate::api::handlers::orgs::invite_member,
        crate::api::handlers::orgs::patch_member,
        crate::api::handlers::orgs::remove_member,
        crate::api::handlers::orgs::list_invitations,
        crate::api::handlers::orgs::revoke_invitation,
        crate::api::handlers::orgs::transfer_owner,
        // Applications (under orgs + top-level by app id)
        crate::api::handlers::orgs::list_apps,
        crate::api::handlers::orgs::create_app,
        crate::api::handlers::orgs::get_app,
        crate::api::handlers::orgs::patch_app,
        crate::api::handlers::orgs::delete_app,
        // BYO provider credentials
        crate::api::handlers::orgs::list_org_provider_credentials,
        crate::api::handlers::orgs::create_org_provider_credential,
        crate::api::handlers::orgs::delete_org_provider_credential,
        crate::api::handlers::orgs::check_org_provider_credential,
        // BYO app storage
        crate::api::handlers::orgs::get_app_storage,
        crate::api::handlers::orgs::put_app_storage,
        crate::api::handlers::orgs::delete_app_storage,
        // Who may open an app's stored files (docs/storage-access.md)
        crate::api::handlers::orgs::get_app_access,
        crate::api::handlers::orgs::put_app_access,
        // Model allowlists (org pool + per-app access)
        crate::api::handlers::orgs::get_org_allowed_models,
        crate::api::handlers::orgs::put_org_allowed_models,
        crate::api::handlers::orgs::get_app_allowed_models,
        crate::api::handlers::orgs::put_app_allowed_models,
        crate::api::handlers::management::limits::list_limits,
        crate::api::handlers::management::limits::my_limits,
        crate::api::handlers::management::limits::get_key_limits,
        crate::api::handlers::management::limits::put_key_limits,
        crate::api::handlers::management::limits::delete_key_limits,
        crate::api::handlers::management::limits::reset_key_limits,
        crate::api::handlers::management::limits::block_key,
        crate::api::handlers::management::limits::unblock_key,
        crate::api::handlers::management::limits::get_org_limits,
        crate::api::handlers::management::limits::put_org_limits,
        crate::api::handlers::management::limits::delete_org_limits,
        crate::api::handlers::management::limits::reset_org_limits,
        crate::api::handlers::management::limits::get_member_limits,
        crate::api::handlers::management::limits::put_member_limits,
        crate::api::handlers::management::limits::delete_member_limits,
        crate::api::handlers::management::limits::reset_member_limits,
        crate::api::handlers::management::limits::get_app_limits,
        crate::api::handlers::management::limits::put_app_limits,
        crate::api::handlers::management::limits::delete_app_limits,
        crate::api::handlers::management::limits::reset_app_limits,
        crate::api::handlers::management::end_users::list_end_users,
        crate::api::handlers::management::end_users::create_end_user,
        crate::api::handlers::management::end_users::get_end_user,
        crate::api::handlers::management::end_users::update_end_user,
        crate::api::handlers::management::end_users::delete_end_user,
        crate::api::handlers::management::end_users::block_end_user,
        crate::api::handlers::management::end_users::unblock_end_user,
        crate::api::handlers::management::end_users::get_end_user_limits,
        crate::api::handlers::management::end_users::put_end_user_limits,
        crate::api::handlers::management::end_users::delete_end_user_limits,
        crate::api::handlers::management::end_users::reset_end_user_limits,
        crate::api::handlers::management::spend::spend_report,
        crate::api::handlers::management::spend::spend_logs,
        crate::api::handlers::management::admin::test_alert,
        crate::api::handlers::management::admin::list_models,
        crate::api::handlers::management::admin::create_model,
        crate::api::handlers::management::admin::get_model,
        crate::api::handlers::management::admin::replace_model,
        crate::api::handlers::management::admin::patch_model,
        crate::api::handlers::management::admin::delete_model,
        crate::api::handlers::management::admin::list_providers,
        crate::api::handlers::management::admin::get_provider,
        crate::api::handlers::management::admin::put_provider,
        crate::api::handlers::management::admin::import_provider_keys,
        crate::api::handlers::management::admin::check_provider,
        crate::api::handlers::management::admin::patch_provider,
        crate::api::handlers::management::admin::delete_provider,
        crate::api::handlers::management::admin::get_routes,
        crate::api::handlers::management::admin::put_routes,
        crate::api::handlers::management::admin::delete_routes,
        crate::api::handlers::management::admin::get_settings,
        crate::api::handlers::management::admin::put_settings,
        crate::api::handlers::management::org_caps::list_org_caps,
        crate::api::handlers::management::org_caps::get_org_cap,
        crate::api::handlers::management::org_caps::put_org_cap,
        crate::api::handlers::management::org_caps::delete_org_cap,
        crate::api::handlers::management::org_caps::reset_org_cap,
        crate::api::handlers::management::suspension::suspend_org,
        crate::api::handlers::management::suspension::resume_org,
        crate::mcp::oauth::authorize::get_request,
        crate::mcp::oauth::authorize::approve_request,
        crate::mcp::oauth::authorize::deny_request,
        crate::mcp::oauth::grants::list_grants,
        crate::mcp::oauth::grants::revoke_grant,
    ),
    components(schemas(
        // Request / response types (from `types`)
        crate::types::BaseGenerationRequest,
        crate::types::ImageGenerationRequest,
        crate::types::ImageResponseFormat,
        crate::types::ImageGenerationResponse,
        crate::types::ImageGenerationState,
        crate::types::ImageGenerationAccepted,
        crate::types::ImageSegmentationRequest,
        crate::types::ImageSegmentationResponse,
        crate::types::SegmentationPrompt,
        crate::types::SegmentationMask,
        crate::capabilities::SegmentationPromptType,
        crate::capabilities::ParamSpecSegmentationPrompts,
        crate::capabilities::ParamSpecExpand,
        crate::capabilities::ParamSpecLayout,
        crate::capabilities::ParamSpecSourceVideo,
        crate::capabilities::ParamSpecPalette,
        crate::types::PixelSize,
        crate::capabilities::ParamSpecTimeRange,
        crate::capabilities::ExtendOutput,
        crate::types::TimeRange,
        crate::types::VideoSegment,
        crate::types::SegmentOrigin,
        crate::capabilities::LayoutKind,
        crate::types::LayoutItem,
        crate::types::LayoutBox,
        crate::types::Expand,
        crate::types::ImageResult,
        crate::types::VideoGenerationRequest,
        crate::types::VideoGenerationResponse,
        crate::types::Model3dGenerationRequest,
        crate::types::Model3dGenerationResponse,
        crate::types::Model3dAsset,
        crate::types::Model3dAssetKind,
        crate::types::GenerationAsset,
        crate::types::GenerationAssetList,
        // The closed 3D vocabularies. Documentation-only on the request (the
        // fields stay strings so validation owns the error), but named here so
        // both SDKs generate literal types instead of hand-copying them.
        crate::types::Model3dFormat,
        crate::types::Model3dTopology,
        crate::types::Model3dSymmetry,
        crate::types::Model3dSkeleton,
        crate::types::Model3dJointNaming,
        // The canonical presets: a clip's `preset` is a free string (it may be
        // a model's own id), so nothing references this enum — named here so
        // both SDKs carry the vocabulary.
        crate::types::Model3dAnimationPreset,
        crate::types::AnimationRequest,
        crate::types::Region,
        crate::capabilities::MaskConvention,
        crate::capabilities::RegionInput,
        crate::capabilities::PreservesUnmasked,
        crate::capabilities::ModelTask,
        crate::types::ReferenceImage,
        crate::types::RefImageKind,
        crate::types::GenerationStatus,
        crate::types::MediaType,
        crate::types::CostSource,
        crate::types::UsageInfo,
        crate::types::CostEstimate,
        crate::types::ModelInfo,
        crate::types::ModelCapabilities,
        crate::types::ModelPricing,
        crate::types::ProviderCatalogEntry,
        crate::types::CredentialFieldSpec,
        crate::types::ProviderHealth, crate::types::KeyHealth, crate::types::KeyLeftAlone, crate::types::RecentRequests, crate::types::OpenCircuit,
        crate::providers::KeyTrouble,
        crate::types::RequestLog,
        crate::types::ProxyStats,
        crate::types::ModelUsageStat,
        crate::types::ProviderUsageStat,
        crate::types::ErrorResponse,
        crate::types::ErrorDetail,
        crate::types::LivenessResponse,
        crate::types::CacheStatus,
        crate::types::HealthResponse, crate::types::VersionInfo,
        crate::types::ModelListResponse,
        crate::management::types::ApiKeyInfo,
        crate::management::types::ApiKeyListResponse,
        crate::management::types::ApiKeyCreatedResponse,
        crate::types::RevokeKeyResponse,
        crate::types::CacheClearedResponse,
        crate::management::types::ApiKeyDetail,
        crate::types::UpdateApiKeyRequest,
        crate::management::types::RotatedKeyResponse,
        crate::types::WebhookDelivery,
        crate::api::handlers::WebhookTestResult,
        crate::api::handlers::WebhookDeliveryState,
        crate::api::handlers::WebhookDeliveryStatus,
        // Generations + audit + artifacts + readiness
        crate::types::Generation,
        crate::types::CancelledGeneration,
        crate::api::handlers::CancelGenerationBody,
        crate::types::AuditLogEntry,
        crate::types::RequestArtifact,
        crate::types::ReadinessResponse,
        crate::types::ReadinessChecks,
        crate::types::Role,
        // Auth handler schemas
        crate::api::handlers::auth_password::AuthConfigResponse,
        crate::api::handlers::auth_password::McpEndpoints,
        crate::api::handlers::auth_password::PublicUser,
        crate::api::handlers::auth_password::AuthResponse,
        crate::api::handlers::auth_password::SignupResponse,
        crate::api::handlers::auth_password::SignupRequest,
        crate::api::handlers::auth_password::LoginRequest,
        crate::api::handlers::auth_password::CsrfResponse,
        crate::api::handlers::auth_password::MeResponse,
        crate::api::handlers::auth_password::MeUser,
        crate::api::handlers::auth_password::MeOrg,
        crate::api::handlers::auth_password::PasswordResetRequestBody,
        crate::api::handlers::auth_password::PasswordResetConfirmBody,
        // Users handler schemas
        crate::api::handlers::users::PublicUser,
        crate::api::handlers::users::InviteRequest,
        crate::api::handlers::users::InviteResponse,
        crate::api::handlers::users::InvitationView,
        crate::api::handlers::users::AcceptInvitationRequest,
        crate::api::handlers::users::PatchUserRequest,
        crate::api::handlers::users::TransferOwnerRequest,
        crate::api::handlers::users::PasswordResetLink,
        // Account handler schemas
        crate::api::handlers::account::AccountUser,
        crate::api::handlers::account::SessionInfo,
        crate::api::handlers::oauth::ConnectionStart,
        crate::api::handlers::account::PatchAccountRequest,
        // Tenancy domain types
        crate::types::Application,
        crate::types::ProviderCredentialInfo,
        crate::types::AppStorageInfo,
        // Orgs handler schemas (views + request bodies)
        crate::api::handlers::orgs::OrgView,
        crate::types::Suspension,
        crate::api::handlers::management::suspension::SuspendOrgRequest,
        crate::api::handlers::orgs::OrgSummary,
        crate::api::handlers::orgs::MemberView,
        crate::api::handlers::orgs::PendingInvitation,
        crate::api::handlers::orgs::CreateOrgRequest,
        crate::api::handlers::orgs::UpdateOrgRequest,
        crate::api::handlers::orgs::CreateAppRequest,
        crate::api::handlers::orgs::UpdateAppRequest,
        crate::api::handlers::orgs::AddMemberRequest,
        crate::api::handlers::orgs::UpdateMemberRequest,
        crate::api::handlers::orgs::TransferOwnerRequest,
        crate::api::handlers::auth_key::KeyIdentity,
        crate::api::handlers::auth_key::WhereItActs,
        crate::management::types::ApiKeyOwner,
        crate::api::handlers::orgs::CreateProviderCredentialRequest,
        crate::api::handlers::orgs::PutAppStorageRequest,
        // Stored-file access (docs/storage-access.md)
        crate::access::AccessMode,
        crate::access::OwnerScope,
        crate::access::AccessSettings,
        crate::access::AppAccessOverrides,
        crate::access::PutAppAccessRequest,
        crate::access::AppAccessSettings,
        crate::access::LinksRevoked,
        crate::access::SignedLinks,
        // Model allowlists (org pool + per-app access)
        crate::types::OrgAllowedModels,
        crate::types::AppModelAccess,
        crate::types::SetOrgAllowedModelsRequest,
        crate::types::SetAppModelAccessRequest,
        // Capability schema (response of GET /v1/models/{id}).
        // `MediaType` and `ModelPricing` are renamed via `#[schema(as = ...)]` to
        // avoid collisions with the same-named types in `crate::types`.
        crate::capabilities::ModelSchema,
        crate::capabilities::ModelCapabilityFlags,
        crate::capabilities::ModelPricing,
        crate::capabilities::PromptSpec,
        crate::capabilities::ParamSpec,
        crate::capabilities::ParamSpecBool,
        crate::capabilities::ParamSpecInt,
        crate::capabilities::ParamSpecFloat,
        crate::capabilities::ParamSpecString,
        crate::capabilities::ParamSpecStringArray,
        crate::capabilities::ParamSpecAspectRatio,
        crate::capabilities::ParamSpecSeed,
        crate::capabilities::SizeSpec,
        crate::capabilities::SizeSpecFreeform,
        crate::capabilities::SizeSpecEnum,
        crate::capabilities::RefInputSpec,
        crate::capabilities::RefRoleSpec,
        crate::capabilities::RefProviderFormat,
        crate::capabilities::RefProviderFormatMultipart,
        crate::capabilities::MediaType,
        crate::management::types::EntityType,
        crate::management::types::EntityLimits,
        crate::management::types::LimitsInput,
        crate::management::types::EffectiveBudget,
        crate::management::types::LimitsListResponse,
        crate::management::types::KeyAllowance,
        crate::management::types::OrgCapView,
        crate::management::types::OrgCapListResponse,
        crate::management::types::EndUser,
        crate::management::types::EndUserView,
        crate::management::types::CreateEndUserRequest,
        crate::management::types::UpdateEndUserRequest,
        crate::management::types::EndUserListResponse,
        crate::management::types::SpendGroupBy,
        crate::management::types::SpendReportRow,
        crate::management::types::SpendReportResponse,
        crate::management::types::SpendLogEntry,
        crate::management::types::SpendLogsResponse,
        crate::management::types::ModelSource,
        crate::management::types::AdminModelView,
        crate::management::types::AdminModelListResponse,
        crate::management::types::PatchModelStateRequest,
        crate::management::types::ProviderSettings,
        crate::management::types::PutProviderConfigRequest,
        crate::management::types::ImportProviderKeysRequest,
        crate::management::types::ImportProviderKeysResponse,
        crate::management::types::ImportedProviderKey,
        crate::management::types::ProviderKeyImportStatus,
        crate::management::types::PatchProviderConfigRequest,
        crate::management::types::ProviderConfigView,
        crate::management::types::ProviderConfigListResponse,
        crate::management::types::RouteDeployment,
        crate::management::types::RouteSpec,
        crate::management::types::RoutesDocument,
        crate::management::types::GatewaySettings,
        crate::management::types::GatewaySettingsView,
        crate::api::handlers::management::DeletedResponse,
        crate::api::handlers::management::limits::KeyActiveResponse,
        crate::mcp::oauth::authorize::OAuthRequestView,
        crate::mcp::oauth::authorize::OAuthClientView,
        crate::mcp::oauth::authorize::OAuthOrgChoice,
        crate::mcp::oauth::authorize::OAuthAppChoice,
        crate::mcp::oauth::authorize::ApproveOAuthRequest,
        crate::mcp::oauth::authorize::OAuthRedirect,
        crate::mcp::oauth::grants::ConnectedApp,
        crate::mcp::oauth::grants::RevokedGrant,
    )),
    tags(
        (name = "Images", description = "Image generation endpoints"),
        (name = "Videos", description = "Video generation endpoints"),
        (name = "Models3D", description = "3D (mesh) generation endpoints"),
        (name = "Utilities", description = "Standalone tools that call no provider, such as mesh format conversion"),
        (name = "Models", description = "Model discovery"),
        (name = "Providers", description = "Supported provider catalog"),
        (name = "System", description = "Health checks"),
        (name = "Dashboard", description = "Stats, logs, and artifacts"),
        (name = "Generations", description = "DB-backed generation list, status, and cancel"),
        (name = "Admin", description = "API key management, webhooks, and audit log"),
        (name = "Auth", description = "Authentication (password + OAuth)"),
        (name = "Users", description = "User management and invitations"),
        (name = "Account", description = "Current user account and sessions"),
        (name = "Organizations", description = "Organization CRUD, members, and ownership"),
        (name = "Applications", description = "Applications and BYO provider credentials"),
        (name = "Budgets", description = "Budgets, budget windows, model allowlists and rate/parallel limits for keys, orgs, apps and members"),
        (name = "End Users", description = "End users (your callers' customers): tracking, blocking and per-end-user budgets"),
        (name = "Spend", description = "Spend reports and the attributed request log"),
        (name = "Gateway", description = "Gateway admin: runtime models, provider configs, routing and settings"),
        (name = "OAuth", description = "Sign-in for MCP clients: the consent page's requests and the apps a person has connected"),
    )
)]
pub struct ApiDoc;

/// An answer that refuses, for the document: `said`, in the shape every error has.
fn refusal(said: &str) -> utoipa::openapi::RefOr<utoipa::openapi::response::Response> {
    use utoipa::openapi::{content::Content, Ref, RefOr, ResponseBuilder};
    let body = Content::new(Some(Ref::from_schema_name("ErrorResponse")));
    RefOr::T(ResponseBuilder::new().description(said).content("application/json", body).build())
}

/// Puts what an optional field says on the field. utoipa hangs it on the type the field refers to, inside its `oneOf`, where
/// neither the reference page nor the types generated for the SDKs look.
struct OnTheField;

impl utoipa::Modify for OnTheField {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::schema::{ArrayItems, Schema};
        use utoipa::openapi::RefOr;
        fn lift(schema: &mut RefOr<Schema>) {
            match schema {
                RefOr::T(Schema::Object(object)) => object.properties.values_mut().for_each(|field| {
                    if let RefOr::T(Schema::OneOf(one)) = field {
                        let said = one.items.iter_mut().find_map(|item| match item {
                            RefOr::Ref(named) if !named.description.is_empty() => Some(std::mem::take(&mut named.description)),
                            _ => None,
                        });
                        one.description = one.description.take().or(said);
                    }
                    lift(field);
                }),
                RefOr::T(Schema::Array(array)) => {
                    if let ArrayItems::RefOrSchema(items) = &mut array.items {
                        lift(items);
                    }
                }
                RefOr::T(Schema::OneOf(one)) => one.items.iter_mut().for_each(lift),
                RefOr::T(Schema::AllOf(all)) => all.items.iter_mut().for_each(lift),
                RefOr::T(Schema::AnyOf(any)) => any.items.iter_mut().for_each(lift),
                _ => {}
            }
        }
        openapi.components.iter_mut().flat_map(|components| components.schemas.values_mut()).for_each(lift);
    }
}

/// Says how a request shows who sends it, what an operation answers when it doesn't, which operations
/// ([`PUBLIC_OPERATIONS`]) ask no one, and which ([`FOR_PEOPLE`], [`refuses_every_key`]) take no API key.
struct Credentials;

/// `(method, path)`: each operation that answers a signed-in person alone, and tells a key so (403 `session_required`).
/// `tests/api/access_api.rs` holds the list to the router.
const FOR_PEOPLE: [(&str, &str); 14] = [
    ("delete", "/v1/account/connections/{provider}"),
    ("delete", "/v1/account/sessions/{id}"),
    ("get", "/v1/account"),
    ("get", "/v1/account/sessions"),
    ("get", "/v1/auth/csrf"),
    ("get", "/v1/auth/me"),
    ("get", "/v1/oauth/requests/{id}"),
    ("get", "/v1/orgs"),
    ("patch", "/v1/account"),
    ("post", "/v1/account/connections/{provider}"),
    ("post", "/v1/account/invitations/{token}/accept"),
    ("post", "/v1/oauth/requests/{id}/approve"),
    ("post", "/v1/oauth/requests/{id}/deny"),
    ("post", "/v1/orgs"),
];

/// Whether the operations at `path` take the master key or the sign-in of a person, and refuse every API key, whatever its
/// scopes (403 `session_required`): an organization with its people, applications and vendor keys, the accounts, and the apps
/// that somebody has connected. Limits are a key's to manage too. `tests/api/access_api.rs` holds this to the router.
fn refuses_every_key(path: &str) -> bool {
    ["/v1/orgs/", "/v1/apps/", "/v1/users", "/v1/oauth/grants"].iter().any(|group| path.starts_with(group)) && !path.contains("/limits")
}

/// `(method, path)`: each operation that takes no credentials. `tests/api/access_api.rs` holds the list to the router.
const PUBLIC_OPERATIONS: [(&str, &str); 14] = [
    ("get", "/auth/redirect"),
    ("get", "/health/live"),
    ("get", "/health/ready"),
    ("get", "/v1/auth/config"),
    ("get", "/v1/auth/invitations/{token}"),
    ("get", "/v1/auth/oauth/github/start"),
    ("get", "/v1/auth/oauth/google/start"),
    ("get", "/v1/generations/{id}/assets/{index}/signed"),
    ("post", "/v1/auth/invitations/{token}/accept"),
    ("post", "/v1/auth/login"),
    ("post", "/v1/auth/password-reset/confirm"),
    ("post", "/v1/auth/password-reset/request"),
    ("post", "/v1/auth/signup"),
    ("put", "/v1/uploads/{id}"),
];

/// A person whose role isn't enough, as [`refused_around`] and [`refused_to_people`] have it.
const NOT_THAT_ROLE: (&str, &str) =
    ("`forbidden_permission`", "`forbidden_permission`: a person's role that doesn't allow it; the message names what it takes");

/// What somebody who is signed in is refused on an operation that [`refuses_every_key`]: `(the code its 403 has to name, what it says)` of
/// each. `tests/api/access_api.rs` holds this to the router.
fn refused_to_people(method: &str, path: &str) -> Vec<(&'static str, &'static str)> {
    const NOT_A_MEMBER: (&str, &str) = ("`forbidden`", "`forbidden`: the person is no member of the organization");
    if path.starts_with("/v1/users") {
        vec![NOT_THAT_ROLE]
    } else if path.starts_with("/v1/oauth/") {
        vec![]
    } else if method == "get" {
        vec![NOT_A_MEMBER]
    } else {
        vec![NOT_THAT_ROLE, NOT_A_MEMBER]
    }
}

/// What the layers around a handler refuse the caller of an operation that a key may call: `(the code its 403 has to name, what
/// it says)` of each. `tests/api/access_api.rs` holds this to the router.
fn refused_around(method: &str, path: &str) -> Vec<(&'static str, &'static str)> {
    const FOR_ANY_KEY: [&str; 3] = ["/v1/auth/key", "/v1/auth/logout", "/v1/limits/me"];
    const NO_ORG: (&str, &str) = ("`no_active_org`", "`no_active_org`: the caller acts in no organization");
    const NO_SCOPE: (&str, &str) = ("`forbidden_scope`", "`forbidden_scope`: the key lacks the scope that this takes; the message names it");
    if FOR_ANY_KEY.contains(&path) {
        vec![]
    } else if path.starts_with("/v1/admin/") {
        vec![("`forbidden_permission`", "`forbidden`, `forbidden_permission`: this is for whoever runs the gateway: the master key and, in single-tenant mode, an Owner, an Admin or a key with the `admin` scope")]
    } else if path.starts_with("/v1/orgs/") {
        const ANOTHERS: (&str, &str) = ("`forbidden`", "`forbidden`: another organization than the caller's");
        if method == "get" {
            vec![NO_SCOPE, ANOTHERS]
        } else {
            vec![NO_SCOPE, NOT_THAT_ROLE, ANOTHERS]
        }
    } else if path.starts_with("/v1/apps/") {
        vec![NO_SCOPE, ("`forbidden`", "`forbidden`: another organization's application")]
    } else if path.starts_with("/v1/end-users") {
        if method == "get" {
            vec![NO_SCOPE, NO_ORG]
        } else {
            vec![NO_SCOPE, NOT_THAT_ROLE, NO_ORG]
        }
    } else if ["/v1/uploads", "/v1/utils/models3d/convert"].contains(&path) {
        vec![NO_SCOPE, NOT_THAT_ROLE, NO_ORG]
    } else {
        vec![NO_SCOPE]
    }
}

/// `answers` with `says` in the description of `status`: beside the route's own words, unless they name `code` already or
/// name none.
fn told(answers: &mut std::collections::BTreeMap<String, utoipa::openapi::RefOr<utoipa::openapi::response::Response>>, status: &str, code: &str, says: &str) {
    use utoipa::openapi::RefOr;
    match answers.get_mut(status) {
        Some(RefOr::T(own)) if ["Forbidden", "Gateway admin required"].contains(&own.description.as_str()) => own.description = says.to_string(),
        Some(RefOr::T(own)) if !own.description.contains(code) => own.description = format!("{}. {says}", own.description.trim_end_matches('.')),
        Some(_) => {}
        None => {
            answers.insert(status.to_string(), refusal(says));
        }
    }
}

impl utoipa::Modify for Credentials {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::path::{Parameter, ParameterIn};
        use utoipa::openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityRequirement, SecurityScheme};
        let key = HttpBuilder::new()
            .scheme(HttpAuthScheme::Bearer)
            .description(Some("An API key (`sk_live_…`) or the master key: `Authorization: Bearer <key>`."))
            .build();
        let master_key = HttpBuilder::new()
            .scheme(HttpAuthScheme::Bearer)
            .description(Some(
                "The gateway's master key (`LITEGEN__MASTER_KEY`), where no API key will do, whatever its scopes: `Authorization: Bearer <key>`.",
            ))
            .build();
        let session = ApiKeyValue::with_description(
            "litegen_session",
            "A dashboard sign-in. A request that changes something also sends its CSRF token (`GET /v1/auth/csrf`) as `X-CSRF-Token`.",
        );
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme("api_key", SecurityScheme::Http(key));
        components.add_security_scheme("master_key", SecurityScheme::Http(master_key));
        components.add_security_scheme("session", SecurityScheme::ApiKey(ApiKey::Cookie(session)));
        let any_of = |schemes: &[&str]| Some(schemes.iter().map(|scheme| SecurityRequirement::new(*scheme, [] as [&str; 0])).collect::<Vec<_>>());
        openapi.security = any_of(&["api_key", "session"]);
        for (path, item) in &mut openapi.paths.paths {
            let operations =
                [("get", &mut item.get), ("post", &mut item.post), ("put", &mut item.put), ("patch", &mut item.patch), ("delete", &mut item.delete)];
            for (method, operation) in operations {
                let Some(operation) = operation else { continue };
                if PUBLIC_OPERATIONS.contains(&(method, path.as_str())) {
                    operation.security = Some(Vec::new());
                    continue;
                }
                let answers = &mut operation.responses.responses;
                answers.entry("401".into()).or_insert_with(|| refusal("`authentication_error`: the key or the sign-in is missing, wrong, expired or revoked"));
                let (takes, says): (&[&str], _) = match FOR_PEOPLE.contains(&(method, path.as_str())) {
                    true => (&["session"], "`session_required`: an API key asked, and this is for a signed-in person"),
                    false if refuses_every_key(path) => {
                        for (code, says) in refused_to_people(method, path) {
                            told(answers, "403", code, says);
                        }
                        (&["master_key", "session"], "`session_required`: an API key asked, and this takes the master key or the sign-in of a person")
                    }
                    false => {
                        told(answers, "429", "`rate_limit_exceeded`", TOO_MANY.trim_end_matches('.'));
                        for (code, says) in refused_around(method, path) {
                            told(answers, "403", code, says);
                        }
                        let names_one = |field: &Parameter| field.name == "org_id" && field.parameter_in == ParameterIn::Query;
                        if operation.parameters.iter().flatten().any(names_one) {
                            told(answers, "403", "`forbidden`", "`forbidden`: `org_id` names another organization than the caller's");
                        }
                        continue;
                    }
                };
                operation.security = any_of(takes);
                told(answers, "403", "session_required", says);
            }
        }
    }
}

/// D2: the catalog structs deny unknown fields, which utoipa draws as
/// `additionalProperties: false`. Right for a plain struct; but a tagged
/// payload (a `ParamSpec*` beside its `kind`) is drawn as a `$ref` member of
/// an `allOf`, and closed it would refuse its own tag, so no payload could
/// pass a strict validator. Every component used that way stays open here;
/// the server still refuses an unknown key when it reads one.
struct OpenAllOfMembers;

impl utoipa::Modify for OpenAllOfMembers {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::schema::{AdditionalProperties, Schema};
        fn members(v: &serde_json::Value, out: &mut std::collections::BTreeSet<String>) {
            match v {
                serde_json::Value::Object(m) => {
                    for part in m.get("allOf").and_then(serde_json::Value::as_array).into_iter().flatten() {
                        if let Some(r) = part.get("$ref").and_then(serde_json::Value::as_str) {
                            out.insert(r.trim_start_matches("#/components/schemas/").to_string());
                        }
                    }
                    m.values().for_each(|c| members(c, out));
                }
                serde_json::Value::Array(a) => a.iter().for_each(|c| members(c, out)),
                _ => {}
            }
        }
        let mut names = std::collections::BTreeSet::new();
        members(&serde_json::to_value(&*openapi).unwrap_or_default(), &mut names);
        let Some(components) = openapi.components.as_mut() else { return };
        for name in names {
            if let Some(utoipa::openapi::RefOr::T(Schema::Object(o))) = components.schemas.get_mut(&name) {
                if matches!(o.additional_properties.as_deref(), Some(AdditionalProperties::FreeForm(false))) {
                    o.additional_properties = None;
                }
            }
        }
    }
}

/// Fields the server computes and serves but never takes, marked `readOnly`
/// so a generated client leaves them out of what it sends (dashboard-server
/// review #2). Set here because utoipa 5.4 drops `#[schema(read_only)]` on a
/// map field: its map schema hands the attribute down to the key and value
/// schemas instead.
struct ServedOnlyFields;

/// `(schema, field)`: each field [`ServedOnlyFields`] marks.
const SERVED_ONLY_FIELDS: [(&str, &str); 2] = [("ModelSchema", "litegen_params"), ("CapabilityModelPricing", "markup_percent")];

impl utoipa::Modify for ServedOnlyFields {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::schema::Schema;
        use utoipa::openapi::RefOr;
        let Some(components) = openapi.components.as_mut() else { return };
        for (schema, field) in SERVED_ONLY_FIELDS {
            if let Some(RefOr::T(Schema::Object(o))) = components.schemas.get_mut(schema) {
                if let Some(RefOr::T(Schema::Object(p))) = o.properties.get_mut(field) {
                    p.read_only = Some(true);
                }
            }
        }
    }
}

/// What the layers around the generation routes and their vendors answer, the
/// same on each: sign-in, limits, the vendor's refusals. Declared here once, so
/// no route's own list can leave one out.
struct SharedAnswers;

/// The routes that generate, and are billed.
const GENERATES: [&str; 4] = ["/v1/images/generations", "/v1/images/segmentations", "/v1/videos/generations", "/v1/models3d/generations"];
/// The one of them that takes JSON alone: its image travels in it, as base64.
const SEGMENTS: &str = "/v1/images/segmentations";
/// Their quotes.
const QUOTES: [&str; 3] = ["/v1/images/cost", "/v1/videos/cost", "/v1/models3d/cost"];
/// Those of both that read an input the request names. A clip's length is the
/// price of its edit, so that quote reads it.
const READ_INPUTS: [&str; 4] = ["/v1/images/generations", "/v1/videos/generations", "/v1/models3d/generations", "/v1/videos/cost"];

const UNSERVED: &str = "`provider_not_configured`: neither the organization nor the gateway has a key for the model's vendor, or the key lacks what the model needs beside it (its `needs_setting`); the message says which, and where it goes.";
const NO_MODEL: &str = "`model_not_found`: litegen has no model by this id.";
const UNREAD: &str = "`internal_error`: the vendor key that the organization stored can't be opened or read, and litegen doesn't take the gateway's in its place; the message says what to do. Nothing was sent to a vendor.";
const NO_SOURCE: &str = "`source_not_found`: a generation or upload named as an input isn't there, or isn't one you can read.";
const NOT_READY: &str = "`source_not_ready`: a generation named as an input hasn't finished yet.";
const TOO_MANY: &str = "`rate_limit_exceeded`: a requests-per-minute limit (`Retry-After` says when to try again).";
const UNCOUNTED: &str = "`rate_limit_unverifiable`: a limit is counted in Redis, which doesn't answer, and the gateway refuses what it can't count; retry shortly (`Retry-After` is set).";
const RETIRED: &str = "`model_retired`: the model is past its retirement; `replaced_by` names its successor";

/// `(status, what it says, what it says on a quote, which asks for no budget)`.
const SHARED_ANSWERS: [(&str, &str, Option<&str>); 12] = [
    ("400", UNSERVED, Some(UNSERVED)),
    ("402", "`quota_exceeded`: what is left of the key's quota doesn't cover the price. `budget_exceeded`: a budget of the key, its app, its organization, the member or the end user is spent, or what the gateway lets the organization use on the gateway's own vendor keys. Nothing was sent to a vendor.", None),
    ("403", "`model_not_allowed`: the key, app or organization doesn't allow this model, or the gateway doesn't allow it to the organization. `end_user_blocked`: the end user named is blocked. `forbidden_scope`, `forbidden_permission`, `no_active_org`: the key, or the role of the person, may not do this, or they act in no organization.",
        Some("`model_not_allowed`: the key, app or organization doesn't allow this model, or the gateway doesn't allow it to the organization. `forbidden_scope`, `forbidden_permission`, `no_active_org`: the key, or the role of the person, may not do this, or they act in no organization.")),
    ("404", NO_MODEL, Some(NO_MODEL)),
    ("500", UNREAD, Some(UNREAD)),
    ("404", NO_SOURCE, Some(NO_SOURCE)),
    ("409", NOT_READY, Some(NOT_READY)),
    ("410", RETIRED, Some(RETIRED)),
    ("424", "`vendor_rejected`: the vendor refused the account that the request went out on: its key is wrong, it can't pay, or it may not use the model. Only the gateway's operator can mend that, or the organization's admin for a key of its own. Nothing was made, and the `Idempotency-Key` isn't spent.", None),
    ("429", "`rate_limit_exceeded`: a requests-per-minute limit (`Retry-After` says when to try again). `parallel_limit_exceeded`: as many requests as a limit allows are running. `vendor_error`: the vendor takes no more on the account it was called on for now, with `Retry-After` where it said for how long.", Some(TOO_MANY)),
    ("502", "`vendor_error`: the vendor failed (its 5xx, or no answer at all); the body's provider_error holds the vendor's own status, code and message, `vendor_job_id` the job it had taken, and `retryable` says whether the same request may work later (never once the vendor took the job). `provider_error`: on a model route, no deployment's vendor was called, since some were left alone for now (a circuit breaker open, a file that can't be read just now) and the others refused the request or aren't set up; the message names why each did not serve it, and `retryable` is true.", None),
    ("503", UNCOUNTED, Some(UNCOUNTED)),
];

/// Those of [`SHARED_ANSWERS`] that the route at `path` gives.
fn shared_answers(path: &str) -> impl Iterator<Item = (&'static str, &'static str)> {
    let (quote, reads) = (QUOTES.contains(&path), READ_INPUTS.contains(&path));
    SHARED_ANSWERS
        .into_iter()
        .filter(move |(_, said, _)| reads || ![NO_SOURCE, NOT_READY].contains(said))
        .filter_map(move |(status, said, on_a_quote)| Some((status, if quote { on_a_quote? } else { said })))
}

/// A form that carries the JSON of schema `request` in a part of that name, and a file in every other part.
fn form_of(request: utoipa::openapi::RefOr<utoipa::openapi::Schema>) -> utoipa::openapi::Content {
    use utoipa::openapi::schema::{KnownFormat, ObjectBuilder, SchemaFormat, Type};
    let file = ObjectBuilder::new().schema_type(Type::String).format(Some(SchemaFormat::KnownFormat(KnownFormat::Binary)));
    let form = ObjectBuilder::new().property("request", request).required("request").additional_properties(Some(file)).build();
    let as_json = utoipa::openapi::encoding::EncodingBuilder::new().content_type(Some("application/json")).build();
    utoipa::openapi::ContentBuilder::new().schema(Some(utoipa::openapi::Schema::Object(form))).encoding("request", as_json).build()
}

impl utoipa::Modify for SharedAnswers {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::{response::Response, RefOr};
        for path in GENERATES.iter().chain(&QUOTES) {
            let Some(operation) = openapi.paths.paths.get_mut(*path).and_then(|item| item.post.as_mut()) else { continue };
            for (status, said) in shared_answers(path) {
                match operation.responses.responses.get_mut(status) {
                    // The route's own words stay, and what they leave out follows.
                    Some(RefOr::T(Response { description, .. })) => {
                        let missing: Vec<&str> =
                            said.split_inclusive(". ").filter(|s| s.split('`').nth(1).is_some_and(|code| !description.contains(code))).collect();
                        if !missing.is_empty() {
                            *description = format!("{}. {}", description.trim_end_matches('.'), missing.concat().trim_end());
                        }
                    }
                    Some(RefOr::Ref(_)) => {}
                    None => {
                        operation.responses.responses.insert(status.to_string(), refusal(said));
                    }
                }
            }
            // The same request with its files beside it (`reference_images` of type `blob`).
            if let Some(body) = operation.request_body.as_mut().filter(|_| *path != SEGMENTS) {
                if let Some(json) = body.content.get("application/json").and_then(|json| json.schema.clone()) {
                    body.content.entry("multipart/form-data".to_string()).or_insert_with(|| form_of(json));
                }
                body.description.get_or_insert_with(|| {
                    "As JSON, or as `multipart/form-data` with that JSON in a part named `request` and each file in a part a `blob` reference names (docs/uploads.md).".to_string()
                });
            }
        }
    }
}

/// What an edit sent as OpenAI has it takes beside its body, and answers: all that `POST /v1/images/generations` does, whose
/// request it becomes. The document has each once, in the words of that route.
struct EditsAsGenerations;

impl utoipa::Modify for EditsAsGenerations {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let paths = &mut openapi.paths.paths;
        let Some((takes, answers)) =
            paths.get("/v1/images/generations").and_then(|item| item.post.as_ref()).map(|made| (made.parameters.clone(), made.responses.clone()))
        else {
            return;
        };
        if let Some(edit) = paths.get_mut(crate::api::middleware::openai_edit::ROUTE).and_then(|item| item.post.as_mut()) {
            (edit.parameters, edit.responses) = (takes, answers);
        }
    }
}

/// What every route that takes a JSON body answers to one it can't read
/// ([`crate::api::extract::ApiJson`]), documented where the route says nothing
/// of that status itself. The generation routes read their own requests
/// ([`SharedAnswers`]).
struct UnreadBodies;

impl utoipa::Modify for UnreadBodies {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::{Content, Ref, RefOr, ResponseBuilder};
        const TOO_LONG: &str =
            "`param_too_long`: a text is longer than its field may be, or free JSON larger; `param` names it, and the message says how much it may have";
        const REFUSALS: [(&str, &str); 6] = [
            ("400", "The body isn't valid JSON (`malformed_request`), or a string in it holds the character U+0000 (`nul_character`, with `param`)"),
            ("408", "The body took too long to arrive (`body_timeout`)"),
            ("413", "The body is too large (`body_too_large`), or holds too many values (`too_many_values`)"),
            ("415", "The body isn't sent as JSON (`unsupported_media_type`)"),
            ("422", "A field is missing or of the wrong kind (`malformed_request`, with `param`)"),
            ("503", "There is no room for another body just now; retry shortly (`server_at_capacity`, with `Retry-After`)"),
        ];
        let others = openapi.paths.paths.iter_mut().filter(|(path, _)| !GENERATES.contains(&path.as_str()) && !QUOTES.contains(&path.as_str()));
        for (path, item) in others {
            for operation in [&mut item.post, &mut item.put, &mut item.patch, &mut item.delete].into_iter().flatten() {
                if !operation.request_body.as_ref().is_some_and(|body| body.content.contains_key("application/json")) {
                    continue;
                }
                for (status, description) in REFUSALS {
                    let refusal = || {
                        ResponseBuilder::new()
                            .description(description)
                            .content("application/json", Content::new(Some(Ref::from_schema_name("ErrorResponse"))))
                            .build()
                    };
                    operation.responses.responses.entry(status.to_string()).or_insert_with(|| refusal().into());
                }
                // A model's row has its own rules. Elsewhere this follows whatever the route says.
                if let Some(RefOr::T(own)) = operation.responses.responses.get_mut("400").filter(|_| !path.starts_with("/v1/admin/models")) {
                    own.description = format!("{}. {TOO_LONG}", own.description.trim_end_matches('.'));
                }
            }
        }
    }
}

/// What a list answers while as many are made as litegen makes at once
/// ([`turns`](crate::api::middleware::turns)).
struct ListsInTurn;

impl utoipa::Modify for ListsInTurn {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        for path in crate::api::middleware::turns::LISTS {
            let Some(operation) = openapi.paths.paths.get_mut(path).and_then(|item| item.get.as_mut()) else { continue };
            let said = "`server_at_capacity`: litegen is making as many lists as it makes at once, and had no turn for this one within 30 s, or has no room for it beside the ones that nobody has read yet; ask again shortly (`Retry-After` is set)";
            operation.responses.responses.entry("503".into()).or_insert_with(|| refusal(said));
        }
    }
}

/// `(method, path)`: each operation whose address isn't its sender's alone, so that it passes over a name in its query that
/// it doesn't know: the way back from a sign-in (Google adds its `scope`), a link to a file or for one, which goes from hand
/// to hand (a chat program adds `utm_source`), what a balancer asks, and what programs written for OpenAI ask, whose users
/// can't change what they send. Every other refuses one ([`QueryNames`]).
const TAKE_ANY_NAME: [(&str, &str); 10] = [
    ("get", "/auth/redirect"),
    ("get", "/health/live"),
    ("get", "/health/ready"),
    ("get", "/v1/generations/{id}/assets/{index}"),
    ("get", "/v1/generations/{id}/assets/{index}/signed"),
    ("get", "/v1/models"),
    ("get", "/v1/models/{id}"),
    ("post", "/v1/images/edits"),
    ("post", "/v1/images/generations"),
    ("put", "/v1/uploads/{id}"),
];

/// What an operation answers to a name in its query that it doesn't take.
struct NamesInQueries;

impl utoipa::Modify for NamesInQueries {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::RefOr;
        let said = "`unknown_field`: the query has a parameter that this operation doesn't take; the message lists those it does";
        for (path, item) in &mut openapi.paths.paths {
            let operations =
                [("get", &mut item.get), ("post", &mut item.post), ("put", &mut item.put), ("patch", &mut item.patch), ("delete", &mut item.delete)];
            for (method, operation) in operations {
                let Some(operation) = operation.as_mut().filter(|_| !TAKE_ANY_NAME.contains(&(method, path.as_str()))) else { continue };
                match operation.responses.responses.get_mut("400") {
                    Some(RefOr::T(own)) => own.description = format!("{}. {said}", own.description.trim_end_matches('.')),
                    Some(RefOr::Ref(_)) => {}
                    None => {
                        operation.responses.responses.insert("400".into(), refusal(said));
                    }
                }
            }
        }
    }
}

/// What every operation answers while the database can't be used, which each asks for something, if only whose request it
/// has ([`internal`](crate::api::errors::internal)). The probes say it in a report of their own.
struct WithoutADatabase;

impl utoipa::Modify for WithoutADatabase {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::RefOr;
        const READS: &str = "`service_unavailable`: litegen can't use its database just now; ask again after `Retry-After`";
        const CHANGES: &str = "`service_unavailable`: litegen can't use its database just now. Ask again after `Retry-After`; where `x-should-retry` is `false`, look first whether the change was made";
        for (_, item) in openapi.paths.paths.iter_mut().filter(|(path, _)| !path.starts_with("/health")) {
            let of_reads = [&mut item.get, &mut item.put, &mut item.delete].map(|operation| (operation, READS));
            let of_changes = [&mut item.post, &mut item.patch].map(|operation| (operation, CHANGES));
            for (operation, said) in of_reads.into_iter().chain(of_changes) {
                let Some(operation) = operation else { continue };
                match operation.responses.responses.get_mut("503") {
                    Some(RefOr::T(own)) => own.description = format!("{}. {said}", own.description.trim_end_matches('.')),
                    Some(RefOr::Ref(_)) => {}
                    None => {
                        operation.responses.responses.insert("503".into(), refusal(said));
                    }
                }
            }
        }
    }
}

/// A key a request body sent that its published schema documents no property
/// for (E2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnknownField {
    /// Where it sits: `colour`, `reference_images[0].weight`.
    pub path: String,
    /// Sent at the top level: `path` is the key itself.
    pub top_level: bool,
}

/// Where a row of a list names what it leaves out.
pub(crate) const LEFT_OUT: &str = "left_out";

/// A text of a body that is longer than its field may be, or free JSON that is
/// larger ([`free_json`](crate::types::free_json)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TooLong {
    /// Where it sits, as [`UnknownField::path`] does.
    pub path: String,
    /// How much it may have: `256 characters`.
    pub most: String,
}

/// The request schemas whose fields the validator knows (E2).
pub(crate) const REQUEST_SCHEMAS: [&str; 4] = ["ImageGenerationRequest", "VideoGenerationRequest", "Model3dGenerationRequest", "ImageSegmentationRequest"];

/// The published document, built once: what `/openapi.json` serves and the
/// MCP tools are made from. A field is known when its request schema here
/// documents it. utoipa derives these schemas from the request types' own
/// serde attributes (rename, flatten, tag), and the types use no serde
/// `alias` or custom deserializer, so a documented name is exactly a name
/// serde reads.
fn document() -> &'static serde_json::Value {
    static DOC: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    DOC.get_or_init(|| serde_json::to_value(ApiDoc::openapi()).expect("the OpenAPI document serialises"))
}

/// What the document calls `method`. A route that takes GET answers HEAD.
fn listed_as(method: &axum::http::Method) -> String {
    if method == axum::http::Method::HEAD {
        "get".to_string()
    } else {
        method.as_str().to_ascii_lowercase()
    }
}

/// The address of every documented route that takes `method`, as the document writes it: `/v1/generations/{id}`.
pub(crate) fn routes_taking(method: &axum::http::Method) -> impl Iterator<Item = &'static str> {
    let method = listed_as(method);
    let paths = document()["paths"].as_object().into_iter().flatten();
    paths.filter(move |(_, operations)| operations.get(&method).is_some()).map(|(path, _)| path.as_str())
}

/// The top-level property names a request schema documents (E2): one of
/// [`REQUEST_SCHEMAS`]. Panics on any other name.
pub(crate) fn request_fields(schema: &str) -> &'static std::collections::BTreeSet<String> {
    use std::collections::BTreeMap;
    static FIELDS: std::sync::OnceLock<BTreeMap<&'static str, std::collections::BTreeSet<String>>> = std::sync::OnceLock::new();
    let all = FIELDS.get_or_init(|| {
        let doc = document();
        REQUEST_SCHEMAS
            .iter()
            .map(|name| match keys(doc, &doc["components"]["schemas"][*name], None, 0) {
                Keys::Closed(props) => (*name, props.keys().map(|k| k.to_string()).collect()),
                _ => panic!("the published {name} is no object with fixed properties"),
            })
            .collect()
    });
    all.get(schema).unwrap_or_else(|| panic!("{schema} is not one of the request schemas {REQUEST_SCHEMAS:?}"))
}

/// The fields of the schema `name` that are true or false.
pub(crate) fn yes_or_no_fields(name: &str) -> impl Iterator<Item = &'static str> {
    let fields = document()["components"]["schemas"][name]["properties"].as_object().into_iter().flatten();
    fields.filter(|(_, field)| field["type"] == "boolean").map(|(name, _)| name.as_str())
}

/// Whether the field `name` of a request schema takes a text. `None` when it has no such field.
pub(crate) fn takes_text(schema: &str, name: &str) -> Option<bool> {
    fn text(doc: &serde_json::Value, s: &serde_json::Value, depth: u8) -> bool {
        let s = deref(doc, s);
        let parts = ["allOf", "oneOf", "anyOf"].iter().filter_map(|k| s.get(*k).and_then(serde_json::Value::as_array)).flatten();
        depth < MAX_SCHEMA_DEPTH && (type_is(s, "string") || parts.into_iter().any(|part| text(doc, part, depth + 1)))
    }
    let doc = document();
    let Keys::Closed(fields) = keys(doc, &doc["components"]["schemas"][schema], None, 0) else { return None };
    fields.get(name).map(|field| text(doc, field, 0))
}

/// Every key of `body` that the request schema `schema` (one of
/// [`REQUEST_SCHEMAS`]) documents no property for, at any depth, depth first
/// in key order (E2, N6). A key sent as `null` asks for nothing and is not
/// counted, and free-form objects (`extra`, `metadata`) take any key.
pub(crate) fn unknown_fields(schema: &str, body: &serde_json::Value) -> Vec<UnknownField> {
    request_fields(schema); // the same names, and the same panic on a name that is no request
    let doc = document();
    let mut out = Vec::new();
    walk(doc, &doc["components"]["schemas"][schema], body, "", &mut out);
    out
}

/// The names an operation takes in its query, by the published document: each, and whether it is a map's, whose keys are the
/// caller's own (`metadata[project]`).
pub(crate) struct QueryNames(Vec<(&'static str, bool)>);

impl QueryNames {
    /// Those of `method` on `route`, as axum writes the route. `None` where any name is taken ([`TAKE_ANY_NAME`]), and for
    /// what the document doesn't have.
    pub(crate) fn of(method: &axum::http::Method, route: &str) -> Option<Self> {
        let (method, path) = (listed_as(method), route.replace("{*", "{"));
        let operation = document()["paths"][&path].get(&method).filter(|_| !TAKE_ANY_NAME.contains(&(&method, &path)))?;
        let parameters = operation["parameters"].as_array().into_iter().flatten().filter(|parameter| parameter["in"] == "query");
        Some(Self(parameters.filter_map(|parameter| Some((parameter["name"].as_str()?, parameter["style"] == "deepObject"))).collect()))
    }

    /// These, for an address that isn't in the document.
    pub(crate) fn only(names: &[&'static str]) -> Self {
        Self(names.iter().map(|name| (*name, false)).collect())
    }

    /// Whether `name` is one of them. One that begins with `_` is nobody's: programs add such a name so that nothing on the
    /// way answers from its memory.
    pub(crate) fn has(&self, name: &str) -> bool {
        name.starts_with('_') || self.0.iter().any(|(own, map)| if *map { super::extract::key_in(own, name).is_some() } else { *own == name })
    }

    /// All of them, in a sentence.
    pub(crate) fn told(&self) -> String {
        let names: Vec<String> = self.0.iter().map(|(name, map)| if *map { format!("{name}[<key>]") } else { name.to_string() }).collect();
        if names.is_empty() {
            "It takes none".to_string()
        } else {
            format!("It takes: {}", names.join(", "))
        }
    }
}

/// The fields an operation takes in its JSON body, by the published document.
pub(crate) struct BodyFields {
    /// Its address, as the document writes it.
    path: String,
    request: &'static serde_json::Value,
    /// What it may come back in, changed: the operation's own answer, what a
    /// `GET` shows at the same address, and an entry of the list one up. None
    /// for a `POST`: nobody had what it makes.
    views: Vec<&'static serde_json::Value>,
    /// A second name it has for a field of its own, which the document tells in words.
    alias: Option<&'static str>,
}

impl BodyFields {
    /// Those of `method` on `route`, as axum writes the route. `None` when the
    /// document has no JSON body for it, or a model row: the catalog's loader
    /// refuses what one doesn't have itself.
    pub(crate) fn of(method: &axum::http::Method, route: &str) -> Option<Self> {
        let (paths, path) = (&document()["paths"], route.replace("{*", "{"));
        let operation = &paths[&path][method.as_str().to_ascii_lowercase()];
        let request = json_schema(&operation["requestBody"])?;
        let named = request["$ref"].as_str();
        if named == Some("#/components/schemas/ModelSchema") {
            return None;
        }
        let answer = |operation: &'static serde_json::Value| ["200", "201"].iter().find_map(|status| json_schema(&operation["responses"][*status]));
        let list = path.rsplit_once('/').and_then(|(list, _)| answer(&paths[list]["get"]));
        let shown = [answer(operation), answer(&paths[&path]["get"]), list.and_then(entry_of)];
        let views = shown.into_iter().flatten().filter(|_| *method != axum::http::Method::POST).collect();
        // The two transfers of an ownership name the next owner each its own way, and take the other's.
        let alias = match named.and_then(|named| named.rsplit('/').next()) {
            Some("TransferOwnerRequest") => Some("new_owner_user_id"),
            Some("OrgTransferOwnerRequest") => Some("new_owner_id"),
            _ => None,
        };
        Some(Self { path, request, views, alias })
    }

    /// The keys of `body` the request has no field for, at any depth. Those of
    /// an answer that came back whole are no fault: a client may change what it
    /// was given and send all of it. What it changed there is judged by who
    /// knows what is so ([`SentBack`](crate::api::extract::SentBack)).
    pub(crate) fn unknown(&self, body: &serde_json::Value) -> Vec<UnknownField> {
        let not_in = |schema| {
            let mut out = Vec::new();
            walk(document(), schema, body, "", &mut out);
            out
        };
        let mut unknown = not_in(self.request);
        unknown.retain(|field| !(field.top_level && self.alias == Some(field.path.as_str())));
        if !unknown.is_empty() {
            for view in self.views.iter().filter(|view| self.came_back(body, view)) {
                // A body may have tens of thousands of them.
                let not_shown: std::collections::HashSet<String> = not_in(view).into_iter().map(|field| field.path).collect();
                unknown.retain(|field| down_to(&field.path).any(|path| not_shown.contains(path)));
            }
        }
        unknown
    }

    /// What `body` has beside the request's own fields, taken out of it: the
    /// rest of an answer that came back, where nothing is [`unknown`](Self::unknown).
    pub(crate) fn beside(&self, body: &mut serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
        let (Keys::Closed(own), Some(fields)) = (keys(document(), self.request, None, 0), body.as_object_mut()) else { return Default::default() };
        let beside: Vec<String> = fields.keys().filter(|name| !own.contains_key(name.as_str())).cloned().collect();
        beside.into_iter().filter_map(|name| fields.remove_entry(&name)).collect()
    }

    /// Whether `body` has a field that neither the request nor any answer it may come back in does.
    pub(crate) fn has_a_stranger(&self, body: &serde_json::Value) -> bool {
        let shapes: Vec<_> = std::iter::once(&self.request).chain(&self.views).map(|schema| keys(document(), schema, None, 0)).collect();
        let known = |name: &str| name == LEFT_OUT || shapes.iter().any(|shape| if let Keys::Closed(fields) = shape { fields.contains_key(name) } else { true });
        body.as_object().is_some_and(|sent| !sent.keys().all(|name| known(name)))
    }

    /// The route that sets `field` of the same thing, where that has one of its
    /// own, and what it takes: `PUT /v1/keys/{id}/limits`.
    pub(crate) fn set_by(&self, field: &str) -> Option<(String, Self)> {
        let route = format!("{}/{field}", self.path);
        Self::of(&axum::http::Method::PUT, &route).map(|takes| (format!("PUT {route}"), takes))
    }

    /// The first text of `body` that is longer than the document lets it be.
    /// What is stored goes into lists, hundreds of rows at a time.
    pub(crate) fn too_long(&self, body: &serde_json::Value) -> Option<TooLong> {
        too_long(document(), self.request, body, "")
    }

    /// Whether `body` is an answer of `view`'s shape, sent back: it has all
    /// that such an answer always has and the request takes none of. Less than
    /// that is somebody's own request, and `{"name": "ci", "status": "revoked"}`
    /// revokes no key. It has a field of the request's too: a `PUT` of nothing
    /// clears everything, and an app's access is shown with what was set inside
    /// its `overrides`. And it says of nothing that it was left out, as a list's
    /// row does: a `PUT` would clear that.
    fn came_back(&self, body: &serde_json::Value, view: &'static serde_json::Value) -> bool {
        let (Some(sent), own, always) = (body.as_object(), self.names(), self.only_in(view)) else { return false };
        let whole = sent.get(LEFT_OUT).and_then(serde_json::Value::as_array).is_none_or(Vec::is_empty);
        whole && own.iter().any(|name| sent.contains_key(*name)) && !always.is_empty() && always.iter().all(|name| sent.contains_key(*name))
    }

    /// The fields an answer of `view`'s shape always has and the request takes
    /// none of.
    fn only_in(&self, view: &'static serde_json::Value) -> Vec<&'static str> {
        let own = self.names();
        always_in(document(), view, 0).into_iter().filter(|name| !own.contains(name)).collect()
    }

    /// The names of the fields it does take.
    pub(crate) fn names(&self) -> Vec<&str> {
        match keys(document(), self.request, None, 0) {
            Keys::Closed(fields) => fields.into_keys().collect(),
            _ => Vec::new(),
        }
    }
}

/// The fields every object of schema `s` has.
fn always_in<'a>(doc: &'a serde_json::Value, s: &'a serde_json::Value, depth: u8) -> Vec<&'a str> {
    if depth >= MAX_SCHEMA_DEPTH {
        return Vec::new();
    }
    let s = deref(doc, s);
    let listed = |name: &str| s.get(name).and_then(serde_json::Value::as_array).into_iter().flatten();
    listed("required").filter_map(serde_json::Value::as_str).chain(listed("allOf").flat_map(|part| always_in(doc, part, depth + 1))).collect()
}

/// `path`, after everything it is inside of: what isn't shown has nothing in it
/// that is.
fn down_to(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices(['.', '[']).map(|(at, _)| &path[..at]).chain([path])
}

/// The schema of one entry of what a list answers with, a page of it or all.
fn entry_of(list: &'static serde_json::Value) -> Option<&'static serde_json::Value> {
    let list = deref(document(), list);
    let entries = if list["type"] == "array" { list } else { deref(document(), &list["properties"]["data"]) };
    Some(&entries["items"]).filter(|entry| !entry.is_null())
}

/// The schema of the JSON in `body`, a request's or an answer's.
fn json_schema(body: &serde_json::Value) -> Option<&serde_json::Value> {
    Some(&body["content"]["application/json"]["schema"]).filter(|schema| !schema.is_null())
}

/// What a schema allows for an object's keys.
#[derive(Clone)]
enum Keys<'a> {
    /// These properties and no others, each with its schema.
    Closed(std::collections::BTreeMap<&'a str, &'a serde_json::Value>),
    /// Any key: `additionalProperties`, or a schema that says nothing.
    Open,
    /// No object: null, a scalar or an array.
    NotObject,
}

/// Past this many `$ref`, `allOf` or `oneOf` steps a schema counts as open,
/// so a cycle can't loop.
const MAX_SCHEMA_DEPTH: u8 = 32;

fn deref<'a>(doc: &'a serde_json::Value, mut s: &'a serde_json::Value) -> &'a serde_json::Value {
    static NULL: serde_json::Value = serde_json::Value::Null;
    for _ in 0..MAX_SCHEMA_DEPTH {
        match s.get("$ref").and_then(serde_json::Value::as_str).and_then(|r| r.strip_prefix('#')) {
            Some(pointer) => s = doc.pointer(pointer).unwrap_or(&NULL),
            None => break,
        }
    }
    s
}

/// The keys schema `s` allows on an object. `body`, when given, picks the
/// variant of a tagged `oneOf` (`SegmentationPrompt`) by its tag, as serde
/// does; without one, or when no single variant matches, any variant's key
/// counts.
fn keys<'a>(doc: &'a serde_json::Value, s: &'a serde_json::Value, body: Option<&serde_json::Map<String, serde_json::Value>>, depth: u8) -> Keys<'a> {
    use serde_json::Value;
    if depth >= MAX_SCHEMA_DEPTH {
        return Keys::Open;
    }
    let s = deref(doc, s);
    if let Some(parts) = s.get("allOf").and_then(Value::as_array) {
        return union(parts.iter().map(|p| keys(doc, p, body, depth + 1)).collect());
    }
    if let Some(variants) = s.get("oneOf").or_else(|| s.get("anyOf")).and_then(Value::as_array) {
        let views: Vec<Keys> = variants.iter().map(|v| keys(doc, v, body, depth + 1)).collect();
        if let Some(body) = body {
            let tagged: Vec<&Keys> = views
                .iter()
                .filter(|k| matches!(k, Keys::Closed(props) if props.iter().any(|(name, prop)| tag_of(doc, prop).is_some_and(|t| body.get(*name) == Some(t)))))
                .collect();
            if let [only] = tagged.as_slice() {
                return (*only).clone();
            }
        }
        return union(views);
    }
    if s.get("properties").is_some() || type_is(s, "object") {
        if s.get("additionalProperties").is_some_and(|a| a != &Value::Bool(false)) {
            return Keys::Open;
        }
        let props = s.get("properties").and_then(Value::as_object);
        return Keys::Closed(props.map(|p| p.iter().map(|(k, v)| (k.as_str(), v)).collect()).unwrap_or_default());
    }
    // A schema that names no type, items, enum or const takes any value (`extra`).
    if ["type", "items", "enum", "const"].iter().all(|k| s.get(k).is_none()) {
        return Keys::Open;
    }
    Keys::NotObject
}

/// Keys allowed by all of these parts (`allOf`) or any of these variants
/// (`oneOf`): their properties together; open when one of them is.
fn union(views: Vec<Keys<'_>>) -> Keys<'_> {
    let mut out: Option<std::collections::BTreeMap<&str, &serde_json::Value>> = None;
    for view in views {
        match view {
            Keys::Open => return Keys::Open,
            Keys::Closed(props) => out.get_or_insert_with(Default::default).extend(props),
            Keys::NotObject => {}
        }
    }
    out.map_or(Keys::NotObject, Keys::Closed)
}

/// A property that takes exactly one value (a tagged variant's `type`).
fn tag_of<'a>(doc: &'a serde_json::Value, prop: &'a serde_json::Value) -> Option<&'a serde_json::Value> {
    let prop = deref(doc, prop);
    match prop.get("enum").and_then(serde_json::Value::as_array).map(Vec::as_slice) {
        Some([only]) => Some(only),
        _ => prop.get("const"),
    }
}

fn type_is(s: &serde_json::Value, wanted: &str) -> bool {
    match s.get("type") {
        Some(serde_json::Value::String(t)) => t == wanted,
        Some(serde_json::Value::Array(ts)) => ts.iter().any(|t| t == wanted),
        _ => false,
    }
}

/// What schema `s` says under `keyword` (`items`, `maxLength`), itself or
/// through `$ref`, `allOf` and `oneOf`.
fn says<'a>(doc: &'a serde_json::Value, s: &'a serde_json::Value, keyword: &str, depth: u8) -> Option<&'a serde_json::Value> {
    if depth >= MAX_SCHEMA_DEPTH {
        return None;
    }
    let s = deref(doc, s);
    if let Some(said) = s.get(keyword) {
        return Some(said);
    }
    ["allOf", "oneOf", "anyOf"]
        .iter()
        .filter_map(|k| s.get(*k).and_then(serde_json::Value::as_array))
        .flatten()
        .find_map(|part| says(doc, part, keyword, depth + 1))
}

/// The first part of `body`, at `path`, that is longer than `schema` says.
fn too_long(doc: &serde_json::Value, schema: &serde_json::Value, body: &serde_json::Value, path: &str) -> Option<TooLong> {
    use serde_json::Value;
    let most = |schema, keyword| says(doc, schema, keyword, 0).and_then(Value::as_u64);
    // Its bytes bound its characters, and are known without counting.
    let over = |text: &str, most: u64| text.len() as u64 > most && text.chars().count() as u64 > most;
    let found = |path: &str, most: String| Some(TooLong { path: path.to_string(), most });
    if let Some(most) = most(schema, crate::types::free_json::MOST).filter(|most| body.to_string().len() as u64 > *most) {
        return found(path, format!("{} KiB as JSON", most / 1024));
    }
    match body {
        Value::String(text) => most(schema, "maxLength").filter(|most| over(text, *most)).and_then(|most| found(path, format!("{most} characters"))),
        Value::Object(map) => {
            let fields = match keys(doc, schema, Some(map), 0) {
                Keys::Closed(fields) => fields,
                Keys::Open => Default::default(),
                Keys::NotObject => return None,
            };
            let (any_other, any_name) = (says(doc, schema, "additionalProperties", 0), says(doc, schema, "propertyNames", 0));
            let mut names: Vec<&String> = map.keys().collect();
            names.sort();
            names.into_iter().find_map(|name| {
                let at = if path.is_empty() { name.clone() } else { format!("{path}.{name}") };
                if let Some(most) = any_name.and_then(|s| most(s, "maxLength")).filter(|most| over(name, *most)) {
                    return found(&at, format!("{most} characters, its name too"));
                }
                too_long(doc, fields.get(name.as_str()).copied().or(any_other)?, &map[name], &at)
            })
        }
        Value::Array(list) => {
            let item = says(doc, schema, "items", 0)?;
            list.iter().enumerate().find_map(|(i, value)| too_long(doc, item, value, &format!("{path}[{i}]")))
        }
        _ => None,
    }
}

fn walk(doc: &serde_json::Value, schema: &serde_json::Value, body: &serde_json::Value, path: &str, out: &mut Vec<UnknownField>) {
    match body {
        serde_json::Value::Object(map) => {
            let Keys::Closed(props) = keys(doc, schema, Some(map), 0) else { return };
            let mut names: Vec<&String> = map.keys().collect();
            names.sort();
            for name in names {
                let value = &map[name];
                if value.is_null() {
                    continue;
                }
                let at = if path.is_empty() { name.clone() } else { format!("{path}.{name}") };
                match props.get(name.as_str()) {
                    Some(child) => walk(doc, child, value, &at, out),
                    None => out.push(UnknownField { path: at, top_level: path.is_empty() }),
                }
            }
        }
        serde_json::Value::Array(list) => {
            if let Some(item) = says(doc, schema, "items", 0) {
                for (i, value) in list.iter().enumerate() {
                    walk(doc, item, value, &format!("{path}[{i}]"), out);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    //! What the generated document promises the SDK generators. Both SDKs are
    //! regenerated from this output, so a shape that silently changes here
    //! changes every client's types.
    use super::ApiDoc;
    use serde_json::{json, Value};
    use utoipa::OpenApi;

    fn doc() -> Value {
        serde_json::to_value(ApiDoc::openapi()).expect("openapi serialises")
    }

    /// The object carrying `properties[name]` for a schema, looking through the
    /// `allOf` a `#[serde(flatten)]` produces.
    fn property<'a>(schema: &'a Value, name: &str) -> &'a Value {
        if let Some(p) = schema["properties"].get(name) {
            return p;
        }
        schema["allOf"]
            .as_array()
            .and_then(|parts| parts.iter().find_map(|p| p["properties"].get(name)))
            .unwrap_or_else(|| panic!("no property '{name}' in {schema}"))
    }

    fn mentions(v: &Value, needle: &str) -> bool {
        v.to_string().contains(needle)
    }

    /// What somebody sends is kept, and a list brings hundreds of it at once.
    /// So each text of a body says how many characters it may have, and free
    /// JSON how many bytes. The generation routes hold their own requests to
    /// the model (`middleware::validator`), and the catalog's loader a model's row.
    #[test]
    fn every_text_that_a_body_brings_has_a_length() {
        fn endless(doc: &Value, schema: &Value, at: &str, depth: u8, out: &mut Vec<String>) {
            assert!(depth < 20, "{at}");
            let schema = super::deref(doc, schema);
            for part in ["allOf", "oneOf", "anyOf"].iter().filter_map(|k| schema[*k].as_array()).flatten() {
                endless(doc, part, at, depth + 1, out);
            }
            let one_of_a_few = !schema["enum"].is_null() || !schema["format"].is_null();
            let text = super::type_is(schema, "string") && !one_of_a_few && schema["maxLength"].is_null();
            let says_nothing = ["type", "allOf", "oneOf", "anyOf", "enum", "const"].iter().all(|k| schema[*k].is_null());
            if text || (says_nothing && schema["x-max-json-bytes"].is_null()) {
                out.push(at.to_string());
            }
            for (name, field) in schema["properties"].as_object().into_iter().flatten() {
                endless(doc, field, &format!("{at}.{name}"), depth + 1, out);
            }
            for (key, inside) in [("items", "[]"), ("additionalProperties", ".*"), ("propertyNames", ".*'s name")] {
                if schema[key].is_object() {
                    endless(doc, &schema[key], &format!("{at}{inside}"), depth + 1, out);
                }
            }
        }
        let doc = doc();
        let (mut without, mut read) = (Vec::new(), 0);
        for (path, methods) in doc["paths"].as_object().unwrap() {
            for (method, operation) in methods.as_object().unwrap() {
                let own_rules = super::GENERATES.contains(&path.as_str()) || super::QUOTES.contains(&path.as_str());
                let Some(body) = super::json_schema(&operation["requestBody"]).filter(|_| !own_rules) else { continue };
                if body["$ref"] != "#/components/schemas/ModelSchema" {
                    read += 1;
                    endless(&doc, body, &format!("{method} {path} "), 0, &mut without);
                }
            }
        }
        assert!(read > 30, "only {read} bodies");
        assert!(without.is_empty(), "{} texts without an end: {without:#?}", without.len());
    }

    /// What somebody looks up on the reference page, or hovers over in an editor: every field that a generation takes says
    /// what it is, down to the objects inside, and so do the limits of a budget.
    #[test]
    fn every_field_of_a_generation_request_says_what_it_is() {
        fn silent(doc: &Value, schema: &Value, at: &str, depth: u8, out: &mut Vec<String>) {
            assert!(depth < 20, "{at}");
            let schema = super::deref(doc, schema);
            for part in ["allOf", "oneOf"].iter().filter_map(|k| schema[*k].as_array()).flatten() {
                silent(doc, part, at, depth + 1, out);
            }
            if schema["items"].is_object() {
                silent(doc, &schema["items"], at, depth + 1, out);
            }
            for (name, field) in schema["properties"].as_object().into_iter().flatten() {
                let at = format!("{at}.{name}");
                // A variant's `type` is its name.
                if field["description"].as_str().is_none_or(str::is_empty) && field["enum"].as_array().is_none_or(|e| e.len() > 1) {
                    out.push(at.clone());
                }
                silent(doc, field, &at, depth + 1, out);
            }
        }
        let doc = doc();
        let mut out = Vec::new();
        for name in super::REQUEST_SCHEMAS.iter().chain(&["LimitsInput", "CreateApiKeyRequest"]) {
            silent(&doc, &doc["components"]["schemas"][*name], name, 0, &mut out);
        }
        out.sort();
        out.dedup();
        assert!(out.is_empty(), "{} fields say nothing: {out:#?}", out.len());
    }

    /// utoipa hangs what an optional field says on the type it refers to, one level down, where neither the generated
    /// SDK types nor the reference page look: 58 fields had their words and showed none.
    #[test]
    fn what_a_field_says_stands_on_the_field() {
        fn buried(v: &Value, at: &str, out: &mut Vec<String>) {
            match v {
                Value::Object(fields) => {
                    for (name, field) in fields.get("properties").and_then(Value::as_object).into_iter().flatten() {
                        let inside = ["oneOf", "anyOf", "allOf"]
                            .iter()
                            .filter_map(|k| field[*k].as_array())
                            .flatten()
                            .any(|m| m["$ref"].is_string() && m["description"].is_string());
                        if inside {
                            out.push(format!("{at}.{name}"));
                        }
                    }
                    fields.iter().for_each(|(k, v)| buried(v, if k == "properties" || k == "schemas" { at } else { k.as_str() }, out));
                }
                Value::Array(items) => items.iter().for_each(|v| buried(v, at, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        buried(&doc()["components"], "", &mut out);
        assert!(out.is_empty(), "{} fields: {out:?}", out.len());
    }

    /// Utoipa takes the place of a query type from axum's own extractor,
    /// which the handlers don't use. A type that doesn't say
    /// `into_params(parameter_in = Query)` itself would be published as path
    /// parameters.
    #[test]
    fn a_path_parameter_is_one_its_path_names() {
        for (path, methods) in doc()["paths"].as_object().unwrap() {
            for (method, operation) in methods.as_object().unwrap() {
                for parameter in operation["parameters"].as_array().into_iter().flatten() {
                    let name = parameter["name"].as_str().unwrap();
                    assert_eq!(parameter["in"] == "path", path.contains(&format!("{{{name}}}")), "{method} {path}: {parameter}");
                }
            }
        }
    }

    #[test]
    fn the_3d_vocabularies_are_named_enum_schemas() {
        let d = doc();
        let s = &d["components"]["schemas"];
        assert_eq!(s["Model3dFormat"]["enum"], json!(["glb", "gltf", "obj", "stl", "ply", "fbx", "usdz", "usda", "usdc", "3mf", "dae"]),);
        assert_eq!(s["Model3dTopology"]["enum"], json!(["triangle", "quad"]));
        assert_eq!(s["Model3dSymmetry"]["enum"], json!(["off", "auto", "on"]));
        assert_eq!(s["Model3dSkeleton"]["enum"], json!(["humanoid", "quadruped", "hexapod", "octopod", "avian", "serpentine", "aquatic", "other"]),);
        assert_eq!(s["Model3dJointNaming"]["enum"], json!(["vendor", "vrm", "mixamo", "unity", "unreal"]));
    }

    #[test]
    fn the_3d_request_types_its_clips_and_the_catalog_types_their_spec() {
        let d = doc();
        let s = &d["components"]["schemas"];
        let req = &s["Model3dGenerationRequest"];
        assert!(mentions(property(req, "animations"), "#/components/schemas/AnimationRequest"), "{}", property(req, "animations"));
        assert!(mentions(property(req, "fps"), "integer"), "{}", property(req, "fps"));
        for field in ["name", "preset", "prompt", "duration_s", "in_place", "loop"] {
            property(&s["AnimationRequest"], field);
        }
        // E11c: a clip may leave its name out; litegen names it.
        let required = s["AnimationRequest"]["required"].as_array().cloned().unwrap_or_default();
        assert!(!required.contains(&json!("name")), "{required:?}");
        let name = property(&s["AnimationRequest"], "name");
        assert!(mentions(name, "Leave it out"), "{name}");
        assert_eq!(
            s["Model3dAnimationPreset"]["enum"],
            json!(["idle", "walk", "run", "jump", "fall", "attack_melee", "attack_ranged", "cast", "hurt", "death", "crouch", "climb", "turn"]),
        );
        for field in ["max_items", "presets", "text_to_motion", "in_place"] {
            property(&s["ParamSpecAnimationList"], field);
        }
        assert_eq!(s["InPlaceMode"]["enum"], json!(["litegen", "native"]));
        assert!(mentions(&s["ParamSpec"], "animation_list"), "the union names the new kind");
    }

    /// `SourceRef.format` is one vocabulary for meshes and clips. It was the
    /// mesh one alone, so a typed client could not say `mp4` of a
    /// `source_video`.
    #[test]
    fn a_sources_format_covers_every_mesh_and_every_clip_a_model_takes() {
        let d = doc();
        let s = &d["components"]["schemas"];
        let listed: Vec<&str> = s["SourceFormat"]["enum"].as_array().expect("an enum").iter().filter_map(|f| f.as_str()).collect();
        for format in crate::types::Model3dFormat::ALL {
            assert!(listed.contains(&format.as_str()), "{}", format.as_str());
        }
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        let mut clips = 0;
        for model in catalog.all() {
            let Some(crate::capabilities::ParamSpec::SourceVideo(clip)) = model.params.get("source_video") else { continue };
            clips += 1;
            for format in &clip.formats {
                assert!(listed.contains(&format.as_str()), "{} takes {format}", model.id);
            }
        }
        assert!(clips > 3, "only {clips} models take a clip");
        for schema in ["SourceRef", "UploadReference"] {
            assert!(mentions(property(&s[schema], "format"), "#/components/schemas/SourceFormat"), "{schema}");
        }
    }

    #[test]
    fn an_image_edit_documents_its_region_and_the_catalog_its_conventions() {
        let d = doc();
        let s = &d["components"]["schemas"];
        let req = &s["ImageGenerationRequest"];
        assert!(mentions(property(req, "region"), "#/components/schemas/Region"), "{}", property(req, "region"));
        assert!(mentions(property(req, "mask_grow_px"), "integer"), "{}", property(req, "mask_grow_px"));
        for f in ["x", "y", "w", "h"] {
            property(&s["Region"], f);
        }
        assert_eq!(s["MaskConvention"]["enum"], json!(["white_edits", "black_edits", "transparent_edits"]));
        assert_eq!(s["RegionInput"]["enum"], json!(["box", "mask"]));
        assert_eq!(s["PreservesUnmasked"]["enum"], json!(["exact", "similar", "unspecified"]));
        for f in ["supports_region_edit", "region_input", "preserves_unmasked", "mask_convention"] {
            property(&s["ModelCapabilities"], f);
        }
        assert!(mentions(&s["ParamSpec"], "\"region\""), "the union names the region kind");
    }

    #[test]
    fn pixel_art_documents_the_palette_directions_and_catalog_fields() {
        let d = doc();
        let s = &d["components"]["schemas"];
        let req = &s["ImageGenerationRequest"];
        assert!(mentions(property(req, "palette"), "string"));
        assert!(mentions(property(req, "directions"), "integer"));
        assert!(mentions(property(&s["ImageResult"], "direction"), "string"));
        for f in ["native_pixel_art", "pixel_size", "supports_palette", "supports_forced_palette", "directions"] {
            property(&s["ModelCapabilities"], f);
        }
        for f in ["min", "max"] {
            property(&s["PixelSize"], f);
        }
        for f in ["forced", "max_colors"] {
            property(&s["ParamSpecPalette"], f);
        }
        assert!(mentions(property(&s["ModelCapabilityFlags"], "native_pixel_art"), "boolean"));
    }

    #[test]
    fn video_operations_document_their_source_window_and_segments() {
        let d = doc();
        let s = &d["components"]["schemas"];
        let req = &s["VideoGenerationRequest"];
        assert!(mentions(property(req, "source_video"), "#/components/schemas/SourceRef"));
        assert!(mentions(property(req, "time_range"), "#/components/schemas/TimeRange"));
        for f in ["direction", "replace"] {
            property(req, f);
        }
        assert!(mentions(property(&s["VideoGenerationResponse"], "segments"), "#/components/schemas/VideoSegment"));
        for f in ["start_s", "end_s", "origin"] {
            property(&s["VideoSegment"], f);
        }
        assert_eq!(s["SegmentOrigin"]["enum"], json!(["source", "generated"]));
        assert_eq!(s["ExtendOutput"]["enum"], json!(["full", "added"]));
        for f in ["supports_source_video", "extend_output", "supports_time_range"] {
            property(&s["ModelCapabilities"], f);
        }
        for f in ["formats", "max_duration_s", "max_bytes", "own_generations_only", "extend_output"] {
            property(&s["ParamSpecSourceVideo"], f);
        }
        for f in ["min_window_s", "max_window_s", "whole_seconds"] {
            property(&s["ParamSpecTimeRange"], f);
        }
    }

    #[test]
    fn preservation_documents_its_two_fields_and_the_catalog_flag() {
        let d = doc();
        let s = &d["components"]["schemas"];
        let req = &s["ImageGenerationRequest"];
        assert!(mentions(property(req, "preserve_unmasked"), "boolean"));
        assert!(mentions(property(req, "feather_px"), "integer"));
        assert!(mentions(property(&s["ModelCapabilities"], "supports_preserve_unmasked"), "boolean"));
    }

    #[test]
    fn layout_and_mask_prompt_document_their_boxes_and_the_catalog_flags() {
        let d = doc();
        let s = &d["components"]["schemas"];
        let req = &s["ImageGenerationRequest"];
        assert!(mentions(property(req, "layout"), "#/components/schemas/LayoutItem"));
        assert!(mentions(property(req, "mask_prompt"), "string"));
        for f in ["box", "kind", "prompt", "text"] {
            property(&s["LayoutItem"], f);
        }
        for f in ["x", "y", "w", "h"] {
            assert!(mentions(property(&s["LayoutBox"], f), "number"), "{f}");
        }
        assert_eq!(s["LayoutKind"]["enum"], json!(["object", "text"]));
        for f in ["supports_layout", "layout_kinds", "supports_mask_prompt"] {
            property(&s["ModelCapabilities"], f);
        }
        for f in ["kinds", "max_items", "single_word_text"] {
            property(&s["ParamSpecLayout"], f);
        }
    }

    #[test]
    fn expand_documents_its_sides_the_delivered_size_and_the_catalog_spec() {
        let d = doc();
        let s = &d["components"]["schemas"];
        assert!(mentions(property(&s["ImageGenerationRequest"], "expand"), "#/components/schemas/Expand"));
        for f in ["left", "top", "right", "bottom"] {
            assert!(mentions(property(&s["Expand"], f), "integer"), "{f}");
        }
        for f in ["width", "height"] {
            assert!(mentions(property(&s["ImageResult"], f), "integer"), "{f}");
        }
        assert!(mentions(property(&s["ModelCapabilities"], "supports_expand"), "boolean"));
        for f in ["centered_only", "max_px"] {
            property(&s["ParamSpecExpand"], f);
        }
        // round 3: a row that grows a canvas and nothing else requires its expand.
        let required = property(&s["ParamSpecExpand"], "required");
        assert!(mentions(required, "boolean") && mentions(required, "param_required"), "{required}");
        assert!(!required_of(&s["ParamSpecExpand"]).contains(&json!("required")), "the flag itself is optional");
        assert!(mentions(&s["ParamSpec"], "\"expand\""), "the union names the new kind");
    }

    /// A generated client names a type after each operation, and two of one
    /// name don't compile.
    #[test]
    fn every_operation_has_a_name_of_its_own() {
        let mut named = std::collections::BTreeMap::<String, Vec<String>>::new();
        for (path, item) in doc()["paths"].as_object().unwrap() {
            for (method, operation) in item.as_object().unwrap() {
                let name = operation["operationId"].as_str().unwrap_or_else(|| panic!("{method} {path} has no name"));
                named.entry(name.to_string()).or_default().push(format!("{method} {path}"));
            }
        }
        let shared: Vec<_> = named.into_iter().filter(|(_, routes)| routes.len() > 1).collect();
        assert!(shared.is_empty(), "{shared:#?}");
    }

    /// The document publishes what a route takes or answers and
    /// nothing else. Fourteen of litegen's own types, its key and session rows
    /// among them, were types in both SDKs that no route used.
    #[test]
    fn every_published_schema_is_one_a_route_uses() {
        fn named(v: &Value, out: &mut std::collections::BTreeSet<String>) {
            match v {
                Value::Object(fields) => fields.iter().for_each(|(k, v)| match v.as_str().filter(|_| k == "$ref") {
                    Some(reference) => out.extend(reference.strip_prefix("#/components/schemas/").map(str::to_string)),
                    None => named(v, out),
                }),
                Value::Array(items) => items.iter().for_each(|v| named(v, out)),
                _ => {}
            }
        }
        // Published by name, though no route's schema refers to it: a field the Python generator can only read as plain JSON
        // (`ParamSpec`, `RefProviderFormat`), the words a clip's free `preset` knows, and the rows of two listings, which utoipa
        // writes out in place.
        const BY_NAME: [&str; 5] = ["AuditLogEntry", "Model3dAnimationPreset", "ParamSpec", "RefProviderFormat", "WebhookDelivery"];
        let doc = doc();
        let schemas = doc["components"]["schemas"].as_object().unwrap();
        let mut used: std::collections::BTreeSet<String> = BY_NAME.into_iter().map(str::to_string).collect();
        named(&doc["paths"], &mut used);
        let mut look_in: Vec<String> = used.iter().cloned().collect();
        while let Some(name) = look_in.pop() {
            let mut within = std::collections::BTreeSet::new();
            named(schemas.get(&name).unwrap_or_else(|| panic!("{name} is named and not published")), &mut within);
            look_in.extend(within.into_iter().filter(|name| used.insert(name.clone())));
        }
        let unused: Vec<&String> = schemas.keys().filter(|name| !used.contains(*name)).collect();
        assert!(unused.is_empty(), "{unused:?}");
    }

    #[test]
    fn the_listing_says_how_large_a_request_may_be() {
        // N2: the body limit a client sizes inline uploads from.
        let d = doc();
        let p = property(&d["components"]["schemas"]["ModelCapabilities"], "max_request_bytes");
        assert!(mentions(p, "integer") && mentions(p, "body_too_large"), "{p}");
    }

    /// Every listed model carries the limit (`project_model_info`), so the
    /// schema lists it as required and generated clients type it as always
    /// there, not as optional.
    #[test]
    fn the_listing_types_the_request_limit_as_always_sent() {
        let d = doc();
        let required = d["components"]["schemas"]["ModelCapabilities"]["required"].as_array().cloned().unwrap_or_default();
        assert!(required.contains(&json!("max_request_bytes")), "{required:?}");
    }

    #[test]
    fn the_catalog_says_when_text_to_video_needs_its_prompt() {
        // N3: a row's prompt can be optional for image-to-video yet needed
        // for text-to-video; the flag says so, and what refusing looks like.
        let d = doc();
        let flag = property(&d["components"]["schemas"]["PromptSpec"], "required_for_text_to_video");
        assert!(mentions(flag, "boolean") && mentions(flag, "prompt_required"), "{flag}");
    }

    #[test]
    fn the_served_schema_documents_the_fields_litegen_applies() {
        // E11a: `GET /v1/models/{id}` serves them; the catalog never sets them.
        let d = doc();
        let s = &d["components"]["schemas"];
        let lp = property(&s["ModelSchema"], "litegen_params");
        assert!(mentions(lp, "object"), "{lp}");
        for name in ["ground", "height_m", "mask_grow_px", "feather_px"] {
            assert!(mentions(lp, name), "the description names {name}: {lp}");
        }
        let required = s["ModelSchema"]["required"].as_array().cloned().unwrap_or_default();
        assert!(!required.contains(&json!("litegen_params")), "{required:?}");
    }

    /// Dashboard-server review #2 (orchestrator's ruling): the server computes
    /// `litegen_params` and serves it; it is never taken. The schema says so,
    /// so a generator leaves it out of what a client sends to the admin API.
    /// So it does of the gateway's markup.
    #[test]
    fn what_the_server_computes_of_a_model_is_read_only() {
        let d = doc();
        for (schema, field) in super::SERVED_ONLY_FIELDS {
            let served = property(&d["components"]["schemas"][schema], field);
            assert_eq!(served["readOnly"], json!(true), "{schema}.{field}: {served}");
        }
    }

    /// Registry review #12: a `/health` entry's `modality` is one of three
    /// words, typed as such for the SDKs, not a free string.
    #[test]
    fn a_health_entry_names_its_modality_from_a_closed_set() {
        let d = doc();
        let s = &d["components"]["schemas"];
        let m = property(&s["ProviderHealth"], "modality");
        let named = m["$ref"].as_str().or_else(|| m["allOf"][0]["$ref"].as_str());
        let target = named.map_or(m, |r| &s[r.trim_start_matches("#/components/schemas/")]);
        assert_eq!(target["enum"], json!(["image", "video", "model3d"]), "{m}");
        let required = s["ProviderHealth"]["required"].as_array().cloned().unwrap_or_default();
        assert!(required.contains(&json!("modality")), "{required:?}");
    }

    #[test]
    fn placement_is_three_request_fields_and_a_listed_capability() {
        let d = doc();
        let s = &d["components"]["schemas"];
        let req = &s["Model3dGenerationRequest"];
        for f in ["ground", "center"] {
            assert!(mentions(property(req, f), "boolean"), "{f}: {}", property(req, f));
        }
        assert!(mentions(property(req, "height_m"), "number"));
        assert!(mentions(property(&s["ModelCapabilities"], "supports_placement"), "boolean"));
    }

    #[test]
    fn packages_are_a_request_field_an_asset_kind_and_a_named_refusal() {
        let d = doc();
        let s = &d["components"]["schemas"];
        let req = &s["Model3dGenerationRequest"];
        assert!(mentions(property(req, "output_packages"), "boolean"), "{}", property(req, "output_packages"));
        assert!(mentions(&s["Model3dAssetKind"], "\"package\""), "{}", s["Model3dAssetKind"]);
        let refusals = d["paths"]["/v1/models3d/generations"]["post"]["responses"]["400"]["description"].as_str().unwrap_or("");
        assert!(refusals.contains("option_needs_keeping"), "{refusals}");
    }

    #[test]
    fn texture_remesh_and_segment_document_their_params_and_the_parts() {
        let d = doc();
        let s = &d["components"]["schemas"];
        let req = &s["Model3dGenerationRequest"];
        assert!(mentions(property(req, "texture_resolution"), "integer"), "{}", property(req, "texture_resolution"));
        assert!(mentions(property(req, "keep_uvs"), "boolean"), "{}", property(req, "keep_uvs"));
        assert!(mentions(property(&s["SceneManifest"], "parts"), "#/components/schemas/ScenePart"), "{}", property(&s["SceneManifest"], "parts"));
        for f in ["name", "node", "triangle_count", "bounds"] {
            property(&s["ScenePart"], f);
        }
        assert_eq!(s["ScenePart"]["required"], json!(["name", "node", "triangle_count"]));
        assert!(mentions(property(&s["ModelCapabilities"], "texture_resolutions"), "integer"));
        assert!(mentions(property(&s["ModelCapabilities"], "supports_keep_uvs"), "boolean"));
    }

    #[test]
    fn background_removal_is_a_catalog_flag_and_a_listed_capability() {
        let d = doc();
        let s = &d["components"]["schemas"];
        assert!(mentions(property(&s["ModelCapabilityFlags"], "background_removal"), "boolean"));
        assert!(mentions(property(&s["ModelCapabilities"], "supports_background_removal"), "boolean"));
    }

    #[test]
    fn segmentation_documents_its_prompts_its_masks_and_the_catalog_fields() {
        let d = doc();
        let op = &d["paths"]["/v1/images/segmentations"]["post"];
        assert!(mentions(&op["requestBody"], "#/components/schemas/ImageSegmentationRequest"), "{op}");
        assert!(mentions(&op["responses"]["200"], "#/components/schemas/ImageSegmentationResponse"), "{op}");
        for code in ["prompt_out_of_bounds", "image_unreadable", "model_task_mismatch", "param_conflict"] {
            assert!(mentions(&op["responses"]["400"], code), "{code}");
        }
        let s = &d["components"]["schemas"];
        assert_eq!(s["ImageSegmentationRequest"]["required"], json!(["model", "image", "prompts"]));
        assert!(mentions(property(&s["ImageSegmentationRequest"], "prompts"), "#/components/schemas/SegmentationPrompt"));
        for kind in ["\"point\"", "\"box\"", "\"text\"", "label"] {
            assert!(mentions(&s["SegmentationPrompt"], kind), "{kind}: {}", s["SegmentationPrompt"]);
        }
        for f in ["png_base64", "score", "box"] {
            property(&s["SegmentationMask"], f);
        }
        // Always present; a score is null when the vendor gives none.
        assert_eq!(s["SegmentationMask"]["required"], json!(["png_base64", "score", "box"]));
        assert!(mentions(property(&s["ImageSegmentationResponse"], "masks"), "#/components/schemas/SegmentationMask"));
        assert_eq!(s["SegmentationPromptType"]["enum"], json!(["point", "box", "text"]));
        for f in ["supports_segmentation", "segmentation_prompts"] {
            property(&s["ModelCapabilities"], f);
        }
        for f in ["types", "max_items", "max_masks"] {
            property(&s["ParamSpecSegmentationPrompts"], f);
        }
        assert!(mentions(&s["ParamSpec"], "segmentation_prompts"), "the union names the new kind");
    }

    #[test]
    fn multiview_documents_its_views_and_the_view_each_image_shows() {
        let d = doc();
        let s = &d["components"]["schemas"];
        assert_eq!(s["ImageView"]["enum"], json!(["front", "front-left", "left", "back-left", "back", "back-right", "right", "front-right", "top", "bottom"]),);
        let view = "#/components/schemas/ImageView";
        assert!(mentions(property(&s["ImageGenerationRequest"], "views"), view), "{}", property(&s["ImageGenerationRequest"], "views"));
        assert!(mentions(property(&s["ImageResult"], "view"), view), "{}", property(&s["ImageResult"], "view"));
        assert!(mentions(property(&s["ImageResult"], "yaw_deg"), "number"), "{}", property(&s["ImageResult"], "yaw_deg"));
        assert!(mentions(property(&s["RefInputSpec"], "view_order"), view), "{}", property(&s["RefInputSpec"], "view_order"));
    }

    #[test]
    fn timed_keyframes_document_their_time_and_each_models_timing() {
        let d = doc();
        let s = &d["components"]["schemas"];
        assert!(mentions(property(&s["ReferenceImage"], "time_s"), "number"), "{}", property(&s["ReferenceImage"], "time_s"));
        assert_eq!(s["KeyframeTiming"]["enum"], json!(["any", "even"]));
        let caps = &s["ModelCapabilities"];
        assert!(mentions(property(caps, "supports_keyframes"), "boolean"));
        assert!(mentions(property(caps, "max_keyframes"), "integer"));
        assert!(mentions(property(caps, "keyframe_timing"), "#/components/schemas/KeyframeTiming"), "{}", property(caps, "keyframe_timing"));
        for f in ["timing", "time_step_s"] {
            property(&s["RefRoleSpec"], f);
        }
    }

    /// D2: the catalog's schemas say what the server enforces, a key they do
    /// not name is refused (`POST /v1/admin/models`), and the served
    /// `status` is documented.
    #[test]
    fn the_catalog_schemas_refuse_unknown_fields() {
        let d = doc();
        let s = &d["components"]["schemas"];
        for name in [
            "ModelSchema",
            "CapabilityModelPricing",
            "ModelCapabilityFlags",
            "PromptSpec",
            "RefInputSpec",
            "RefRoleSpec",
            "NativeOrientation",
            "AnimationPresetSpec",
            "TextToMotionSpec",
        ] {
            assert_eq!(s[name]["additionalProperties"], json!(false), "{name}: {}", s[name]);
        }
        assert!(mentions(property(&s["ModelSchema"], "status"), "#/components/schemas/ModelStatus"), "{}", s["ModelSchema"]);
    }

    /// E4b: a model's extras carry their types, and the request's `extra`
    /// says where to find them.
    #[test]
    fn the_catalog_types_extras_and_the_request_points_to_them() {
        let d = doc();
        let s = &d["components"]["schemas"];
        property(&s["ModelSchema"], "extra_params");
        let extra = property(&s["BaseGenerationRequest"], "extra");
        for needle in ["extra_allowlist", "extra_params", "webhook"] {
            assert!(mentions(&extra["description"], needle), "{needle}: {extra}");
        }
    }

    /// D2: a schema drawn as a `$ref` member of an `allOf` (a tagged
    /// `ParamSpec` payload beside its `kind`) stays open, or a strict
    /// validator would refuse the tag against it and no payload could pass.
    #[test]
    fn a_schema_used_inside_an_allof_stays_open_to_its_siblings() {
        fn refs_in_all_of(v: &Value, out: &mut Vec<String>) {
            match v {
                Value::Object(m) => {
                    for part in m.get("allOf").and_then(Value::as_array).into_iter().flatten() {
                        if let Some(r) = part["$ref"].as_str() {
                            out.push(r.trim_start_matches("#/components/schemas/").to_string());
                        }
                    }
                    m.values().for_each(|c| refs_in_all_of(c, out));
                }
                Value::Array(a) => a.iter().for_each(|c| refs_in_all_of(c, out)),
                _ => {}
            }
        }
        let d = doc();
        let mut members = Vec::new();
        refs_in_all_of(&d, &mut members);
        assert!(members.iter().any(|m| m == "ParamSpecRegion"), "{members:?}");
        for name in members {
            let schema = &d["components"]["schemas"][&name];
            assert_ne!(schema["additionalProperties"], json!(false), "{name} is closed: {schema}");
        }
    }

    #[test]
    fn a_models_price_documents_the_rules_that_follow_the_request() {
        let d = doc();
        let s = &d["components"]["schemas"];
        for pricing in ["ModelPricing", "CapabilityModelPricing"] {
            let rules = property(&s[pricing], "variable_pricing");
            assert!(mentions(rules, "#/components/schemas/PriceRule"), "{pricing}: {rules}");
        }
        for f in ["when", "usd", "per_second_usd", "per_megapixel_usd", "per_item_usd", "per_item", "multiply", "add_usd"] {
            property(&s["PriceRule"], f);
        }
    }

    #[test]
    fn a_freeform_size_documents_the_vendors_pixel_and_aspect_limits() {
        let d = doc();
        for f in ["min_pixels", "max_pixels", "max_aspect"] {
            property(&d["components"]["schemas"]["SizeSpecFreeform"], f);
        }
    }

    #[test]
    fn the_listing_documents_lifecycle_limits_and_its_version() {
        let d = doc();
        let s = &d["components"]["schemas"];
        assert_eq!(s["ModelStatus"]["enum"], json!(["active", "deprecated", "retired"]));
        assert!(mentions(property(&s["ModelInfo"], "status"), "#/components/schemas/ModelStatus"));
        for f in ["deprecated_at", "retires_at", "replaced_by"] {
            property(&s["ModelInfo"], f);
            property(&s["ModelSchema"], f);
        }
        property(&s["ModelCapabilities"], "max_reference_images");
        assert!(mentions(property(&s["ModelListResponse"], "catalog_version"), "string"));
        assert!(s["ModelListResponse"]["required"].as_array().unwrap().iter().any(|r| r == "catalog_version"));
    }

    #[test]
    fn an_error_documents_the_vendors_own_answer_and_whether_to_retry() {
        let d = doc();
        let s = &d["components"]["schemas"];
        let detail = &s["ErrorDetail"];
        assert!(mentions(property(detail, "code"), "string"), "{}", property(detail, "code"));
        assert!(mentions(property(detail, "retryable"), "boolean"), "{}", property(detail, "retryable"));
        assert!(mentions(property(detail, "provider_error"), "#/components/schemas/VendorError"), "{}", property(detail, "provider_error"));
        for f in ["status", "code", "message"] {
            property(&s["VendorError"], f);
        }
    }

    #[test]
    fn an_image_request_documents_its_container_and_background() {
        let d = doc();
        let s = &d["components"]["schemas"];
        assert_eq!(s["ImageOutputFormat"]["enum"], json!(["png", "webp", "jpeg"]));
        assert_eq!(s["ImageBackground"]["enum"], json!(["transparent", "opaque"]));
        let req = &s["ImageGenerationRequest"];
        assert!(mentions(property(req, "output_format"), "#/components/schemas/ImageOutputFormat"), "{}", property(req, "output_format"));
        assert!(mentions(property(req, "background"), "#/components/schemas/ImageBackground"), "{}", property(req, "background"));
        for f in ["supports_transparent_background", "lossy_only", "output_formats"] {
            property(&s["ModelCapabilities"], f);
        }
    }

    #[test]
    fn a_video_request_documents_its_sprite_controls_and_the_result_its_media() {
        let d = doc();
        let s = &d["components"]["schemas"];
        assert_eq!(s["VideoCamera"]["enum"], json!(["fixed", "auto"]));
        let req = &s["VideoGenerationRequest"];
        assert!(mentions(property(req, "camera"), "#/components/schemas/VideoCamera"), "{}", property(req, "camera"));
        assert!(mentions(property(req, "audio"), "boolean"));
        assert!(mentions(property(req, "loop"), "boolean"));
        for f in ["supports_fixed_camera", "supports_audio_toggle", "supports_loop", "duration_values"] {
            property(&s["ModelCapabilities"], f);
        }
        assert!(mentions(property(&s["VideoGenerationResponse"], "media"), "#/components/schemas/VideoMedia"));
        for f in ["duration_s", "fps", "width", "height", "has_audio"] {
            property(&s["VideoMedia"], f);
        }
        property(&s["ParamSpecFloat"], "values");
    }

    #[test]
    fn a_models_reference_spec_says_whether_its_vendor_takes_data_uris() {
        let d = doc();
        let p = property(&d["components"]["schemas"]["RefInputSpec"], "data_uri");
        assert_eq!(p["type"], "boolean", "{p}");
    }

    #[test]
    fn the_3d_request_types_the_rig_params() {
        let d = doc();
        let req = &d["components"]["schemas"]["Model3dGenerationRequest"];
        assert!(mentions(property(req, "skeleton"), "#/components/schemas/Model3dSkeleton"));
        assert!(mentions(property(req, "joint_naming"), "#/components/schemas/Model3dJointNaming"));
        assert!(mentions(property(req, "height_m"), "\"number\""), "{}", property(req, "height_m"));
    }

    #[test]
    fn the_3d_request_types_its_vocabulary_and_deprecates_the_scalar() {
        let d = doc();
        let req = &d["components"]["schemas"]["Model3dGenerationRequest"];
        let formats = property(req, "output_formats");
        assert!(mentions(formats, "#/components/schemas/Model3dFormat"), "{formats}");
        assert_eq!(formats["type"], json!(["array", "null"]), "{formats}");
        // Inlined rather than a `$ref`, because utoipa drops `deprecated` from a
        // bare reference — and a deprecation nobody can see is not one.
        let legacy = property(req, "output_format");
        assert!(mentions(legacy, "\"3mf\""), "carries the vocabulary: {legacy}");
        assert!(mentions(legacy, "\"deprecated\":true"), "{legacy}");
        assert!(mentions(property(req, "topology"), "Model3dTopology"));
        assert!(mentions(property(req, "symmetry"), "Model3dSymmetry"));
    }

    #[test]
    fn model_task_is_a_named_enum_on_the_schema_and_the_capabilities() {
        let d = doc();
        let s = &d["components"]["schemas"];
        assert_eq!(
            s["ModelTask"]["enum"],
            json!(["generate", "rig", "animate", "texture", "remesh", "segment", "multiview", "background_swap", "extend", "retake", "video_edit"]),
        );
        assert!(mentions(&s["ModelCapabilities"]["properties"]["task"], "#/components/schemas/ModelTask"), "{}", s["ModelCapabilities"]);
        assert!(mentions(&s["ModelSchema"]["properties"]["task"], "#/components/schemas/ModelTask"), "{}", s["ModelSchema"]);
    }

    #[test]
    fn a_3d_asset_documents_its_manifest_and_the_original_kind() {
        let d = doc();
        let s = &d["components"]["schemas"];
        assert_eq!(s["Model3dAssetKind"]["enum"], json!(["mesh", "texture", "preview", "original", "package"]));
        assert!(mentions(property(&s["Model3dAsset"], "scene"), "#/components/schemas/SceneManifest"), "{}", s["Model3dAsset"]);
        for (schema, field) in [
            ("SceneManifest", "front"),
            ("SceneManifest", "oriented_by"),
            ("SceneManifest", "extensions_used"),
            ("SceneSkin", "humanoid"),
            ("SceneSkin", "bind_pose"),
            ("SceneAnimation", "in_place"),
            ("SceneAnimation", "root_travel_m"),
            ("SceneBounds", "max"),
            ("SceneMaterial", "maps"),
        ] {
            property(&s[schema], field);
        }
        assert!(mentions(property(&s["ModelSchema"], "native_orientation"), "#/components/schemas/NativeOrientation"), "{}", s["ModelSchema"]);
        for field in ["up", "front", "evidence"] {
            property(&s["NativeOrientation"], field);
        }
    }

    /// litegen makes one image, clip or mesh per request (E3): the shared
    /// request schema says so, so a generated client can refuse `n: 2` itself.
    #[test]
    fn n_is_documented_as_one_output_per_request() {
        let d = doc();
        let n = property(&d["components"]["schemas"]["BaseGenerationRequest"], "n");
        assert_eq!(n["maximum"], json!(1), "{n}");
    }

    /// A clip lasts more than 0 s (E1, N5): the published request says so, so
    /// a generated client can refuse 0 or below itself, as the server does.
    #[test]
    fn duration_seconds_is_documented_above_zero() {
        let d = doc();
        let duration = property(&d["components"]["schemas"]["VideoGenerationRequest"], "duration_seconds");
        assert_eq!(duration["exclusiveMinimum"], json!(0), "{duration}");
    }

    /// A model listing says when a frame image sets the clip's shape (E5), so
    /// a client can hide the ratio control instead of sending a ratio the
    /// server refuses. Guards the published name and values of the field.
    #[test]
    fn a_ratio_spec_says_when_a_frame_sets_the_shape() {
        let d = doc();
        let s = &d["components"]["schemas"];
        assert_eq!(s["FramesSetShape"]["enum"], json!(["always", "without_references"]), "{}", s["FramesSetShape"]);
        let field = property(&s["ParamSpecAspectRatio"], "frames_set_shape");
        assert!(mentions(field, "#/components/schemas/FramesSetShape"), "{field}");
        assert!(!mentions(&s["ParamSpecAspectRatio"]["required"], "frames_set_shape"), "optional: {}", s["ParamSpecAspectRatio"]);
    }

    #[test]
    fn prompt_is_optional_on_the_wire() {
        // `PromptSpec.required` decides, per model. A wire-level `required`
        // would force image-to-3D callers to send `prompt: ""` to models that
        // have no prompt field at all.
        let d = doc();
        let required = d["components"]["schemas"]["BaseGenerationRequest"]["required"].clone();
        assert_eq!(required, json!(["model"]), "only the model id is structurally required");
    }

    #[test]
    fn served_only_fields_are_documented() {
        // `derivable_values` is computed by the server (the loader refuses it
        // in yaml); utoipa cannot mark an array property readOnly, so the
        // description is what tells a client it never sends it.
        let d = doc();
        let s = &d["components"]["schemas"];
        let derivable = &s["ParamSpecStringArray"]["properties"]["derivable_values"];
        assert!(mentions(derivable, "Computed\\nby the server") || mentions(derivable, "Computed by the server"), "{derivable}");
        assert!(s["ModelSchema"]["properties"]["docs_url"].is_object(), "{}", s["ModelSchema"]);
    }

    #[test]
    fn every_billed_post_documents_its_idempotency_key() {
        let d = doc();
        for path in ["/v1/images/generations", "/v1/videos/generations", "/v1/models3d/generations"] {
            let op = &d["paths"][path]["post"];
            let params = op["parameters"].as_array().cloned().unwrap_or_default();
            let key = params.iter().find(|p| p["name"] == "Idempotency-Key").unwrap_or_else(|| panic!("{path}: no Idempotency-Key"));
            assert_eq!(key["in"], "header", "{path}");
            assert_ne!(key["required"], json!(true), "{path}: the key is optional");
            assert!(op["responses"]["409"].is_object(), "{path} does not document 409");
            assert!(op["responses"]["504"].is_object(), "{path} does not document 504");
            assert!(op["responses"]["200"]["headers"]["Idempotent-Replayed"].is_object(), "{path}");
        }
        assert!(d["components"]["schemas"]["ErrorDetail"]["properties"]["vendor_job_id"].is_object());
    }

    #[test]
    fn every_generation_post_documents_the_dropped_params_header() {
        let d = doc();
        for (path, status) in [
            ("/v1/images/generations", "200"),
            ("/v1/videos/generations", "200"),
            ("/v1/models3d/generations", "200"),
            ("/v1/images/cost", "200"),
            ("/v1/videos/cost", "200"),
            ("/v1/models3d/cost", "200"),
            ("/v1/images/segmentations", "200"),
            ("/v1/images/generations", "202"),
        ] {
            let h = &d["paths"][path]["post"]["responses"][status]["headers"]["X-Litegen-Dropped-Params"];
            assert!(h.is_object(), "{path} {status} does not document X-Litegen-Dropped-Params");
        }
    }

    /// E11b: a client may hold a generation back on its quote's refusal (the
    /// dashboard's playground does), so each quote route says what makes that
    /// sound: the generation's own validation, and no vendor call.
    /// `tests/api/model3d_api.rs::the_quote_runs_the_generations_request_validation`
    /// pins the behaviour.
    #[test]
    fn each_quote_says_it_validates_as_its_generation_does() {
        let d = doc();
        for path in ["/v1/images/cost", "/v1/videos/cost", "/v1/models3d/cost"] {
            // A doc comment's line breaks stay in the text; read it as prose.
            let text = d["paths"][path]["post"]["description"].as_str().unwrap_or_default();
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            for needle in ["same validation as the matching generation route", "calls no vendor", "the generation refuses too"] {
                assert!(text.contains(needle), "{path}: the description lacks {needle:?}: {text:?}");
            }
        }
    }

    /// What the validator counts as a known field (E2): exactly the
    /// properties each published request schema documents, through the
    /// `allOf` and `$ref` a flattened base makes.
    #[test]
    fn request_fields_are_the_documented_properties() {
        use super::request_fields;
        let video = request_fields("VideoGenerationRequest");
        for f in ["duration_seconds", "loop", "n", "strict", "extra", "metadata", "reference_images"] {
            assert!(video.contains(f), "video lacks {f}: {video:?}");
        }
        assert!(!video.contains("duration") && !video.contains("size"), "{video:?}");
        let image = request_fields("ImageGenerationRequest");
        assert!(image.contains("size") && image.contains("response_format"), "{image:?}");
        let mesh = request_fields("Model3dGenerationRequest");
        assert!(mesh.contains("output_format") && mesh.contains("ground"), "{mesh:?}");
        let seg: Vec<&str> = request_fields("ImageSegmentationRequest").iter().map(String::as_str).collect();
        assert_eq!(seg, ["image", "metadata", "model", "prompts", "strict"]);
    }

    /// Unknown keys are found at any depth (N6) and named by their path;
    /// `extra` and `metadata` are free-form, and a key sent as `null` asks
    /// for nothing.
    #[test]
    fn unknown_fields_are_found_inside_the_requests_objects() {
        use super::{unknown_fields, UnknownField};
        let at = |path: &str, top_level: bool| UnknownField { path: path.to_string(), top_level };
        let body = json!({
            "model": "m", "prompt": "p", "duration": 10, "colour": null, "aspect_ratio": null,
            "reference_images": [{ "type": "url", "value": "https://x/u.png" }, { "type": "url", "value": "https://x/u.png", "weight": 2 }],
            "time_range": { "start_s": 0, "end_s": 1, "stop_s": 2 },
            "extra": { "anything": { "goes": 1 } }, "metadata": { "k": "v" },
        });
        assert_eq!(
            unknown_fields("VideoGenerationRequest", &body),
            vec![at("duration", true), at("reference_images[1].weight", false), at("time_range.stop_s", false)]
        );
        let mesh = json!({ "model": "m", "animations": [{ "name": "walk", "duration": 2 }] });
        assert_eq!(unknown_fields("Model3dGenerationRequest", &mesh), vec![at("animations[0].duration", false)]);
        let seg = json!({ "model": "m", "image": "x", "prompts": [{ "type": "point", "x": 1, "y": 2, "label": 1, "radius": 3 }], "prompt": "cat" });
        assert_eq!(unknown_fields("ImageSegmentationRequest", &seg), vec![at("prompt", true), at("prompts[0].radius", false)]);
    }

    /// Segmentation takes `strict` like every other generation request (E2,
    /// N3) and says it refuses an unknown field with `param_unsupported`.
    #[test]
    fn segmentation_documents_strict_and_its_refusal() {
        let d = doc();
        let s = &d["components"]["schemas"]["ImageSegmentationRequest"];
        assert!(s["properties"].get("strict").is_some_and(|p| mentions(p, "boolean")), "{s}");
        assert_eq!(s["required"], json!(["model", "image", "prompts"]));
        let bad = &d["paths"]["/v1/images/segmentations"]["post"]["responses"]["400"]["description"];
        assert!(mentions(bad, "param_unsupported"), "{bad}");
    }
    #[test]
    fn stored_file_access_is_documented() {
        let d = doc();
        let s = &d["components"]["schemas"];
        let path = &d["paths"]["/v1/apps/{app_id}/access"];
        assert!(path["get"].is_object() && path["put"].is_object(), "{path}");
        assert_eq!(s["AccessMode"]["enum"], json!(["public", "signed", "private"]));
        assert_eq!(s["OwnerScope"]["enum"], json!(["key", "app", "org"]));
        for f in ["app_id", "overrides", "effective", "updated_at"] {
            property(&s["AppAccessSettings"], f);
        }
        for f in ["mode", "owner_scope", "signed_url_ttl_seconds", "keep_outputs", "retention_days", "signed_links"] {
            property(&s["PutAppAccessRequest"], f);
            property(&s["AppAccessOverrides"], f);
            property(&s["AccessSettings"], f);
        }
        assert!(mentions(property(&s["PutAppAccessRequest"], "mode"), "#/components/schemas/AccessMode"));
        for schema in ["GenerationAsset", "Model3dAsset", "ImageResult"] {
            property(&s[schema], "expires_at");
        }
        property(&s["VideoGenerationResponse"], "video_url_expires_at");
        assert!(mentions(property(&s["AccessSettings"], "signed_links"), "#/components/schemas/SignedLinks"));
        for f in [
            "storage_access_mode",
            "storage_access_owner_scope",
            "storage_access_signed_url_ttl_seconds",
            "storage_access_keep_outputs",
            "storage_access_retention_days",
            "storage_access_signed_links",
        ] {
            property(&s["GatewaySettings"], f);
        }
        property(&s["GatewaySettingsView"], "effective_storage_access");
    }
    /// Late and async images (docs/async-images.md): the 202 a caller gets
    /// for `Prefer: respond-async`, the header that asks for it, and the
    /// generation a late 504 names.
    #[test]
    fn async_images_are_documented() {
        let d = doc();
        let post = &d["paths"]["/v1/images/generations"]["post"];
        let accepted = &post["responses"]["202"];
        assert!(mentions(accepted, "#/components/schemas/ImageGenerationAccepted"), "{accepted}");
        for h in ["Location", "Preference-Applied"] {
            assert!(accepted["headers"][h].is_object(), "the 202 documents {h}");
        }
        assert!(
            post["parameters"].as_array().is_some_and(|ps| ps.iter().any(|p| p["name"] == "Prefer" && p["in"] == "header")),
            "the Prefer header is documented"
        );
        let s = &d["components"]["schemas"];
        for f in ["id", "object", "status", "model", "created"] {
            property(&s["ImageGenerationAccepted"], f);
        }
        for f in ["generation_id", "status"] {
            property(&s["ErrorDetail"], f);
        }
    }

    /// A retired model's 410 names its replacement; an unknown one is a 404;
    /// a listed model's `task` is always sent.
    #[test]
    fn retired_models_and_model_tasks_are_documented() {
        let d = doc();
        for path in ["/v1/images/generations", "/v1/videos/generations", "/v1/models3d/generations", "/v1/images/segmentations"] {
            let responses = &d["paths"][path]["post"]["responses"];
            for status in ["404", "410"] {
                assert!(responses[status].is_object(), "{path} documents {status}");
            }
        }
        assert!(d["paths"]["/v1/models/{id}"]["get"]["responses"]["410"].is_object());
        let s = &d["components"]["schemas"];
        property(&s["ErrorDetail"], "replaced_by");
        // Listed models always carry their task; a ModelSchema is also the
        // admin API's input, where task may be left out (generate).
        let required = |schema: &str| s[schema]["required"].as_array().cloned().unwrap_or_default();
        assert!(required("ModelCapabilities").iter().any(|r| r == "task"), "{:?}", required("ModelCapabilities"));
        assert!(!required("ModelSchema").iter().any(|r| r == "task"), "{:?}", required("ModelSchema"));
    }
    #[test]
    fn gateway_settings_are_documented() {
        let d = doc();
        let s = &d["components"]["schemas"];
        for f in [
            "cache_enabled",
            "cache_ttl_seconds",
            "cache_max_items",
            "cache_max_bytes",
            "cache_charge_hits",
            "retry_max_retries",
            "retry_backoff_ms",
            "retry_max_backoff_ms",
            "vendor_timeout_seconds",
            "circuit_breaker_threshold",
            "circuit_breaker_open_for_seconds",
        ] {
            property(&s["GatewaySettings"], f);
        }
        for f in ["effective_cache", "cache_entries", "effective_retries", "effective_vendor_timeout_seconds", "effective_circuit_breaker"] {
            property(&s["GatewaySettingsView"], f);
        }
        for (schema, fields) in [
            ("EffectiveCache", &["enabled", "ttl_seconds", "max_items", "max_bytes", "charge_hits"][..]),
            ("EffectiveRetries", &["max_retries", "backoff_ms", "max_backoff_ms"][..]),
            ("EffectiveBreaker", &["threshold", "open_for_seconds"][..]),
            // A cache hit's row says so, wherever a request's row is read.
            ("RequestLog", &["cache_hit"][..]),
            ("SpendLogEntry", &["cache_hit"][..]),
        ] {
            for f in fields {
                property(&s[schema], f);
            }
        }
        // Every row carries `cache_hit`, so the SDKs type it required (its
        // serde default only reads rows from before it).
        for schema in ["RequestLog", "SpendLogEntry"] {
            let required = s[schema]["required"].as_array().cloned().unwrap_or_default();
            assert!(required.iter().any(|r| r == "cache_hit"), "{schema}.cache_hit is required: {required:?}");
        }
        let h = &d["paths"]["/v1/images/generations"]["post"]["responses"]["200"]["headers"]["X-Litegen-Cache"];
        assert!(h.is_object(), "the image answer documents X-Litegen-Cache");
    }

    /// Round 3 (2026-11-15): the settings view says the range of each numeric
    /// setting, typed, so a client (the dashboard's Gateway form) reads it
    /// rather than keeping a copy (tests/api/gateway_settings_api.rs holds the PUT
    /// to exactly these ranges).
    #[test]
    fn the_settings_view_documents_each_settings_range() {
        let d = doc();
        let s = &d["components"]["schemas"];
        assert!(required_of(&s["GatewaySettingsView"]).contains(&json!("limits")), "{}", s["GatewaySettingsView"]);
        assert!(mentions(property(&s["GatewaySettingsView"], "limits"), "#/components/schemas/GatewaySettingLimits"));
        let limits = &s["GatewaySettingLimits"];
        let fields: Vec<String> = limits["properties"].as_object().map(|p| p.keys().cloned().collect()).unwrap_or_default();
        assert!(!fields.is_empty(), "{limits}");
        for f in &fields {
            property(&s["GatewaySettings"], f);
            assert!(mentions(property(limits, f), "#/components/schemas/SettingRange"), "{f}: {limits}");
        }
        assert_eq!(required_of(limits).len(), fields.len(), "every range is always sent: {limits}");
        assert_eq!(required_of(&s["SettingRange"]), [json!("min"), json!("max")], "{}", s["SettingRange"]);
    }

    /// Each answer `GET path` documents: its status, the schema its JSON body
    /// names (`None` for a file, a stream or a redirect) and its description.
    fn answers_of(d: &Value, path: &str) -> std::collections::BTreeMap<String, (Option<String>, String)> {
        let responses = d["paths"][path]["get"]["responses"].as_object().cloned().unwrap_or_default();
        responses
            .into_iter()
            .map(|(status, r)| {
                let body = r["content"]["application/json"]["schema"]["$ref"].as_str().map(|s| s.trim_start_matches("#/components/schemas/").to_string());
                (status, (body, r["description"].as_str().unwrap_or_default().to_string()))
            })
            .collect()
    }

    /// `GET path` documents exactly the answers `want` lists: each status,
    /// its body's schema, and the codes its description names.
    fn assert_answers(path: &str, want: &[(&str, Option<&str>, &[&str])]) {
        let got = answers_of(&doc(), path);
        let statuses: Vec<&str> = got.keys().map(String::as_str).collect();
        assert_eq!(statuses, want.iter().map(|(s, _, _)| *s).collect::<Vec<_>>(), "{path}: {got:#?}");
        for (status, body, codes) in want {
            let (documented, text) = &got[*status];
            assert_eq!(documented.as_deref(), *body, "{path} {status}'s body");
            for code in *codes {
                assert!(text.contains(&format!("`{code}`")), "{path} {status} names `{code}`: {text}");
            }
        }
    }

    /// Round 3 (the 11-14 triage's item 14): every answer of `GET /health`. It
    /// documented 200 and 403 only, and answers 503 with the same report when
    /// a provider is unhealthy (`api::handlers::health_tests`).
    #[test]
    fn the_health_check_documents_every_answer() {
        assert_answers(
            "/health",
            &[
                ("200", Some("HealthResponse"), &[]),
                ("400", Some("ErrorResponse"), &["unknown_field"]),
                ("401", Some("ErrorResponse"), &["authentication_error"]),
                ("403", Some("ErrorResponse"), &["forbidden_scope"]),
                ("429", Some("ErrorResponse"), &["rate_limit_exceeded"]),
                ("503", Some("HealthResponse"), &["status: degraded"]),
            ],
        );
    }

    /// Every answer of the file route (`get_generation_asset`, its
    /// `file_access` hooks, `serve_generation_file`, `vendor_file_response`).
    /// It left out the 410s (`files_deleted`: tests/api/retention_api.rs;
    /// `vendor_file_gone`: tests/api/keep_nothing_api.rs), the 502s (a store that
    /// failed: `stored_file_tests`; `vendor_file_unreachable`:
    /// tests/api/keep_nothing_api.rs), the 500 of a generation that could not be
    /// read and the 503 of a hook that failed (tests/api/hooks_api.rs).
    #[test]
    fn the_file_route_documents_every_answer() {
        assert_answers(
            "/v1/generations/{id}/assets/{index}",
            &[
                ("200", None, &[]),
                ("206", None, &[]),
                ("307", None, &[]),
                ("401", Some("ErrorResponse"), &["authentication_error"]),
                ("403", Some("ErrorResponse"), &["forbidden_scope", "no_active_org", "forbidden_permission", "not_file_owner", "refused_by_hook"]),
                ("404", Some("ErrorResponse"), &[]),
                ("410", Some("ErrorResponse"), &["files_deleted", "vendor_file_gone"]),
                ("416", Some("ErrorResponse"), &["range_not_satisfiable"]),
                ("429", Some("ErrorResponse"), &["rate_limit_exceeded"]),
                ("500", Some("ErrorResponse"), &[]),
                ("502", Some("ErrorResponse"), &["storage_unreadable", "vendor_file_unreachable"]),
                ("503", Some("ErrorResponse"), &["hook_failed", "service_unavailable"]),
            ],
        );
    }

    /// Every answer of a link litegen signed (`get_signed_generation_asset`,
    /// then `serve_generation_file`): the file route's, less its credentials'
    /// and hooks' answers, plus the link's own. It left out the 307 (an image
    /// in an S3 image store), `files_deleted`, the 500s and the 502s.
    #[test]
    fn the_signed_file_route_documents_every_answer() {
        assert_answers(
            "/v1/generations/{id}/assets/{index}/signed",
            &[
                ("200", None, &[]),
                ("206", None, &[]),
                ("307", None, &[]),
                ("403", Some("ErrorResponse"), &["invalid_link", "link_expired", "link_revoked"]),
                ("404", Some("ErrorResponse"), &["private"]),
                ("410", Some("ErrorResponse"), &["files_deleted", "vendor_file_gone"]),
                ("416", Some("ErrorResponse"), &["range_not_satisfiable"]),
                ("500", Some("ErrorResponse"), &[]),
                ("502", Some("ErrorResponse"), &["storage_unreadable", "vendor_file_unreachable"]),
                ("503", Some("ErrorResponse"), &["service_unavailable"]),
            ],
        );
    }

    /// The schema a `$ref` (or the `allOf` utoipa wraps a described `$ref`
    /// in) names; `s` itself when it names none.
    fn named<'a>(d: &'a Value, s: &'a Value) -> &'a Value {
        match s["$ref"].as_str().or_else(|| s["allOf"][0]["$ref"].as_str()) {
            Some(r) => &d["components"]["schemas"][r.trim_start_matches("#/components/schemas/")],
            None => s,
        }
    }

    fn required_of(s: &Value) -> Vec<Value> {
        s["required"].as_array().cloned().unwrap_or_default()
    }

    /// FU-ME: `GET /v1/auth/me` is typed, so the SDKs get a type, and each
    /// org it lists carries the permissions the caller holds there, so a
    /// client offers what will work without a copy of the server's role map.
    /// Every field it served untyped stays, always sent.
    #[test]
    fn the_current_user_is_typed_with_each_orgs_permissions() {
        let d = doc();
        let ok = &d["paths"]["/v1/auth/me"]["get"]["responses"]["200"];
        let body = &ok["content"]["application/json"]["schema"];
        assert!(body["$ref"].is_string(), "the 200 names no body: {ok}");
        let me = named(&d, body);
        for f in ["user", "orgs", "active_org", "active_app"] {
            assert!(required_of(me).contains(&json!(f)), "{f} is always sent: {me}");
        }
        let user = named(&d, property(me, "user"));
        for f in ["id", "email", "role"] {
            assert!(required_of(user).contains(&json!(f)), "user.{f}: {user}");
        }
        let org = named(&d, &property(me, "orgs")["items"]);
        for f in ["id", "name", "role", "permissions"] {
            assert!(required_of(org).contains(&json!(f)), "orgs[].{f}: {org}");
        }
        let permissions = property(org, "permissions");
        assert!(mentions(permissions, "array") && mentions(&permissions["items"], "string"), "{permissions}");
        for needle in ["org:write", "system:config", "default org"] {
            assert!(mentions(permissions, needle), "the description names {needle:?}: {permissions}");
        }
    }

    /// FU-502: the video route documents the 502 it answers, as the image
    /// route does (in its words, where they apply): a vendor's failure, and on
    /// a model route a request none of whose deployments was called, some of
    /// them skipped (late-a H#5). It documented no 502 at all.
    #[test]
    fn the_video_route_documents_its_502() {
        let d = doc();
        let video = &d["paths"]["/v1/videos/generations"]["post"]["responses"]["502"];
        assert!(video.is_object(), "POST /v1/videos/generations documents no 502");
        assert_eq!(video["content"]["application/json"]["schema"]["$ref"], json!("#/components/schemas/ErrorResponse"), "{video}");
        let image = d["paths"]["/v1/images/generations"]["post"]["responses"]["502"]["description"].as_str().expect("the image route's 502");
        let text = video["description"].as_str().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(text, image, "in the image route's words");
        for needle in ["`vendor_error`", "`provider_error`", "`retryable`", "left alone"] {
            assert!(text.contains(needle), "the description names {needle}: {text:?}");
        }
    }

    /// Customers read the descriptions: on the website, in their editor, as
    /// the text of an MCP tool. Our own notes' numbers say nothing to them.
    #[test]
    fn no_description_points_to_our_own_notes() {
        fn descriptions<'a>(of: &'a Value, all: &mut Vec<&'a str>) {
            match of {
                Value::Object(fields) => {
                    all.extend(["description", "summary"].iter().filter_map(|name| fields.get(*name)?.as_str()));
                    fields.values().for_each(|v| descriptions(v, all));
                }
                Value::Array(items) => items.iter().for_each(|v| descriptions(v, all)),
                _ => {}
            }
        }
        let (d, note) = (doc(), regex::Regex::new(r"PixelGenie|3D\s+doc|\u{a7}|\bFU-[A-Z]|[(,]\s*L[0-9]+\b").unwrap());
        let mut all = Vec::new();
        descriptions(&d, &mut all);
        let ours: Vec<&str> = all.iter().filter(|text| note.is_match(text)).copied().collect();
        assert!(all.len() > 1000 && ours.is_empty(), "{} of {}: {:?}", ours.len(), all.len(), ours.first());
    }

    /// A line of the source that is broken in two leaves its indentation in the text, unless a `\` stands at the break: ten
    /// spaces in the middle of a route, in the reference and in both SDKs.
    #[test]
    fn no_text_has_a_hole_in_it() {
        fn holes(of: &Value, at: &str, found: &mut Vec<String>) {
            match of {
                Value::Object(fields) => fields.iter().for_each(|(name, v)| holes(v, &format!("{at}/{name}"), found)),
                Value::Array(items) => items.iter().enumerate().for_each(|(i, v)| holes(v, &format!("{at}/{i}"), found)),
                // Lists and code in a text begin with spaces.
                Value::String(text) if text.lines().any(|line| line.trim().contains("  ")) => found.push(format!("{at}: {text}")),
                _ => {}
            }
        }
        let mut found = Vec::new();
        holes(&doc(), "", &mut found);
        assert!(found.is_empty(), "{found:#?}");
    }

    /// A quote refuses a model its caller may not use, as the generation does.
    /// It asks for no budget and names no end user, so it says nothing of
    /// either.
    #[test]
    fn a_quote_names_no_refusal_it_never_makes() {
        let d = doc();
        for path in super::QUOTES {
            let answers = &d["paths"][path]["post"]["responses"];
            let said = answers["403"]["description"].as_str().unwrap();
            assert!(said.contains("`forbidden_scope`") && said.contains("`model_not_allowed`") && !said.contains("end_user_blocked"), "{path}: {said}");
            assert!(answers["402"].is_null(), "{path}: {}", answers["402"]);
        }
    }

    /// Whoever names an organization that isn't theirs in `?org_id=` is refused (403 `forbidden`).
    #[test]
    fn whatever_takes_an_organization_says_that_it_refuses_anothers() {
        let (d, mut takes_one, mut silent) = (doc(), 0, Vec::new());
        for (path, item) in d["paths"].as_object().unwrap() {
            for (method, operation) in item.as_object().unwrap() {
                let named = |field: &Value| field["in"] == "query" && field["name"] == "org_id";
                if !operation["parameters"].as_array().is_some_and(|fields| fields.iter().any(named)) {
                    continue;
                }
                takes_one += 1;
                let said = operation["responses"]["403"]["description"].as_str().unwrap_or_default();
                if !said.contains("`forbidden`") {
                    silent.push(format!("{method} {path}: {said}"));
                }
            }
        }
        assert!(takes_one >= 20, "{takes_one}");
        assert!(silent.is_empty(), "{} of {takes_one}:\n{}", silent.len(), silent.join("\n"));
    }

    /// A `PUT` replaces all it takes, so an answer it takes back whole shows
    /// every field it would clear. The server keeps what no answer shows: a
    /// key, a header's value.
    #[test]
    fn what_a_put_takes_back_shows_every_field_it_would_clear() {
        const KEPT: [(&str, &[&str]); 2] = [
            ("/v1/admin/providers/{name}", &["api_key", "api_keys", "extra_headers", "key_id", "key_secret"]),
            ("/v1/apps/{app_id}/storage", &["access_key_id", "secret_access_key"]),
        ];
        let mut taken_back = 0;
        for (path, item) in doc()["paths"].as_object().unwrap() {
            let Some(put) = item.get("put").and_then(|_| super::BodyFields::of(&axum::http::Method::PUT, path)) else { continue };
            let kept = KEPT.iter().find(|(of, _)| of == path).map_or(&[][..], |(_, kept)| *kept);
            for view in &put.views {
                let super::Keys::Closed(shown) = super::keys(super::document(), view, None, 0) else { panic!("{path} answers with an object") };
                // One that has none of them has them inside a field of its own, and is no request.
                if !put.names().iter().any(|field| shown.contains_key(field)) {
                    continue;
                }
                taken_back += 1;
                let hidden: Vec<&str> = put.names().into_iter().filter(|field| !shown.contains_key(field) && !kept.contains(field)).collect();
                assert!(hidden.is_empty(), "{path}: its answer is taken back, and says nothing of {hidden:?}");
            }
        }
        assert!(taken_back >= 5, "{taken_back}");
    }

    /// An answer that comes back is known by the fields only it has. One that
    /// always has none of those would be told from no request.
    #[test]
    fn what_can_be_sent_back_can_be_told_from_a_request() {
        let mut told = 0;
        for (path, item) in doc()["paths"].as_object().unwrap() {
            for method in [axum::http::Method::PUT, axum::http::Method::PATCH] {
                let Some(takes) = item.get(method.as_str().to_ascii_lowercase()).and_then(|_| super::BodyFields::of(&method, path)) else { continue };
                for view in &takes.views {
                    let super::Keys::Closed(shown) = super::keys(super::document(), view, None, 0) else { panic!("{path} answers with an object") };
                    let own = takes.names();
                    if shown.keys().all(|field| own.contains(field)) {
                        continue;
                    }
                    told += 1;
                    assert!(
                        !takes.only_in(view).is_empty(),
                        "{method} {path}: an answer needn't have any of {:?}",
                        shown.keys().filter(|field| !own.contains(field)).collect::<Vec<_>>()
                    );
                }
            }
        }
        assert!(told >= 15, "{told}");
    }

    /// `source_not_found` is an answer of the routes that read an input the
    /// request names: each generation, and the quote of a clip's edit, whose
    /// length is its price. An image's quote and a mesh's read none, and a
    /// segmentation's image travels in the request.
    #[test]
    fn only_a_route_that_reads_an_input_says_it_may_be_missing() {
        let d = doc();
        for (path, reads) in [
            ("/v1/images/generations", true),
            ("/v1/videos/generations", true),
            ("/v1/models3d/generations", true),
            ("/v1/videos/cost", true),
            ("/v1/images/cost", false),
            ("/v1/models3d/cost", false),
            ("/v1/images/segmentations", false),
        ] {
            let said = d["paths"][path]["post"]["responses"]["404"]["description"].as_str().unwrap();
            assert!(said.contains("`model_not_found`"), "{path}: {said}");
            assert_eq!(said.contains("`source_not_found`"), reads, "{path}: {said}");
        }
    }

    /// A quote is in flight like a generation while it reads the clip it is
    /// priced by, and only then.
    #[test]
    fn the_quote_that_reads_a_clip_says_that_it_counts_as_in_flight() {
        let d = doc();
        for (path, reads) in [("/v1/videos/cost", true), ("/v1/images/cost", false), ("/v1/models3d/cost", false)] {
            let said = d["paths"][path]["post"]["responses"]["429"]["description"].as_str().unwrap();
            assert_eq!(said.contains("`parallel_limit_exceeded`"), reads, "{path}: {said}");
        }
    }

    /// A limit nobody can count is an answer of every one of them, and an input
    /// that isn't finished one of those that read an input.
    #[test]
    fn what_passes_with_time_is_said_of_each_generation_route() {
        let d = doc();
        for path in super::GENERATES.iter().chain(&super::QUOTES) {
            let said = |status: &str| d["paths"][*path]["post"]["responses"][status]["description"].as_str().unwrap_or_default().to_string();
            // A key's requests a minute stand before every route, a quote's too.
            assert!(
                said("503").contains("`rate_limit_unverifiable`") && said("429").contains("`rate_limit_exceeded`"),
                "{path}: {} {}",
                said("503"),
                said("429")
            );
            assert_eq!(said("409").contains("`source_not_ready`"), super::READ_INPUTS.contains(path), "{path}: {}", said("409"));
        }
    }

    /// Every route that generates says what limits, sign-in and
    /// vendors answer, with the error body they come with, and takes its files
    /// in the request, where the route reads a form; a quote says what it
    /// shares with them.
    #[test]
    fn every_generation_route_documents_the_answers_they_share() {
        let d = doc();
        use super::{shared_answers, GENERATES, QUOTES, SEGMENTS};
        for paths in [GENERATES.as_slice(), QUOTES.as_slice()] {
            for path in paths {
                let post = &d["paths"][*path]["post"];
                for (status, said) in shared_answers(path) {
                    let answer = &post["responses"][status];
                    assert_eq!(
                        answer["content"]["application/json"]["schema"]["$ref"],
                        json!("#/components/schemas/ErrorResponse"),
                        "{path} {status}: {answer}"
                    );
                    let words = answer["description"].as_str().unwrap_or_default();
                    for code in said.split(". ").filter_map(|s| s.split('`').nth(1)) {
                        assert_eq!(words.matches(&format!("`{code}`")).count(), 1, "{path} {status} names {code} once: {words}");
                    }
                }
                let body = &post["requestBody"]["content"];
                let (json, form) = (&body["application/json"]["schema"], &body["multipart/form-data"]["schema"]);
                assert!(json["$ref"].is_string(), "{path}: {body}");
                if *path == SEGMENTS {
                    assert!(form.is_null(), "{path} reads JSON alone: {body}");
                    continue;
                }
                assert_eq!((&form["properties"]["request"], &form["required"]), (json, &json!(["request"])), "{path}: the JSON is one part of the form");
                assert_eq!(form["additionalProperties"], json!({ "type": "string", "format": "binary" }), "{path}: every other part is a file");
            }
        }
    }

    /// FU-LASTFRAME: a `last_frame` role says when its vendor ends a clip on
    /// it only after a first frame, and what refusing that looks like.
    #[test]
    fn a_last_frame_role_says_when_it_needs_a_first_frame() {
        let d = doc();
        let flag = property(&d["components"]["schemas"]["RefRoleSpec"], "needs_first_frame");
        assert!(mentions(flag, "boolean") && mentions(flag, "ref_role_required") && mentions(flag, "first_frame"), "{flag}");
        let required = required_of(&d["components"]["schemas"]["RefRoleSpec"]);
        assert!(!required.contains(&json!("needs_first_frame")), "{required:?}");
    }

    /// k3d-links: a 3D model's `output_formats` names the containers one
    /// vendor job returns together, which is what a request that keeps
    /// nothing can be promised.
    #[test]
    fn an_output_formats_spec_names_the_containers_one_vendor_job_returns() {
        let d = doc();
        let list = property(&d["components"]["schemas"]["ParamSpecStringArray"], "returned_together");
        assert!(mentions(list, "array") && mentions(&list["items"], "string") && mentions(list, "format_needs_keeping"), "{list}");
        let required = required_of(&d["components"]["schemas"]["ParamSpecStringArray"]);
        assert!(!required.contains(&json!("returned_together")), "{required:?}");
    }

    /// vidu-mix: a role names the roles its vendor never takes beside it in
    /// one request, and says what refusing the mix looks like.
    #[test]
    fn a_role_says_which_roles_it_is_never_sent_with() {
        let d = doc();
        let list = property(&d["components"]["schemas"]["RefRoleSpec"], "not_with");
        assert!(mentions(list, "array") && mentions(&list["items"], "string") && mentions(list, "ref_role_conflict"), "{list}");
        let required = required_of(&d["components"]["schemas"]["RefRoleSpec"]);
        assert!(!required.contains(&json!("not_with")), "{required:?}");
    }
}

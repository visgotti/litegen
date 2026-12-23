# LiteGen MCP tool reference

Generated from LiteGen's tool registry by `cargo run --example mcp_tools_doc` (run in `litegen-core/`). A test fails when this file is out of date, so don't edit it by hand. Connecting: [README](README.md). What each requirement means: [permissions](permissions.md).

## `/mcp`: the AI API (25 tools)

### Toolset `images`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`estimate_image_cost`](#estimate_image_cost) | Estimate image cost | `POST /v1/images/cost` | the `generate` scope (a signed-in person also needs `generation:create`) | yes | no |
| [`generate_image`](#generate_image) | Generate image | `POST /v1/images/generations` | the `generate` scope (a signed-in person also needs `generation:create`) | no | no |
| [`segment_image`](#segment_image) | Segment image | `POST /v1/images/segmentations` | the `generate` scope (a signed-in person also needs `generation:create`) | no | no |

### Toolset `videos`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`estimate_video_cost`](#estimate_video_cost) | Estimate video cost | `POST /v1/videos/cost` | the `generate` scope (a signed-in person also needs `generation:create`) | yes | no |
| [`generate_video`](#generate_video) | Generate video | `POST /v1/videos/generations` | the `generate` scope (a signed-in person also needs `generation:create`) | no | no |
| [`get_video_status`](#get_video_status) | Get video status | `GET /v1/videos/{id}` | the `generate` scope (a signed-in person also needs `generation:create`) | yes | no |

### Toolset `models3d`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`convert_3d_model`](#convert_3d_model) | Convert 3D model | `POST /v1/utils/models3d/convert` | the `generate` scope (a signed-in person also needs `generation:create`) | no | no |
| [`estimate_3d_model_cost`](#estimate_3d_model_cost) | Estimate 3D model cost | `POST /v1/models3d/cost` | the `generate` scope (a signed-in person also needs `generation:create`) | yes | no |
| [`generate_3d_model`](#generate_3d_model) | Generate 3D model | `POST /v1/models3d/generations` | the `generate` scope (a signed-in person also needs `generation:create`) | no | no |
| [`get_3d_model_status`](#get_3d_model_status) | Get 3D model status | `GET /v1/models3d/{id}` | the `generate` scope (a signed-in person also needs `generation:create`) | yes | no |
| [`list_3d_convert_formats`](#list_3d_convert_formats) | List 3D convert formats | `GET /v1/utils/models3d/formats` | the `generate` or `read` scope | yes | no |

### Toolset `catalog`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`get_model`](#get_model) | Get model | `GET /v1/models/{id}` | the `generate` or `read` scope | yes | no |
| [`list_models`](#list_models) | List models | `GET /v1/models` | the `generate` or `read` scope | yes | no |
| [`list_providers`](#list_providers) | List providers | `GET /v1/providers` | the `generate` or `read` scope | yes | no |

### Toolset `generations`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`cancel_generation`](#cancel_generation) | Cancel generation | `PATCH /v1/generations/{id}` | the `generate` scope (a signed-in person also needs `generation:create`) | no | no |
| [`delete_generation`](#delete_generation) | Delete generation | `DELETE /v1/generations/{id}` | the `generate` scope (a signed-in person also needs `generation:create`) | no | yes |
| [`create_upload`](#create_upload) | Create upload | `POST /v1/uploads` | the `generate` scope (a signed-in person also needs `generation:create`) | no | no |
| [`get_generation`](#get_generation) | Get generation | `GET /v1/generations/{id}` | the `generate` or `read` scope | yes | no |
| [`get_generation_asset`](#get_generation_asset) | Get generation asset | `GET /v1/generations/{id}/assets/{index}` | the `generate` or `read` scope | yes | no |
| [`list_generation_assets`](#list_generation_assets) | List generation assets | `GET /v1/generations/{id}/assets` | the `generate` or `read` scope | yes | no |
| [`list_generations`](#list_generations) | List generations | `GET /v1/generations` | the `generate` or `read` scope | yes | no |
| [`revoke_generation_links`](#revoke_generation_links) | Revoke generation links | `POST /v1/generations/{id}/revoke-links` | the `generate` scope (a signed-in person also needs `generation:create`) | no | yes |
| [`wait_for_generation`](#wait_for_generation) | Wait for generation | polls the job's status route | the `generate` or `read` scope | yes | no |

### Toolset `account`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`get_current_user`](#get_current_user) | Get current user | `GET /v1/auth/me` | a signed-in user | yes | no |
| [`get_my_limits`](#get_my_limits) | Get my limits | `GET /v1/limits/me` | any credential | yes | no |

## `/admin/mcp`: the management API (103 tools)

### Toolset `keys`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`block_api_key`](#block_api_key) | Block API key | `POST /v1/keys/{id}/block` | org write access (`admin` scope, or a member role with `key:write:own`) | no | yes |
| [`create_api_key`](#create_api_key) | Create API key | `POST /v1/keys` | the `admin` scope | no | no |
| [`get_api_key`](#get_api_key) | Get API key | `GET /v1/keys/{id}` | the `admin` scope | yes | no |
| [`list_api_keys`](#list_api_keys) | List API keys | `GET /v1/keys` | the `admin` scope | yes | no |
| [`list_webhook_deliveries`](#list_webhook_deliveries) | List webhook deliveries | `GET /v1/keys/{id}/webhook-deliveries` | the `admin` scope | yes | no |
| [`redeliver_webhook_delivery`](#redeliver_webhook_delivery) | Redeliver webhook delivery | `POST /v1/keys/{id}/webhook-deliveries/{delivery_id}/redeliver` | the `admin` scope | no | no |
| [`revoke_api_key`](#revoke_api_key) | Revoke API key | `DELETE /v1/keys/{id}` | the `admin` scope | no | yes |
| [`rotate_api_key`](#rotate_api_key) | Rotate API key | `POST /v1/keys/{id}/rotate` | the `admin` scope | no | yes |
| [`test_api_key_webhook`](#test_api_key_webhook) | Test API key webhook | `POST /v1/keys/{id}/test-webhook` | the `admin` scope | no | no |
| [`unblock_api_key`](#unblock_api_key) | Unblock API key | `POST /v1/keys/{id}/unblock` | org write access (`admin` scope, or a member role with `key:write:own`) | no | no |
| [`update_api_key`](#update_api_key) | Update API key | `PATCH /v1/keys/{id}` | the `admin` scope | no | no |

### Toolset `budgets`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`delete_app_limits`](#delete_app_limits) | Delete app limits | `DELETE /v1/apps/{app_id}/limits` | org write access (`admin` scope, or a member role with `app:write`) | no | yes |
| [`delete_key_limits`](#delete_key_limits) | Delete key limits | `DELETE /v1/keys/{id}/limits` | org write access (`admin` scope, or a member role with `key:write:own`) | no | yes |
| [`delete_member_limits`](#delete_member_limits) | Delete member limits | `DELETE /v1/orgs/{id}/members/{user_id}/limits` | org write access (`admin` scope, or a member role with `member:write`) | no | yes |
| [`delete_org_limits`](#delete_org_limits) | Delete org limits | `DELETE /v1/orgs/{id}/limits` | org write access (`admin` scope, or a member role with `org:write`) | no | yes |
| [`get_app_limits`](#get_app_limits) | Get app limits | `GET /v1/apps/{app_id}/limits` | org read access (`read` or `admin` scope, or a member role with `app:read`) | yes | no |
| [`get_key_limits`](#get_key_limits) | Get key limits | `GET /v1/keys/{id}/limits` | org read access (`read` or `admin` scope, or a member role with `key:read:own`) | yes | no |
| [`get_member_limits`](#get_member_limits) | Get member limits | `GET /v1/orgs/{id}/members/{user_id}/limits` | org read access (`read` or `admin` scope, or a member role with `member:read`) | yes | no |
| [`get_org_limits`](#get_org_limits) | Get org limits | `GET /v1/orgs/{id}/limits` | org read access (`read` or `admin` scope, or a member role with `org:read`) | yes | no |
| [`list_limits`](#list_limits) | List limits | `GET /v1/limits` | org read access (`read` or `admin` scope, or a member role with `org:read`) | yes | no |
| [`reset_app_limits`](#reset_app_limits) | Reset app limits | `POST /v1/apps/{app_id}/limits/reset` | org write access (`admin` scope, or a member role with `app:write`) | no | yes |
| [`reset_key_limits`](#reset_key_limits) | Reset key limits | `POST /v1/keys/{id}/limits/reset` | org write access (`admin` scope, or a member role with `key:write:own`) | no | yes |
| [`reset_member_limits`](#reset_member_limits) | Reset member limits | `POST /v1/orgs/{id}/members/{user_id}/limits/reset` | org write access (`admin` scope, or a member role with `member:write`) | no | yes |
| [`reset_org_limits`](#reset_org_limits) | Reset org limits | `POST /v1/orgs/{id}/limits/reset` | org write access (`admin` scope, or a member role with `org:write`) | no | yes |
| [`set_app_limits`](#set_app_limits) | Set app limits | `PUT /v1/apps/{app_id}/limits` | org write access (`admin` scope, or a member role with `app:write`) | no | no |
| [`set_key_limits`](#set_key_limits) | Set key limits | `PUT /v1/keys/{id}/limits` | org write access (`admin` scope, or a member role with `key:write:own`) | no | no |
| [`set_member_limits`](#set_member_limits) | Set member limits | `PUT /v1/orgs/{id}/members/{user_id}/limits` | org write access (`admin` scope, or a member role with `member:write`) | no | no |
| [`set_org_limits`](#set_org_limits) | Set org limits | `PUT /v1/orgs/{id}/limits` | org write access (`admin` scope, or a member role with `org:write`) | no | no |

### Toolset `end_users`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`block_end_user`](#block_end_user) | Block end user | `POST /v1/end-users/{end_user_id}/block` | org write access (`admin` scope, or a member role with `org:write`) | no | yes |
| [`create_end_user`](#create_end_user) | Create end user | `POST /v1/end-users` | org write access (`admin` scope, or a member role with `org:write`) | no | no |
| [`delete_end_user`](#delete_end_user) | Delete end user | `DELETE /v1/end-users/{end_user_id}` | org write access (`admin` scope, or a member role with `org:write`) | no | yes |
| [`delete_end_user_limits`](#delete_end_user_limits) | Delete end user limits | `DELETE /v1/end-users/{end_user_id}/limits` | org write access (`admin` scope, or a member role with `org:write`) | no | yes |
| [`get_end_user`](#get_end_user) | Get end user | `GET /v1/end-users/{end_user_id}` | org read access (`read` or `admin` scope, or a member role with `org:read`) | yes | no |
| [`get_end_user_limits`](#get_end_user_limits) | Get end user limits | `GET /v1/end-users/{end_user_id}/limits` | org read access (`read` or `admin` scope, or a member role with `org:read`) | yes | no |
| [`list_end_users`](#list_end_users) | List end users | `GET /v1/end-users` | org read access (`read` or `admin` scope, or a member role with `org:read`) | yes | no |
| [`reset_end_user_limits`](#reset_end_user_limits) | Reset end user limits | `POST /v1/end-users/{end_user_id}/limits/reset` | org write access (`admin` scope, or a member role with `org:write`) | no | yes |
| [`set_end_user_limits`](#set_end_user_limits) | Set end user limits | `PUT /v1/end-users/{end_user_id}/limits` | org write access (`admin` scope, or a member role with `org:write`) | no | no |
| [`unblock_end_user`](#unblock_end_user) | Unblock end user | `POST /v1/end-users/{end_user_id}/unblock` | org write access (`admin` scope, or a member role with `org:write`) | no | no |
| [`update_end_user`](#update_end_user) | Update end user | `PATCH /v1/end-users/{end_user_id}` | org write access (`admin` scope, or a member role with `org:write`) | no | no |

### Toolset `spend`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`get_spend_report`](#get_spend_report) | Get spend report | `GET /v1/spend/report` | org read access (`read` or `admin` scope, or a member role with `org:read`) | yes | no |
| [`list_spend_logs`](#list_spend_logs) | List spend logs | `GET /v1/spend/logs` | org read access (`read` or `admin` scope, or a member role with `org:read`) | yes | no |

### Toolset `logs`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`get_request_log_artifact`](#get_request_log_artifact) | Get request log artifact | `GET /v1/logs/{id}/artifact` | the `read` scope | yes | no |
| [`get_usage_stats`](#get_usage_stats) | Get usage stats | `GET /v1/stats` | the `read` scope | yes | no |
| [`list_request_logs`](#list_request_logs) | List request logs | `GET /v1/logs` | the `read` scope | yes | no |

### Toolset `audit`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`list_audit_log`](#list_audit_log) | List audit log | `GET /v1/audit` | the `admin` scope | yes | no |

### Toolset `orgs`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`delete_org`](#delete_org) | Delete org | `DELETE /v1/orgs/{id}` | a signed-in member with `org:delete`, or the platform admin | no | yes |
| [`delete_org_provider_credential`](#delete_org_provider_credential) | Delete org provider credential | `DELETE /v1/orgs/{org_id}/provider-credentials/{provider}` | a signed-in member with `provider_cred:delete`, or the platform admin | no | yes |
| [`get_org`](#get_org) | Get org | `GET /v1/orgs/{id}` | a signed-in member with `org:read`, or the platform admin | yes | no |
| [`get_org_allowed_models`](#get_org_allowed_models) | Get org allowed models | `GET /v1/orgs/{id}/allowed-models` | a signed-in member with `org:read`, or the platform admin | yes | no |
| [`list_org_provider_credentials`](#list_org_provider_credentials) | List org provider credentials | `GET /v1/orgs/{org_id}/provider-credentials` | a signed-in member with `provider_cred:read`, or the platform admin | yes | no |
| [`list_orgs`](#list_orgs) | List orgs | `GET /v1/orgs` | a signed-in user | yes | no |
| [`set_org_allowed_models`](#set_org_allowed_models) | Set org allowed models | `PUT /v1/orgs/{id}/allowed-models` | a signed-in member with `org:write`, or the platform admin | no | no |
| [`set_org_provider_credential`](#set_org_provider_credential) | Set org provider credential | `POST /v1/orgs/{org_id}/provider-credentials` | a signed-in member with `provider_cred:write`, or the platform admin | no | no |
| [`transfer_org_ownership`](#transfer_org_ownership) | Transfer org ownership | `POST /v1/orgs/{id}/transfer-owner` | a signed-in member with `org:transfer_owner`, or the platform admin | no | yes |
| [`update_org`](#update_org) | Update org | `PATCH /v1/orgs/{id}` | a signed-in member with `org:write`, or the platform admin | no | no |

### Toolset `members`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`invite_member`](#invite_member) | Invite member | `POST /v1/orgs/{id}/members` | a signed-in member with `member:invite`, or the platform admin | no | no |
| [`list_invitations`](#list_invitations) | List invitations | `GET /v1/orgs/{id}/invitations` | a signed-in member with `member:invite`, or the platform admin | yes | no |
| [`list_members`](#list_members) | List members | `GET /v1/orgs/{id}/members` | a signed-in member with `member:read`, or the platform admin | yes | no |
| [`remove_member`](#remove_member) | Remove member | `DELETE /v1/orgs/{id}/members/{user_id}` | a signed-in member with `member:remove`, or the platform admin | no | yes |
| [`revoke_invitation`](#revoke_invitation) | Revoke invitation | `DELETE /v1/orgs/{id}/invitations/{invitation_id}` | a signed-in member with `invitation:revoke`, or the platform admin | no | yes |
| [`update_member`](#update_member) | Update member | `PATCH /v1/orgs/{id}/members/{user_id}` | a signed-in member with `member:write`, or the platform admin | no | no |

### Toolset `apps`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`create_app`](#create_app) | Create app | `POST /v1/orgs/{id}/apps` | a signed-in member with `app:write`, or the platform admin | no | no |
| [`delete_app`](#delete_app) | Delete app | `DELETE /v1/apps/{app_id}` | a signed-in member with `app:delete`, or the platform admin | no | yes |
| [`delete_app_storage`](#delete_app_storage) | Delete app storage | `DELETE /v1/apps/{app_id}/storage` | a signed-in member with `storage_cred:delete`, or the platform admin | no | yes |
| [`get_app`](#get_app) | Get app | `GET /v1/apps/{app_id}` | a signed-in member with `app:read`, or the platform admin | yes | no |
| [`get_app_access`](#get_app_access) | Get app access | `GET /v1/apps/{app_id}/access` | a signed-in member with `storage_cred:read`, or the platform admin | yes | no |
| [`get_app_allowed_models`](#get_app_allowed_models) | Get app allowed models | `GET /v1/apps/{app_id}/allowed-models` | a signed-in member with `app:read`, or the platform admin | yes | no |
| [`get_app_storage`](#get_app_storage) | Get app storage | `GET /v1/apps/{app_id}/storage` | a signed-in member with `storage_cred:read`, or the platform admin | yes | no |
| [`list_apps`](#list_apps) | List apps | `GET /v1/orgs/{id}/apps` | a signed-in member with `app:read`, or the platform admin | yes | no |
| [`revoke_app_links`](#revoke_app_links) | Revoke app links | `POST /v1/apps/{app_id}/access/revoke-links` | a signed-in member with `storage_cred:write`, or the platform admin | no | yes |
| [`set_app_access`](#set_app_access) | Set app access | `PUT /v1/apps/{app_id}/access` | a signed-in member with `storage_cred:write`, or the platform admin | no | no |
| [`set_app_allowed_models`](#set_app_allowed_models) | Set app allowed models | `PUT /v1/apps/{app_id}/allowed-models` | a signed-in member with `app:write`, or the platform admin | no | no |
| [`set_app_storage`](#set_app_storage) | Set app storage | `PUT /v1/apps/{app_id}/storage` | a signed-in member with `storage_cred:write`, or the platform admin | no | no |
| [`update_app`](#update_app) | Update app | `PATCH /v1/apps/{app_id}` | a signed-in member with `app:write`, or the platform admin | no | no |

### Toolset `users`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`delete_user`](#delete_user) | Delete user | `DELETE /v1/users/{id}` | the platform admin (single-tenant: a user with `user:delete:any`) | no | yes |
| [`invite_user`](#invite_user) | Invite user | `POST /v1/users` | a signed-in user with `invitation:send` (single-tenant: also the platform admin) | no | no |
| [`list_users`](#list_users) | List users | `GET /v1/users` | the platform admin (single-tenant: a user with `user:read:any`) | yes | no |
| [`transfer_platform_ownership`](#transfer_platform_ownership) | Transfer platform ownership | `POST /v1/users/transfer-owner` | the platform admin (single-tenant: a user with `system:transfer_owner`) | no | yes |
| [`update_user`](#update_user) | Update user | `PATCH /v1/users/{id}` | the platform admin (single-tenant: a user with `user:write:any`) | no | no |

### Toolset `gateway`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`create_gateway_model`](#create_gateway_model) | Create gateway model | `POST /v1/admin/models` | the platform admin (single-tenant: owners, admins and `admin` keys) | no | no |
| [`delete_gateway_model`](#delete_gateway_model) | Delete gateway model | `DELETE /v1/admin/models/{id}` | the platform admin (single-tenant: owners, admins and `admin` keys) | no | yes |
| [`delete_gateway_provider`](#delete_gateway_provider) | Delete gateway provider | `DELETE /v1/admin/providers/{name}` | the platform admin (single-tenant: owners, admins and `admin` keys) | no | yes |
| [`delete_gateway_routes`](#delete_gateway_routes) | Delete gateway routes | `DELETE /v1/admin/routes` | the platform admin (single-tenant: owners, admins and `admin` keys) | no | yes |
| [`get_gateway_model`](#get_gateway_model) | Get gateway model | `GET /v1/admin/models/{id}` | the platform admin (single-tenant: owners, admins and `admin` keys) | yes | no |
| [`get_gateway_provider`](#get_gateway_provider) | Get gateway provider | `GET /v1/admin/providers/{name}` | the platform admin (single-tenant: owners, admins and `admin` keys) | yes | no |
| [`get_gateway_routes`](#get_gateway_routes) | Get gateway routes | `GET /v1/admin/routes` | the platform admin (single-tenant: owners, admins and `admin` keys) | yes | no |
| [`get_gateway_settings`](#get_gateway_settings) | Get gateway settings | `GET /v1/admin/settings` | the platform admin (single-tenant: owners, admins and `admin` keys) | yes | no |
| [`import_provider_keys`](#import_provider_keys) | Import provider keys from a file | `POST /v1/admin/providers/import-keys` | the platform admin (single-tenant: owners, admins and `admin` keys) | no | no |
| [`list_gateway_models`](#list_gateway_models) | List gateway models | `GET /v1/admin/models` | the platform admin (single-tenant: owners, admins and `admin` keys) | yes | no |
| [`list_gateway_providers`](#list_gateway_providers) | List gateway providers | `GET /v1/admin/providers` | the platform admin (single-tenant: owners, admins and `admin` keys) | yes | no |
| [`replace_gateway_model`](#replace_gateway_model) | Replace gateway model | `PUT /v1/admin/models/{id}` | the platform admin (single-tenant: owners, admins and `admin` keys) | no | no |
| [`revoke_gateway_links`](#revoke_gateway_links) | Revoke gateway links | `POST /v1/admin/revoke-links` | the platform admin (single-tenant: owners, admins and `admin` keys) | no | yes |
| [`set_gateway_provider`](#set_gateway_provider) | Set gateway provider | `PUT /v1/admin/providers/{name}` | the platform admin (single-tenant: owners, admins and `admin` keys) | no | no |
| [`set_gateway_routes`](#set_gateway_routes) | Set gateway routes | `PUT /v1/admin/routes` | the platform admin (single-tenant: owners, admins and `admin` keys) | no | no |
| [`set_gateway_settings`](#set_gateway_settings) | Set gateway settings | `PUT /v1/admin/settings` | the platform admin (single-tenant: owners, admins and `admin` keys) | no | no |
| [`update_gateway_model`](#update_gateway_model) | Update gateway model | `PATCH /v1/admin/models/{id}` | the platform admin (single-tenant: owners, admins and `admin` keys) | no | no |
| [`update_gateway_provider`](#update_gateway_provider) | Update gateway provider | `PATCH /v1/admin/providers/{name}` | the platform admin (single-tenant: owners, admins and `admin` keys) | no | no |

### Toolset `system`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`clear_cache`](#clear_cache) | Clear cache | `DELETE /v1/cache` | the `admin` scope | no | yes |
| [`get_provider_health`](#get_provider_health) | Get provider health | `GET /health` | the platform admin (single-tenant: the `read` scope in the deployment's org) | yes | no |

### Toolset `account`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`get_current_user`](#get_current_user) | Get current user | `GET /v1/auth/me` | a signed-in user | yes | no |
| [`get_my_limits`](#get_my_limits) | Get my limits | `GET /v1/limits/me` | any credential | yes | no |

### Toolset `oauth`

| Tool | What it does | API operation | Needs | Read-only | Destructive |
|---|---|---|---|---|---|
| [`list_connected_apps`](#list_connected_apps) | List connected apps | `GET /v1/oauth/grants` | a signed-in user | yes | no |
| [`revoke_connected_app`](#revoke_connected_app) | Revoke connected app | `DELETE /v1/oauth/grants/{id}` | a signed-in user | no | yes |

## Tools

### `get_model`

One model's full schema: every parameter it takes (types, ranges, defaults), its pricing, capabilities and accepted inputs. Read it before using a model for the first time.

`GET /v1/models/{id}` · on `/mcp` · needs the `generate` or `read` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Model ID (may contain slashes, e.g. |

### `list_models`

The models you can use right now, with provider, media type, status and pricing: your key or account allows them, and their provider is set up here. Filter with media_type (image, video, model3d) or provider. all: true lists every model the gateway knows, with is_available: false where the provider isn't set up.

`GET /v1/models` · on `/mcp` · needs the `generate` or `read` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `all` | boolean | no | true: every model the gateway serves, including those the caller's org pool, app access or limits leave out, which generations still enforce. |
| `available` | boolean | no | true: only the models whose provider is set up for the caller (`is_available`), so a generation would reach a vendor. |
| `media_type` | string | no | Only this medium: `image`, `video` or `model3d`. |
| `provider` | string | no | Only this provider's models, by its name in an id: `fal` for `fal/flux-2-pro`. |

### `list_providers`

Catalog of supported providers and the credential fields each one needs. Drives the dashboard's dynamic credential form.

`GET /v1/providers` · on `/mcp` · needs the `generate` or `read` scope

No arguments.

### `cancel_generation`

Soft-cancel a generation.

`PATCH /v1/generations/{id}` · on `/mcp` · needs the `generate` scope (a signed-in person also needs `generation:create`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Generation ID (litegen-vid-...) |
| `status` | string | yes | Target status; only `"cancelled"` is honored. |

### `delete_generation`

delete a finished generation's files and request.

`DELETE /v1/generations/{id}` · on `/mcp` · needs the `generate` scope (a signed-in person also needs `generation:create`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Generation ID |

### `create_upload`

Get a one-use link that takes a file from the user's machine, to use as a reference image, a source clip or a source mesh. Run the command it returns in a shell on that machine, then pass the upload's id. The file never passes through you: don't send one as base64.

`POST /v1/uploads` · on `/mcp` · needs the `generate` scope (a signed-in person also needs `generation:create`)

No arguments.

### `get_generation`

Poll DB-backed generation status.

`GET /v1/generations/{id}` · on `/mcp` · needs the `generate` or `read` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Generation ID (litegen-vid-...) |

### `get_generation_asset`

The bytes of one stored file.

`GET /v1/generations/{id}/assets/{index}` · on `/mcp` · needs the `generate` or `read` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Generation ID |
| `index` | integer | yes | The asset's `index` in `GET /v1/generations/{id}/assets` |
| `preview` | boolean | no | Also return small JPEG previews of the images (longest side 512 px, at most 2). |

### `list_generation_assets`

Every file litegen kept for a generation.

`GET /v1/generations/{id}/assets` · on `/mcp` · needs the `generate` or `read` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Generation ID |

### `list_generations`

Paginated list of generations.

`GET /v1/generations` · on `/mcp` · needs the `generate` or `read` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `page` | integer | no | Page number (default 1) |
| `per_page` | integer | no | Items per page (default 50) |

### `revoke_generation_links`

end every litegen link to one generation's files.

`POST /v1/generations/{id}/revoke-links` · on `/mcp` · needs the `generate` scope (a signed-in person also needs `generation:create`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Generation ID |

### `estimate_image_cost`

Quote what generate_image would cost with the same arguments. Generates nothing and spends nothing.

`POST /v1/images/cost` · on `/mcp` · needs the `generate` scope (a signed-in person also needs `generation:create`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `model` | string | yes |  |
| `aspect_ratio` | string | no |  |
| `background` | one of `transparent`, `opaque` | no | `transparent` for a real alpha channel where the model supports it (`supports_transparent_background`); needs `png` or `webp`. |
| `directions` | integer | no | A character in 4 or 8 facings, one labelled image each. |
| `expand` | object | no | Grow the init image's canvas by this many pixels a side; the model's `expand` spec says how much and whether it only centres. |
| `extra` | any | no | Vendor fields with no canonical param, sent to the vendor as given: only the keys in the model's `extra_allowlist` (`GET /v1/models/{id}`), each of the type its `extra_params` entry gives, when it… |
| `feather_px` | integer | no | With `preserve_unmasked`: blend from the init at the edit area's edge to the vendor's pixels this many pixels inside it (0, a hard edge, by default; at most 256). |
| `guidance_scale` | number | no |  |
| `layout` | array of object | no | Boxes for a text-to-image canvas: objects and words placed by fractions of the canvas. |
| `mask_grow_px` | integer | no | Grow the edit area outward by this many pixels: the vendor's own setting where it has one (sent explicitly, even as 0), else litegen dilates the mask itself. |
| `mask_prompt` | string | no | The area an edit replaces, named in text rather than drawn as a mask . |
| `metadata` | object | no | Your own labels for the job: a map of string values, keys of letters, digits, `_`, `.` and `-`, at most 1 KB as JSON. |
| `n` | integer | no | One image, video or mesh per request: more than 1 is refused (`param_out_of_range`); send several requests for several. |
| `negative_prompt` | string | no |  |
| `output_format` | one of `png`, `webp`, `jpeg` | no | The image container to return: one of the model's `capabilities.output_formats`. |
| `palette` | array of string | no | Colours as `#rrggbb`: every pixel one of them on a model whose palette is forced, a hint elsewhere. |
| `preserve_unmasked` | boolean | no | Paste the init image's pixels back outside the edit area, so they come back byte-identical from any vendor. |
| `prompt` | string | no | Whether a prompt is required is decided per model, by its `prompt.required` in `GET /v1/models/{id}` — never by the wire format. |
| `quality` | string | no |  |
| `reference_images` | array of object | no |  |
| `region` | object | no | Edit only this rectangle of the `init` image. |
| `resolution` | string | no | The output tier, on a model that has tiers: one of its `params.resolution` values, on one scale for every vendor (`0.5K`, `0.75K`, `1K`, `1.5K`, `2K`, `4K`, about that many thousand pixels a side;… |
| `response_format` | string | no |  |
| `seed` | integer | no |  |
| `size` | string | no |  |
| `steps` | integer | no |  |
| `strength` | number | no |  |
| `strict` | boolean | no | `true` (the default) refuses a field the request has no such name for, and a param the model does not take, with `param_unsupported`; `false` drops both and names them in `X-Litegen-Dropped-Params`. |
| `style` | string | no |  |
| `views` | array of string | no | The views a `multiview` model makes, one image each, in this order. |

### `generate_image`

Generate or edit images with any image model LiteGen serves. Returns a link to each finished image (or the image itself, embedded, when no copy is kept), plus small previews. Find a model with list_models (media_type image) and its parameters with get_model; quote first with estimate_image_cost. Spends your budget.

`POST /v1/images/generations` · on `/mcp` · needs the `generate` scope (a signed-in person also needs `generation:create`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `model` | string | yes |  |
| `aspect_ratio` | string | no |  |
| `background` | one of `transparent`, `opaque` | no | `transparent` for a real alpha channel where the model supports it (`supports_transparent_background`); needs `png` or `webp`. |
| `directions` | integer | no | A character in 4 or 8 facings, one labelled image each. |
| `end_user` | string | no | Your own customer's id, so spend and budgets can be tracked per customer (sent as x-litegen-end-user). |
| `expand` | object | no | Grow the init image's canvas by this many pixels a side; the model's `expand` spec says how much and whether it only centres. |
| `extra` | any | no | Vendor fields with no canonical param, sent to the vendor as given: only the keys in the model's `extra_allowlist` (`GET /v1/models/{id}`), each of the type its `extra_params` entry gives, when it… |
| `feather_px` | integer | no | With `preserve_unmasked`: blend from the init at the edit area's edge to the vendor's pixels this many pixels inside it (0, a hard edge, by default; at most 256). |
| `guidance_scale` | number | no |  |
| `idempotency_key` | string | no | 1–255 visible ASCII characters. |
| `keep_outputs` | string | no | `false` keeps nothing for this request: no copy of the output is stored anywhere, and the answer carries the image itself or the vendor's own link (docs/storage-access.md). |
| `layout` | array of object | no | Boxes for a text-to-image canvas: objects and words placed by fractions of the canvas. |
| `mask_grow_px` | integer | no | Grow the edit area outward by this many pixels: the vendor's own setting where it has one (sent explicitly, even as 0), else litegen dilates the mask itself. |
| `mask_prompt` | string | no | The area an edit replaces, named in text rather than drawn as a mask . |
| `metadata` | object | no | Your own labels for the job: a map of string values, keys of letters, digits, `_`, `.` and `-`, at most 1 KB as JSON. |
| `n` | integer | no | One image, video or mesh per request: more than 1 is refused (`param_out_of_range`); send several requests for several. |
| `negative_prompt` | string | no |  |
| `output_format` | one of `png`, `webp`, `jpeg` | no | The image container to return: one of the model's `capabilities.output_formats`. |
| `palette` | array of string | no | Colours as `#rrggbb`: every pixel one of them on a model whose palette is forced, a hint elsewhere. |
| `preserve_unmasked` | boolean | no | Paste the init image's pixels back outside the edit area, so they come back byte-identical from any vendor. |
| `preview` | boolean | no | Also return small JPEG previews of the images (longest side 512 px, at most 2). |
| `prompt` | string | no | Whether a prompt is required is decided per model, by its `prompt.required` in `GET /v1/models/{id}` — never by the wire format. |
| `quality` | string | no |  |
| `reference_images` | array of object | no |  |
| `region` | object | no | Edit only this rectangle of the `init` image. |
| `resolution` | string | no | The output tier, on a model that has tiers: one of its `params.resolution` values, on one scale for every vendor (`0.5K`, `0.75K`, `1K`, `1.5K`, `2K`, `4K`, about that many thousand pixels a side;… |
| `response_format` | string | no |  |
| `seed` | integer | no |  |
| `size` | string | no |  |
| `steps` | integer | no |  |
| `strength` | number | no |  |
| `strict` | boolean | no | `true` (the default) refuses a field the request has no such name for, and a param the model does not take, with `param_unsupported`; `false` drops both and names them in `X-Litegen-Dropped-Params`. |
| `style` | string | no |  |
| `tags` | array of string | no | Spend tags for reporting (sent as x-litegen-tags). |
| `views` | array of string | no | The views a `multiview` model makes, one image each, in this order. |

### `segment_image`

Cut an image into masks with a segmentation model, from point, box or text prompts. Name the image with image_generation_id, image_upload_id or image_url. Returns each mask as an embedded PNG, white where selected. Spends your budget.

`POST /v1/images/segmentations` · on `/mcp` · needs the `generate` scope (a signed-in person also needs `generation:create`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `model` | string | yes | A model whose `task` is `segment`. |
| `prompts` | array | yes | What to select. |
| `end_user` | string | no | Your own customer's id, so spend and budgets can be tracked per customer (sent as x-litegen-end-user). |
| `idempotency_key` | string | no | 1–255 visible ASCII characters. |
| `image` | string | no | The image: base64, or a `data:` URI. |
| `image_generation_id` | string | no | The image to segment, by the id of the LiteGen generation that made it. |
| `image_upload_id` | string | no | The image to segment, by the id of an upload its file was sent to (create_upload). |
| `image_url` | string | no | The image to segment, by its public http(s) URL. |
| `metadata` | object | no | Your own labels for the call, as on a generation. |
| `strict` | boolean | no | `true` (the default) refuses a field the request has no such name for (`prompt` for `prompts`, say) with `param_unsupported`; `false` drops it and names it in `X-Litegen-Dropped-Params`. |
| `tags` | array of string | no | Spend tags for reporting (sent as x-litegen-tags). |

### `convert_3d_model`

Convert a mesh between formats on LiteGen itself: no AI model, no charge. Give the mesh as source_url or data_base64; list_3d_convert_formats says what converts to what.

`POST /v1/utils/models3d/convert` · on `/mcp` · needs the `generate` scope (a signed-in person also needs `generation:create`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `from` | one of `glb`, `gltf`, `obj`, `stl`, `ply`, `fbx`, `usdz`, `usda`, … | yes | Container the request body is in. |
| `to` | one of `glb`, `gltf`, `obj`, `stl`, `ply`, `fbx`, `usdz`, `usda`, … | yes | Container to convert to. |
| `dae_morphs` | string | no | Only when `to` is `dae`: how Collada's morph targets (blend shapes) are written. |
| `data_base64` | string | no | The file itself, base64-encoded. |
| `fbx_color_space` | string | no | Only when `from` or `to` is `fbx`: how FBX material and light colours are stored, at that end. |
| `fbx_light_units` | string | no | Only when `from` or `to` is `fbx`: the units FBX light strengths are stored in, at that end. |
| `from_units` | string | no | Only when `from` is `stl`, `obj` or `ply`: the unit the body's numbers are in, as `units`. |
| `from_up` | string | no | Only when `from` is `stl`, `obj` or `ply`: the body's up axis, `y` (the default) or `z`. |
| `ktx2_textures` | one of `png`, `keep` | no | `png` (the default) re-encodes every KTX2 (Basis Universal) texture as PNG, as WebP is, so no container drops it and no glTF requires `KHR_texture_basisu`: ETC1S, UASTC and uncompressed RGBA8 KTX2… |
| `package` | one of `file`, `zip` | no | `file` (the default) answers with the converted file alone; `zip` answers with a zip (`application/zip`, `model.<to>.zip`) of the file and the sidecars it references (an OBJ's `.mtl` and… |
| `source_url` | string | no | URL LiteGen downloads the file from. |
| `units` | string | no | Only when `to` is `stl`, `obj` or `ply`, which carry no units: the unit the written numbers are in, `m` (the default), `cm`, `mm`, `in` or `ft`. |
| `up` | string | no | Only when `to` is `stl`, `obj` or `ply`: the written up axis, `y` (the default, glTF's) or `z` (slicers, CAD, Blender), turning +Y up to +Z up and the front (+Z) to -Y. |
| `usd_clips` | string | no | Only when `to` is `usda`, `usdc` or `usdz`: which animation clips the USD file holds. |
| `usd_light_units` | string | no | Only when `from` or `to` is `usdz`, `usda` or `usdc`: the units USD light strengths are stored in, at that end. |
| `usdz_root` | string | no | Only when `to` is `usdz`: what the package's root layer, its first entry, is. |

### `estimate_3d_model_cost`

Quote what generate_3d_model would cost with the same arguments. Generates nothing and spends nothing.

`POST /v1/models3d/cost` · on `/mcp` · needs the `generate` scope (a signed-in person also needs `generation:create`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `model` | string | yes |  |
| `animations` | array of object | no | The clips to make, in order: one glTF animation per entry, named its `name`, or the name litegen gives a clip that leaves it out. |
| `center` | boolean | no | Centre the mesh's bounds on x and z. |
| `dae_morphs` | one of `bake`, `keep` | no | How the Collada (`dae`) litegen writes stores a mesh's morph targets, when litegen writes one for this request (a vendor Collada delivered as it is keeps the vendor's): `bake` (the default) applies… |
| `extra` | any | no | Vendor fields with no canonical param, sent to the vendor as given: only the keys in the model's `extra_allowlist` (`GET /v1/models/{id}`), each of the type its `extra_params` entry gives, when it… |
| `fbx_color_space` | one of `srgb`, `linear` | no | How FBX material and light colours are stored, when litegen reads the vendor's FBX or writes one for this request (a vendor FBX delivered as it is keeps the vendor's): `srgb` (the default; three.js… |
| `fbx_light_units` | one of `photometric`, `blender` | no | The units FBX light strengths are stored in, when litegen reads the vendor's FBX or writes one for this request (a vendor FBX delivered as it is keeps the vendor's units): `photometric` (the… |
| `format_source` | one of `native`, `glb` | no | Where a promised `fbx` or `usdz` comes from: `native` (the default) asks the vendor for its own export when it offers one, and litegen makes the other containers from that file; `glb` asks for the… |
| `fps` | integer | no | Frames per second of the delivered clips. |
| `ground` | boolean | no | Put the mesh's lowest point at y = 0. |
| `height_m` | number | no | The delivered mesh's height in metres: litegen scales any mesh it delivers to it, and a rig model whose vendor takes a height gets it too. |
| `joint_naming` | one of `vendor`, `vrm`, `mixamo`, `unity`, `unreal` | no | The joint names to deliver the rig with. |
| `keep_uvs` | boolean | no | Paint the source's own UV layout rather than a new one. |
| `ktx2_textures` | one of `png`, `keep` | no | What delivery does with a KTX2 (Basis Universal) texture, such as the images of a GLB that requires `KHR_texture_basisu`. |
| `metadata` | object | no | Your own labels for the job: a map of string values, keys of letters, digits, `_`, `.` and `-`, at most 1 KB as JSON. |
| `n` | integer | no | One image, video or mesh per request: more than 1 is refused (`param_out_of_range`); send several requests for several. |
| `negative_prompt` | string | no |  |
| `output_format` | one of `glb`, `gltf`, `obj`, `stl`, `ply`, `fbx`, `usdz`, `usda`, … | no | Superseded by `output_formats`. |
| `output_formats` | array of string | no | Mesh containers to deliver, e.g. |
| `output_packages` | boolean | no | Also deliver each requested container that is a file and its sidecars (an `obj` with its `.mtl` and textures, a `dae`, `usda` or `usdc` with its textures, a `gltf` with its `.bin` and images) as one… |
| `pbr` | boolean | no | PBR materials. |
| `prompt` | string | no | Whether a prompt is required is decided per model, by its `prompt.required` in `GET /v1/models/{id}` — never by the wire format. |
| `reference_images` | array of object | no |  |
| `rig` | boolean | no | Auto-rig: deliver the mesh with a skeleton. |
| `seed` | integer | no |  |
| `skeleton` | one of `humanoid`, `quadruped`, `hexapod`, `octopod`, `avian`, `serpentine`, `aquatic`, `other` | no | The skeleton to rig for, from the model's `skeleton` enum. |
| `source_model` | object | no | The mesh an operation (`rig`, `animate`, `texture`, `remesh`, `segment`) works on, required by every model whose task is not `generate`. |
| `strict` | boolean | no | `true` (the default) refuses a field the request has no such name for, and a param the model does not take, with `param_unsupported`; `false` drops both and names them in `X-Litegen-Dropped-Params`. |
| `symmetry` | one of `off`, `auto`, `on` | no | Symmetry handling. |
| `target_polycount` | integer | no | Approximate triangle budget for the mesh, within the model's declared `target_polycount` range. |
| `texture` | boolean | no | Texture the mesh, rather than returning bare geometry. |
| `texture_resolution` | integer | no | A `texture` model's map size in pixels, one of its `texture_resolutions`. |
| `topology` | one of `triangle`, `quad` | no | Face topology of the output mesh. |
| `usd_clips` | one of `all`, `first` | no | Which animation clips the `usda`, `usdc` or `usdz` litegen writes for this request holds (a vendor USD delivered as it is keeps the vendor's): `all` keeps every clip as an alternative (a… |
| `usd_light_units` | one of `photometric`, `blender` | no | The units USD light strengths are stored in, when litegen reads the vendor's `usdz`, `usda` or `usdc` or writes one for this request (one delivered as it is keeps the vendor's units): `photometric`… |
| `usdz_root` | one of `usda`, `usdc` | no | What the root layer of a `usdz` litegen writes for this request is (a vendor USDZ delivered as it is keeps the vendor's): `usda` (the default) is text, which `usdchecker --arkit` accepts and which… |

### `generate_3d_model`

Start a 3D model generation (text-to-3D, image-to-3D, multiview, rigging and other 3D operations). Returns a job right away: pass its id to wait_for_generation to get the mesh files. Spends your budget.

`POST /v1/models3d/generations` · on `/mcp` · needs the `generate` scope (a signed-in person also needs `generation:create`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `model` | string | yes |  |
| `animations` | array of object | no | The clips to make, in order: one glTF animation per entry, named its `name`, or the name litegen gives a clip that leaves it out. |
| `center` | boolean | no | Centre the mesh's bounds on x and z. |
| `dae_morphs` | one of `bake`, `keep` | no | How the Collada (`dae`) litegen writes stores a mesh's morph targets, when litegen writes one for this request (a vendor Collada delivered as it is keeps the vendor's): `bake` (the default) applies… |
| `end_user` | string | no | Your own customer's id, so spend and budgets can be tracked per customer (sent as x-litegen-end-user). |
| `extra` | any | no | Vendor fields with no canonical param, sent to the vendor as given: only the keys in the model's `extra_allowlist` (`GET /v1/models/{id}`), each of the type its `extra_params` entry gives, when it… |
| `fbx_color_space` | one of `srgb`, `linear` | no | How FBX material and light colours are stored, when litegen reads the vendor's FBX or writes one for this request (a vendor FBX delivered as it is keeps the vendor's): `srgb` (the default; three.js… |
| `fbx_light_units` | one of `photometric`, `blender` | no | The units FBX light strengths are stored in, when litegen reads the vendor's FBX or writes one for this request (a vendor FBX delivered as it is keeps the vendor's units): `photometric` (the… |
| `format_source` | one of `native`, `glb` | no | Where a promised `fbx` or `usdz` comes from: `native` (the default) asks the vendor for its own export when it offers one, and litegen makes the other containers from that file; `glb` asks for the… |
| `fps` | integer | no | Frames per second of the delivered clips. |
| `ground` | boolean | no | Put the mesh's lowest point at y = 0. |
| `height_m` | number | no | The delivered mesh's height in metres: litegen scales any mesh it delivers to it, and a rig model whose vendor takes a height gets it too. |
| `idempotency_key` | string | no | 1–255 visible ASCII characters. |
| `joint_naming` | one of `vendor`, `vrm`, `mixamo`, `unity`, `unreal` | no | The joint names to deliver the rig with. |
| `keep_outputs` | string | no | `false` keeps nothing for this request: no copy of the output is stored anywhere, and the answer carries the image itself or the vendor's own link (docs/storage-access.md). |
| `keep_uvs` | boolean | no | Paint the source's own UV layout rather than a new one. |
| `ktx2_textures` | one of `png`, `keep` | no | What delivery does with a KTX2 (Basis Universal) texture, such as the images of a GLB that requires `KHR_texture_basisu`. |
| `metadata` | object | no | Your own labels for the job: a map of string values, keys of letters, digits, `_`, `.` and `-`, at most 1 KB as JSON. |
| `n` | integer | no | One image, video or mesh per request: more than 1 is refused (`param_out_of_range`); send several requests for several. |
| `negative_prompt` | string | no |  |
| `output_format` | one of `glb`, `gltf`, `obj`, `stl`, `ply`, `fbx`, `usdz`, `usda`, … | no | Superseded by `output_formats`. |
| `output_formats` | array of string | no | Mesh containers to deliver, e.g. |
| `output_packages` | boolean | no | Also deliver each requested container that is a file and its sidecars (an `obj` with its `.mtl` and textures, a `dae`, `usda` or `usdc` with its textures, a `gltf` with its `.bin` and images) as one… |
| `pbr` | boolean | no | PBR materials. |
| `prompt` | string | no | Whether a prompt is required is decided per model, by its `prompt.required` in `GET /v1/models/{id}` — never by the wire format. |
| `reference_images` | array of object | no |  |
| `rig` | boolean | no | Auto-rig: deliver the mesh with a skeleton. |
| `seed` | integer | no |  |
| `skeleton` | one of `humanoid`, `quadruped`, `hexapod`, `octopod`, `avian`, `serpentine`, `aquatic`, `other` | no | The skeleton to rig for, from the model's `skeleton` enum. |
| `source_model` | object | no | The mesh an operation (`rig`, `animate`, `texture`, `remesh`, `segment`) works on, required by every model whose task is not `generate`. |
| `strict` | boolean | no | `true` (the default) refuses a field the request has no such name for, and a param the model does not take, with `param_unsupported`; `false` drops both and names them in `X-Litegen-Dropped-Params`. |
| `symmetry` | one of `off`, `auto`, `on` | no | Symmetry handling. |
| `tags` | array of string | no | Spend tags for reporting (sent as x-litegen-tags). |
| `target_polycount` | integer | no | Approximate triangle budget for the mesh, within the model's declared `target_polycount` range. |
| `texture` | boolean | no | Texture the mesh, rather than returning bare geometry. |
| `texture_resolution` | integer | no | A `texture` model's map size in pixels, one of its `texture_resolutions`. |
| `topology` | one of `triangle`, `quad` | no | Face topology of the output mesh. |
| `usd_clips` | one of `all`, `first` | no | Which animation clips the `usda`, `usdc` or `usdz` litegen writes for this request holds (a vendor USD delivered as it is keeps the vendor's): `all` keeps every clip as an alternative (a… |
| `usd_light_units` | one of `photometric`, `blender` | no | The units USD light strengths are stored in, when litegen reads the vendor's `usdz`, `usda` or `usdc` or writes one for this request (one delivered as it is keeps the vendor's units): `photometric`… |
| `usdz_root` | one of `usda`, `usdc` | no | What the root layer of a `usdz` litegen writes for this request is (a vendor USDZ delivered as it is keeps the vendor's): `usda` (the default) is text, which `usdchecker --arkit` accepts and which… |

### `get_3d_model_status`

The current state of a 3D job; when completed, assets lists the mesh files in each requested format.

`GET /v1/models3d/{id}` · on `/mcp` · needs the `generate` scope (a signed-in person also needs `generation:create`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | 3D generation ID |

### `list_3d_convert_formats`

Containers the standalone converter reads and writes.

`GET /v1/utils/models3d/formats` · on `/mcp` · needs the `generate` or `read` scope

No arguments.

### `estimate_video_cost`

Quote what generate_video would cost with the same arguments. Generates nothing and spends nothing.

`POST /v1/videos/cost` · on `/mcp` · needs the `generate` scope (a signed-in person also needs `generation:create`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `model` | string | yes |  |
| `aspect_ratio` | string | no |  |
| `audio` | boolean | no | `false` for a silent clip, where the model can leave audio out (`supports_audio_toggle`). |
| `camera` | one of `fixed`, `auto` | no | `fixed` for a still camera, where the model takes one (`supports_fixed_camera`, PixelGenie L10). |
| `direction` | string | no | An `extend`: add before (`backward`) or after (`forward`) the source. |
| `duration_seconds` | number | no | Seconds of video, above 0, as the model's `params.duration_seconds` allows: within its range, and one of its `values` where it lists them; a whole-second model gets the nearest whole second. |
| `extra` | any | no | Vendor fields with no canonical param, sent to the vendor as given: only the keys in the model's `extra_allowlist` (`GET /v1/models/{id}`), each of the type its `extra_params` entry gives, when it… |
| `fps` | integer | no |  |
| `loop` | boolean | no | `true` for a clip whose last frame is its first (`supports_loop`). |
| `metadata` | object | no | Your own labels for the job: a map of string values, keys of letters, digits, `_`, `.` and `-`, at most 1 KB as JSON. |
| `n` | integer | no | One image, video or mesh per request: more than 1 is refused (`param_out_of_range`); send several requests for several. |
| `negative_prompt` | string | no |  |
| `prompt` | string | no | Whether a prompt is required is decided per model, by its `prompt.required` in `GET /v1/models/{id}` — never by the wire format. |
| `reference_images` | array of object | no |  |
| `replace` | string | no | A `retake`'s track: `video`, `audio` or `both`. |
| `resolution` | string | no |  |
| `seed` | integer | no |  |
| `source_video` | object | no | The clip an operation (`extend`, `retake`, `video_edit`) works on: a litegen generation id, an upload, a URL or base64, as `source_model`. |
| `strict` | boolean | no | `true` (the default) refuses a field the request has no such name for, and a param the model does not take, with `param_unsupported`; `false` drops both and names them in `X-Litegen-Dropped-Params`. |
| `time_range` | object | no | A `retake`'s window, or a `video_edit`'s where the model takes one. |

### `generate_video`

Start a video generation (text-to-video, image-to-video, keyframes, edits). Returns a job right away: pass its id to wait_for_generation to get the video. Spends your budget.

`POST /v1/videos/generations` · on `/mcp` · needs the `generate` scope (a signed-in person also needs `generation:create`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `model` | string | yes |  |
| `aspect_ratio` | string | no |  |
| `audio` | boolean | no | `false` for a silent clip, where the model can leave audio out (`supports_audio_toggle`). |
| `camera` | one of `fixed`, `auto` | no | `fixed` for a still camera, where the model takes one (`supports_fixed_camera`, PixelGenie L10). |
| `direction` | string | no | An `extend`: add before (`backward`) or after (`forward`) the source. |
| `duration_seconds` | number | no | Seconds of video, above 0, as the model's `params.duration_seconds` allows: within its range, and one of its `values` where it lists them; a whole-second model gets the nearest whole second. |
| `end_user` | string | no | Your own customer's id, so spend and budgets can be tracked per customer (sent as x-litegen-end-user). |
| `extra` | any | no | Vendor fields with no canonical param, sent to the vendor as given: only the keys in the model's `extra_allowlist` (`GET /v1/models/{id}`), each of the type its `extra_params` entry gives, when it… |
| `fps` | integer | no |  |
| `idempotency_key` | string | no | 1–255 visible ASCII characters. |
| `keep_outputs` | string | no | `false` keeps nothing for this request: no copy of the output is stored anywhere, and the answer carries the image itself or the vendor's own link (docs/storage-access.md). |
| `loop` | boolean | no | `true` for a clip whose last frame is its first (`supports_loop`). |
| `metadata` | object | no | Your own labels for the job: a map of string values, keys of letters, digits, `_`, `.` and `-`, at most 1 KB as JSON. |
| `n` | integer | no | One image, video or mesh per request: more than 1 is refused (`param_out_of_range`); send several requests for several. |
| `negative_prompt` | string | no |  |
| `prompt` | string | no | Whether a prompt is required is decided per model, by its `prompt.required` in `GET /v1/models/{id}` — never by the wire format. |
| `reference_images` | array of object | no |  |
| `replace` | string | no | A `retake`'s track: `video`, `audio` or `both`. |
| `resolution` | string | no |  |
| `seed` | integer | no |  |
| `source_video` | object | no | The clip an operation (`extend`, `retake`, `video_edit`) works on: a litegen generation id, an upload, a URL or base64, as `source_model`. |
| `strict` | boolean | no | `true` (the default) refuses a field the request has no such name for, and a param the model does not take, with `param_unsupported`; `false` drops both and names them in `X-Litegen-Dropped-Params`. |
| `tags` | array of string | no | Spend tags for reporting (sent as x-litegen-tags). |
| `time_range` | object | no | A `retake`'s window, or a `video_edit`'s where the model takes one. |

### `get_video_status`

The current state of a video job: queued, processing, completed (with video_url) or failed.

`GET /v1/videos/{id}` · on `/mcp` · needs the `generate` scope (a signed-in person also needs `generation:create`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Video generation ID |

### `get_current_user`

The account you are acting as, and its organizations, with your role and permissions in each.

`GET /v1/auth/me` · on `/mcp` and `/admin/mcp` · needs a signed-in user

No arguments.

### `get_my_limits`

The budgets and limits that apply to you: spend so far in each window and when it resets.

`GET /v1/limits/me` · on `/mcp` and `/admin/mcp` · needs any credential

No arguments.

### `create_app`

Create an application (requires app:write).

`POST /v1/orgs/{id}/apps` · on `/admin/mcp` · needs a signed-in member with `app:write`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization ID |
| `name` | string | yes |  |

### `delete_app`

Delete an application (app:delete via its org).

`DELETE /v1/apps/{app_id}` · on `/admin/mcp` · needs a signed-in member with `app:delete`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | yes | Application ID |

### `delete_app_storage`

remove BYO storage config (storage_cred:delete).

`DELETE /v1/apps/{app_id}/storage` · on `/admin/mcp` · needs a signed-in member with `storage_cred:delete`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | yes | Application ID |

### `get_app`

Get an application; authorizes via its org (app:read).

`GET /v1/apps/{app_id}` · on `/admin/mcp` · needs a signed-in member with `app:read`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | yes | Application ID |

### `get_app_access`

who may open the app's stored files (`docs/storage-access.md`): its own settings and the ones in force.

`GET /v1/apps/{app_id}/access` · on `/admin/mcp` · needs a signed-in member with `storage_cred:read`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | yes | Application ID |

### `get_app_allowed_models`

Which org models this app's keys may call (app read).

`GET /v1/apps/{app_id}/allowed-models` · on `/admin/mcp` · needs a signed-in member with `app:read`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | yes | Application ID |

### `get_app_storage`

read BYO storage config (storage_cred:read). No secret.

`GET /v1/apps/{app_id}/storage` · on `/admin/mcp` · needs a signed-in member with `storage_cred:read`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | yes | Application ID |

### `list_apps`

List applications in an org (requires app:read).

`GET /v1/orgs/{id}/apps` · on `/admin/mcp` · needs a signed-in member with `app:read`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization ID |

### `revoke_app_links`

end every litegen link to the app's files.

`POST /v1/apps/{app_id}/access/revoke-links` · on `/admin/mcp` · needs a signed-in member with `storage_cred:write`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | yes | Application ID |

### `set_app_access`

replace the app's stored-file access settings. An omitted or `null` field uses the gateway's value.

`PUT /v1/apps/{app_id}/access` · on `/admin/mcp` · needs a signed-in member with `storage_cred:write`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | yes | Application ID |
| `keep_outputs` | boolean | no | `false` keeps nothing: answers carry the vendor's own link, or the image itself. |
| `mode` | one of `public`, `signed`, `private` | no | `public`, `signed` or `private`. |
| `owner_scope` | one of `key`, `app`, `org` | no | `key`, `app` or `org`. |
| `retention_days` | integer | no | 0 to 36500; 0 keeps files until they are deleted. |
| `signed_links` | one of `store`, `litegen` | no | `store` or `litegen`. |
| `signed_url_ttl_seconds` | integer | no | 60 to 604800. |

### `set_app_allowed_models`

Set this app's model access (app write).

`PUT /v1/apps/{app_id}/allowed-models` · on `/admin/mcp` · needs a signed-in member with `app:write`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | yes | Application ID |
| `mode` | string | yes | Must be "all" or "select". |
| `models` | array of string | no |  |

### `set_app_storage`

upsert BYO storage config (storage_cred:write).

`PUT /v1/apps/{app_id}/storage` · on `/admin/mcp` · needs a signed-in member with `storage_cred:write`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | yes | Application ID |
| `bucket_name` | string | yes |  |
| `access_key_id` | string | no | Write-only. |
| `backend` | string | no |  |
| `credential_mode` | string | no | `access_key` (default: the key pair above) or `assume_role` (a cross-account IAM role, `role_arn`, trusting litegen with the app's `external_id`). |
| `custom_public_url` | string | no |  |
| `endpoint_url` | string | no |  |
| `fallback_to_litegen_store` | boolean | no | Whether litegen's own store keeps the app's files while its bucket can't be reached (default true). |
| `path_prefix` | string | no |  |
| `region` | string | no |  |
| `role_arn` | string | no | `arn:aws:iam::{account}:role/{name}`, with `credential_mode: assume_role`. |
| `secret_access_key` | string | no | Write-only. |

### `update_app`

Rename an application (app:write via its org).

`PATCH /v1/apps/{app_id}` · on `/admin/mcp` · needs a signed-in member with `app:write`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | yes | Application ID |
| `name` | string | yes |  |

### `list_audit_log`

List audit log entries (admin scope required). Supports `?format=csv`.

`GET /v1/audit` · on `/admin/mcp` · needs the `admin` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `action` | string | no | Filter by action, e.g. |
| `actor_key_id` | string | no | Filter by actor API key ID |
| `format` | string | no | Set to `csv` for a CSV export |
| `from` | string | no | ISO 8601 lower bound (inclusive) |
| `org_id` | string | no | The master key only: the organization whose entries to read. |
| `page` | integer | no | Page number (default 1) |
| `per_page` | integer | no | Items per page (default 50) |
| `to` | string | no | ISO 8601 upper bound (inclusive) |

### `delete_app_limits`

Delete app limits

`DELETE /v1/apps/{app_id}/limits` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `app:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | yes | Application id |

### `delete_key_limits`

Delete key limits

`DELETE /v1/keys/{id}/limits` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `key:write:own`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | API key id |

### `delete_member_limits`

Delete member limits

`DELETE /v1/orgs/{id}/members/{user_id}/limits` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `member:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization id |
| `user_id` | string | yes | Member user id |

### `delete_org_limits`

Delete org limits

`DELETE /v1/orgs/{id}/limits` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `org:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization id |

### `get_app_limits`

Get app limits

`GET /v1/apps/{app_id}/limits` · on `/admin/mcp` · needs org read access (`read` or `admin` scope, or a member role with `app:read`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | yes | Application id |

### `get_key_limits`

Get key limits

`GET /v1/keys/{id}/limits` · on `/admin/mcp` · needs org read access (`read` or `admin` scope, or a member role with `key:read:own`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | API key id |

### `get_member_limits`

Get member limits

`GET /v1/orgs/{id}/members/{user_id}/limits` · on `/admin/mcp` · needs org read access (`read` or `admin` scope, or a member role with `member:read`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization id |
| `user_id` | string | yes | Member user id |

### `get_org_limits`

Get org limits

`GET /v1/orgs/{id}/limits` · on `/admin/mcp` · needs org read access (`read` or `admin` scope, or a member role with `org:read`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization id |

### `list_limits`

Every limits row in the caller's organization.

`GET /v1/limits` · on `/admin/mcp` · needs org read access (`read` or `admin` scope, or a member role with `org:read`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `entity_type` | string | no | key \| org \| app \| member \| end_user |
| `org_id` | string | no | Platform admin only: list another org's limits. |

### `reset_app_limits`

Reset app limits

`POST /v1/apps/{app_id}/limits/reset` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `app:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | yes | Application id |

### `reset_key_limits`

Zero the key's window spend.

`POST /v1/keys/{id}/limits/reset` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `key:write:own`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | API key id |

### `reset_member_limits`

Reset member limits

`POST /v1/orgs/{id}/members/{user_id}/limits/reset` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `member:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization id |
| `user_id` | string | yes | Member user id |

### `reset_org_limits`

Reset org limits

`POST /v1/orgs/{id}/limits/reset` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `org:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization id |

### `set_app_limits`

Budget and caps for one application (LiteLLM team budget).

`PUT /v1/apps/{app_id}/limits` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `app:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | yes | Application id |
| `allowed_models` | array of string | no |  |
| `budget_duration` | string | no |  |
| `max_budget_usd` | number | no |  |
| `max_parallel_requests` | integer | no |  |
| `metadata` | any | no |  |
| `rpm_limit` | integer | no |  |
| `soft_budget_usd` | number | no |  |

### `set_key_limits`

Set the key's budget window, soft budget, model allowlist, rpm and parallel caps. Independent of the key's lifetime `token_quota`; both apply.

`PUT /v1/keys/{id}/limits` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `key:write:own`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | API key id |
| `allowed_models` | array of string | no |  |
| `budget_duration` | string | no |  |
| `max_budget_usd` | number | no |  |
| `max_parallel_requests` | integer | no |  |
| `metadata` | any | no |  |
| `rpm_limit` | integer | no |  |
| `soft_budget_usd` | number | no |  |

### `set_member_limits`

A member's budget inside the org, covering their session generations and every key they own.

`PUT /v1/orgs/{id}/members/{user_id}/limits` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `member:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization id |
| `user_id` | string | yes | Member user id |
| `allowed_models` | array of string | no |  |
| `budget_duration` | string | no |  |
| `max_budget_usd` | number | no |  |
| `max_parallel_requests` | integer | no |  |
| `metadata` | any | no |  |
| `rpm_limit` | integer | no |  |
| `soft_budget_usd` | number | no |  |

### `set_org_limits`

Budget and caps shared by everything in the org.

`PUT /v1/orgs/{id}/limits` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `org:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization id |
| `allowed_models` | array of string | no |  |
| `budget_duration` | string | no |  |
| `max_budget_usd` | number | no |  |
| `max_parallel_requests` | integer | no |  |
| `metadata` | any | no |  |
| `rpm_limit` | integer | no |  |
| `soft_budget_usd` | number | no |  |

### `block_end_user`

Refuse this end user's requests (403 `end_user_blocked`).

`POST /v1/end-users/{end_user_id}/block` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `org:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `end_user_id` | string | yes | End user id |
| `org_id` | string | no | Platform admin only: act on another org. |

### `create_end_user`

Register an end user ahead of its first request, optionally with limits.

`POST /v1/end-users` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `org:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes |  |
| `alias` | string | no |  |
| `blocked` | boolean | no |  |
| `limits` | object | no | Optional limits to set in the same call. |
| `metadata` | any | no |  |
| `org_id` | string | no | Platform admin only: act on another org. |

### `delete_end_user`

Remove the end user and its limits. Its spend history stays in the request logs.

`DELETE /v1/end-users/{end_user_id}` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `org:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `end_user_id` | string | yes | End user id |
| `org_id` | string | no | Platform admin only: act on another org. |

### `delete_end_user_limits`

Delete end user limits

`DELETE /v1/end-users/{end_user_id}/limits` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `org:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `end_user_id` | string | yes | End user id |
| `org_id` | string | no | Platform admin only: act on another org. |

### `get_end_user`

Get end user

`GET /v1/end-users/{end_user_id}` · on `/admin/mcp` · needs org read access (`read` or `admin` scope, or a member role with `org:read`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `end_user_id` | string | yes | End user id |
| `org_id` | string | no | Platform admin only: act on another org. |

### `get_end_user_limits`

Get end user limits

`GET /v1/end-users/{end_user_id}/limits` · on `/admin/mcp` · needs org read access (`read` or `admin` scope, or a member role with `org:read`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `end_user_id` | string | yes | End user id |
| `org_id` | string | no | Platform admin only: act on another org. |

### `list_end_users`

End users seen in, or created for, the organization.

`GET /v1/end-users` · on `/admin/mcp` · needs org read access (`read` or `admin` scope, or a member role with `org:read`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `org_id` | string | no | Platform admin only: act on another org. |

### `reset_end_user_limits`

Reset end user limits

`POST /v1/end-users/{end_user_id}/limits/reset` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `org:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `end_user_id` | string | yes | End user id |
| `org_id` | string | no | Platform admin only: act on another org. |

### `set_end_user_limits`

An end user's budget and caps. Registers the end user if it was never seen.

`PUT /v1/end-users/{end_user_id}/limits` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `org:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `end_user_id` | string | yes | End user id |
| `allowed_models` | array of string | no |  |
| `budget_duration` | string | no |  |
| `max_budget_usd` | number | no |  |
| `max_parallel_requests` | integer | no |  |
| `metadata` | any | no |  |
| `org_id` | string | no | Platform admin only: act on another org. |
| `rpm_limit` | integer | no |  |
| `soft_budget_usd` | number | no |  |

### `unblock_end_user`

Unblock end user

`POST /v1/end-users/{end_user_id}/unblock` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `org:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `end_user_id` | string | yes | End user id |
| `org_id` | string | no | Platform admin only: act on another org. |

### `update_end_user`

Change alias, blocked or metadata.

`PATCH /v1/end-users/{end_user_id}` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `org:write`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `end_user_id` | string | yes | End user id |
| `alias` | string | no |  |
| `blocked` | boolean | no |  |
| `metadata` | any | no |  |
| `org_id` | string | no | Platform admin only: act on another org. |

### `create_gateway_model`

Add a model at runtime (LiteLLM `/model/new`).

The body is a full model schema, the same shape as a `models/*.yaml` row, and passes the same validation. The vendor model called is the part of the id after `<provider>/` (or the provider's `model_mapping`).

`POST /v1/admin/models` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

| Argument | Type | Required | Description |
|---|---|---|---|
| `capabilities` | object | yes |  |
| `display_name` | string | yes |  |
| `id` | string | yes |  |
| `media_type` | one of `image`, `video`, `model3d` | yes |  |
| `pricing` | object | yes |  |
| `prompt` | object | yes | How a model treats the request's `prompt`. |
| `provider` | string | yes |  |
| `deprecated_at` | string | no | When the vendor deprecated the model (`YYYY-MM-DD`); it still serves it . |
| `description` | string | no |  |
| `docs_url` | string | no | The vendor's own API reference page for the endpoint this model calls — the page to re-read when a field mapping is questioned. |
| `extra_allowlist` | array of string | no |  |
| `extra_params` | object | no | The vendor's type for an `extra_allowlist` key, by key: `bool`, `int`, `float`, `string` or `string_array`, with its bounds or values when they are known. |
| `litegen_params` | object | no | Request fields litegen applies to this model itself, beyond what its vendor takes, each with the bounds litegen holds it to and in the same `ParamSpec` shape as `params`: on every 3D model `ground`,… |
| `native_orientation` | object | no | 3D only: the axes the vendor builds its meshes along, declared once a run has shown them. |
| `params` | object | no |  |
| `preserves_unmasked` | one of `exact`, `similar`, `unspecified` | no | Image edits: what the vendor promises about pixels outside the edit area, in its own words. |
| `ref_inputs` | object | no |  |
| `replaced_by` | string | no | The catalog model to move to. |
| `retires_at` | string | no | The vendor's announced shutdown date (`YYYY-MM-DD`). |
| `status` | one of `active`, `deprecated`, `retired` | no | Derived from the dates above when the model is served. |
| `tags` | array of string | no |  |
| `task` | one of `generate`, `rig`, `animate`, `texture`, `remesh`, `segment`, `multiview`, `background_swap`, … | no | What the model does: `generate`, or an operation on an existing asset such as `rig` or `animate`. |

### `delete_gateway_model`

Remove a runtime model (LiteLLM `/model/delete`).

`DELETE /v1/admin/models/{id}` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Model id (may contain slashes) may contain '/' (send it unescaped). |

### `delete_gateway_provider`

Drop the runtime config; the provider reverts to its env/YAML config, or goes out of service if it has none.

`DELETE /v1/admin/providers/{name}` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

| Argument | Type | Required | Description |
|---|---|---|---|
| `name` | string | yes | Provider adapter name, e.g. |

### `delete_gateway_routes`

Drop the runtime routes and go back to litegen.yaml's.

`DELETE /v1/admin/routes` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

No arguments.

### `get_gateway_model`

Get gateway model

`GET /v1/admin/models/{id}` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Model id (may contain slashes) may contain '/' (send it unescaped). |

### `get_gateway_provider`

Get gateway provider

`GET /v1/admin/providers/{name}` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

| Argument | Type | Required | Description |
|---|---|---|---|
| `name` | string | yes | Provider adapter name, e.g. |

### `get_gateway_routes`

Model routes in effect (fallbacks, load balancing, caching).

`GET /v1/admin/routes` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

No arguments.

### `get_gateway_settings`

Get gateway settings

`GET /v1/admin/settings` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

No arguments.

### `import_provider_keys`

Set providers up with the API keys in a file on LiteGen's server, without the keys passing through this conversation: LiteGen reads the file, encrypts the keys into its database, and answers with provider names, variable names and each key's last four characters. Prefer it to pasting a key into set_gateway_provider. Only files the operator listed in provider_key_files can be read; leave file out when only one is listed. Start with dry_run: true, show the user what would change, then import. A key already stored is kept unless overwrite is true. If a variable's name doesn't say whose key it is, map it with variables.

`POST /v1/admin/providers/import-keys` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

| Argument | Type | Required | Description |
|---|---|---|---|
| `check` | boolean | no | Show each key to its vendor first, on a dry run too, with a request that costs nothing, and don't store one the vendor refuses. |
| `dry_run` | boolean | no | Say what an import would do, and store nothing. |
| `file` | string | no | The file to read, on the server's own disk: one the operator listed in `provider_key_files`, or one in a directory listed there. |
| `overwrite` | boolean | no | Replace a different key that is already stored. |
| `providers` | array of string | no | Import only these providers' keys. |
| `variables` | object | no | Whose key a variable of the file holds, when its name doesn't say: `{"MY_IMAGE_KEY": "fal"}`, or `"bedrock.key_id"` and `"bedrock.key_secret"` for a key pair. |

### `list_gateway_models`

Every model (catalog and runtime, enabled or not).

`GET /v1/admin/models` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

No arguments.

### `list_gateway_providers`

Every provider adapter with its effective config. Secrets are masked. A config stored for a provider this version no longer has is listed too, with no `modalities`, so it can be deleted.

`GET /v1/admin/providers` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

No arguments.

### `replace_gateway_model`

Replace a runtime model's schema (LiteLLM `/model/update`).

`PUT /v1/admin/models/{id}` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

| Argument | Type | Required | Description |
|---|---|---|---|
| `body` | object | yes |  |
| `id` | string | yes | Model id (may contain slashes) may contain '/' (send it unescaped). |

### `revoke_gateway_links`

end every link litegen signed, gateway-wide.

`POST /v1/admin/revoke-links` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

No arguments.

### `set_gateway_provider`

Set a provider's keys, api_base, model mapping, headers, options or enabled flag at runtime. Secret fields left out keep their stored value; every unset field falls back to env/YAML. In-flight jobs finish on the instance they started with. To change some fields and keep the rest, use PATCH.

`PUT /v1/admin/providers/{name}` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

| Argument | Type | Required | Description |
|---|---|---|---|
| `name` | string | yes | Provider adapter name, e.g. |
| `api_base` | string | no |  |
| `api_key` | string | no |  |
| `api_keys` | string | no |  |
| `credentials_extra` | object | no | What the vendor needs to know beside the key, by name: Alibaba's `workspace_id`. |
| `enabled` | boolean | no | False takes the provider out of service until re-enabled. |
| `extra_headers` | object | no |  |
| `key_id` | string | no |  |
| `key_secret` | string | no |  |
| `model_mapping` | object | no |  |
| `options` | any | no |  |
| `region` | string | no |  |

### `set_gateway_routes`

Replace every model route at runtime. Order matters: the first route whose pattern matches a model wins.

`PUT /v1/admin/routes` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

| Argument | Type | Required | Description |
|---|---|---|---|
| `routes` | array of object | yes |  |
| `source` | string | no | `config` while the routes come from litegen.yaml, `runtime` once replaced through the API. |

### `set_gateway_settings`

Replace the gateway settings (markup, budget alert webhook, default end-user budget). An omitted field is cleared, except `encrypt_provider_credentials`, which keeps its stored value.

`PUT /v1/admin/settings` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

| Argument | Type | Required | Description |
|---|---|---|---|
| `alert_webhook_url` | string | no | URL that receives budget alerts (soft budget crossed, hard budget hit). |
| `cache_charge_hits` | boolean | no | Whether a cache hit is charged the cached answer's price (default true). |
| `cache_enabled` | boolean | no | Whether image answers are cached. |
| `cache_max_bytes` | integer | no | About how much memory the cached answers may take on each replica, in bytes, 1048576 to 68719476736. |
| `cache_max_items` | integer | no | How many answers the cache holds, 1 to 1000000. |
| `cache_ttl_seconds` | integer | no | How long a cached answer lives, 1 to 604800 s. |
| `circuit_breaker_open_for_seconds` | integer | no | Seconds an open breaker stays open, 1 to 3600. |
| `circuit_breaker_threshold` | integer | no | Consecutive failures that open a provider's breaker, 1 to 1000. |
| `cost_markup_percent` | number | no | Percent added on top of provider cost when billing. |
| `default_end_user_budget_duration` | string | no | Window for that default end-user budget. |
| `default_end_user_max_budget_usd` | number | no | Default hard budget (USD) for an end user with no limits of its own. |
| `encrypt_provider_credentials` | boolean | no | Encrypt the credentials inside runtime provider configs at rest (the keys are always encrypted): each `extra_headers` value, and the user info of `api_base` and of the URLs in `options`, are stored… |
| `retry_backoff_ms` | integer | no | The longest first wait before a retry, 0 to 60000 ms. |
| `retry_max_backoff_ms` | integer | no | The longest any wait may be, up to 60000 ms. |
| `retry_max_retries` | integer | no | Tries after the first for a retryable vendor error, 0 to 5. |
| `storage_access_keep_outputs` | boolean | no | Whether litegen keeps a copy of each output. |
| `storage_access_mode` | one of `public`, `signed`, `private` | no | How stored outputs are handed out, unless an app says otherwise. |
| `storage_access_owner_scope` | one of `key`, `app`, `org` | no | Which keys may open a stored output. |
| `storage_access_retention_days` | integer | no | Days after which kept files are deleted, 0 to 36500 (0: until deleted). |
| `storage_access_signed_links` | one of `store`, `litegen` | no | Who signs a signed link: `store` or `litegen`. |
| `storage_access_signed_url_ttl_seconds` | integer | no | How long a signed link works, 60 to 604800 seconds. |
| `vendor_timeout_seconds` | integer | no | Seconds one vendor call may take, 5 to 3600. |

### `update_gateway_model`

Enable or disable any model platform-wide (LiteLLM `/model/block`). Disabled models disappear from `/v1/models` and generation requests for them answer 404 `model_not_found`.

`PATCH /v1/admin/models/{id}` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

| Argument | Type | Required | Description |
|---|---|---|---|
| `disabled` | boolean | yes |  |
| `id` | string | yes | Model id (may contain slashes) may contain '/' (send it unescaped). |

### `update_gateway_provider`

Change some of a provider's runtime config and keep the rest. A field sent is set, `null` clears it (it falls back to env/YAML), and a field left out keeps its stored value. A key left out or `null` keeps its stored value, and one sent as `""` removes it (the env/YAML key applies again). A map (`model_mapping`, `extra_headers`, `credentials_extra`) or `options` sent replaces the stored one whole. In-flight jobs finish on the instance they started with.

`PATCH /v1/admin/providers/{name}` · on `/admin/mcp` · needs the platform admin (single-tenant: owners, admins and `admin` keys)

| Argument | Type | Required | Description |
|---|---|---|---|
| `name` | string | yes | Provider adapter name, e.g. |
| `api_base` | string | no |  |
| `api_key` | string | no |  |
| `api_keys` | string | no |  |
| `credentials_extra` | object | no | What the vendor needs to know beside the key, by name: Alibaba's `workspace_id`. |
| `enabled` | boolean | no | False takes the provider out of service until re-enabled. |
| `extra_headers` | object | no |  |
| `key_id` | string | no |  |
| `key_secret` | string | no |  |
| `model_mapping` | object | no |  |
| `options` | any | no |  |
| `region` | string | no |  |

### `block_api_key`

Refuse every request made with this key until unblocked.

`POST /v1/keys/{id}/block` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `key:write:own`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | API key id |

### `create_api_key`

Create a new API key.

`POST /v1/keys` · on `/admin/mcp` · needs the `admin` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `name` | string | yes |  |
| `expires_at` | string | no | Optional expiry; after this instant the key is rejected at auth. |
| `rpm_limit` | integer | no | Requests-per-minute cap, at least 1 (`400 invalid_limits` for 0: to stop a key, block it); None = unlimited. |
| `scopes` | string | no | CSV of scopes (default: "generate,read"). |
| `token_quota` | number | no | USD budget cap; None = unlimited. |
| `webhook_url` | string | no | Webhook URL for async callbacks; `""` or none sets no webhook. |

### `get_api_key`

Get a single API key by ID.

`GET /v1/keys/{id}` · on `/admin/mcp` · needs the `admin` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | API key ID |

### `list_api_keys`

List API keys.

`GET /v1/keys` · on `/admin/mcp` · needs the `admin` scope

No arguments.

### `list_webhook_deliveries`

List webhook deliveries for a key (admin scope).

`GET /v1/keys/{id}/webhook-deliveries` · on `/admin/mcp` · needs the `admin` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | API key ID |
| `page` | integer | no | Page number (default 1) |
| `per_page` | integer | no | Items per page (default 50) |

### `redeliver_webhook_delivery`

Send one of the key's webhook deliveries again.

`POST /v1/keys/{id}/webhook-deliveries/{delivery_id}/redeliver` · on `/admin/mcp` · needs the `admin` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `delivery_id` | string | yes | The delivery's id, `whd-` and a UUID: `delivery_id` in the list of the key's webhook deliveries |
| `id` | string | yes | API key ID |

### `revoke_api_key`

Revoke an API key.

`DELETE /v1/keys/{id}` · on `/admin/mcp` · needs the `admin` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | API key ID |

### `rotate_api_key`

Issue a new secret for an existing key in place. Keeps the same row id and all settings; the new `sk_live_` secret is returned once.

`POST /v1/keys/{id}/rotate` · on `/admin/mcp` · needs the `admin` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | API key ID |

### `test_api_key_webhook`

Fire one synthetic webhook and return the result.

`POST /v1/keys/{id}/test-webhook` · on `/admin/mcp` · needs the `admin` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | API key ID |

### `unblock_api_key`

Unblock API key

`POST /v1/keys/{id}/unblock` · on `/admin/mcp` · needs org write access (`admin` scope, or a member role with `key:write:own`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | API key id |

### `update_api_key`

Update an API key's quota/rpm/scopes/etc.

`PATCH /v1/keys/{id}` · on `/admin/mcp` · needs the `admin` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | API key ID |
| `expires_at` | string | no | When the key stops working; `null` removes the expiry (it never expires). |
| `is_active` | boolean | no |  |
| `name` | string | no |  |
| `rpm_limit` | integer | no | Requests-per-minute cap, at least 1 (`400 invalid_limits` for 0: to stop a key, block it); `null` removes it (no limit). |
| `scopes` | string | no | Replace the key's scopes: the same values and the same privilege check as on create (an unknown scope is a 400, one the caller may not grant a 403). |
| `token_quota` | number | no | USD budget cap; `null` removes it (no cap). |
| `webhook_url` | string | no | The key's webhook URL, held to the same address rules as on create; `null` or `""` removes it (the key then shows `webhook_url: null`). |

### `get_request_log_artifact`

Retrieve the stored artifact for a request log.

`GET /v1/logs/{id}/artifact` · on `/admin/mcp` · needs the `read` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Request log / generation ID |

### `get_usage_stats`

Get aggregate usage statistics.

`metadata.<key>=<value>` (repeatable) narrows them to the requests whose `metadata` holds every pair: spend per project, per asset.

`GET /v1/stats` · on `/admin/mcp` · needs the `read` scope

No arguments.

### `list_request_logs`

Paginated + filtered request logs. Supports `?format=csv`.

`metadata.<key>=<value>` (repeatable) keeps the requests whose `metadata` holds every pair.

`GET /v1/logs` · on `/admin/mcp` · needs the `read` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `page` | integer | no | Page number |
| `per_page` | integer | no | Items per page |

### `invite_member`

Invite a member to this org (requires member:invite).

`POST /v1/orgs/{id}/members` · on `/admin/mcp` · needs a signed-in member with `member:invite`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `email` | string | yes |  |
| `id` | string | yes | Organization ID |
| `role` | one of `owner`, `admin`, `member`, `viewer` | yes |  |

### `list_invitations`

List an org's pending invitations (requires member:invite).

`GET /v1/orgs/{id}/invitations` · on `/admin/mcp` · needs a signed-in member with `member:invite`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization ID |

### `list_members`

List org members (requires member:read membership).

`GET /v1/orgs/{id}/members` · on `/admin/mcp` · needs a signed-in member with `member:read`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization ID |

### `remove_member`

Remove a member (requires member:remove).

`DELETE /v1/orgs/{id}/members/{user_id}` · on `/admin/mcp` · needs a signed-in member with `member:remove`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization ID |
| `user_id` | string | yes | Member user ID |

### `revoke_invitation`

Revoke an invitation (requires invitation:revoke).

`DELETE /v1/orgs/{id}/invitations/{invitation_id}` · on `/admin/mcp` · needs a signed-in member with `invitation:revoke`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization ID |
| `invitation_id` | string | yes | Invitation ID |

### `update_member`

Change a member's role (requires member:write).

`PATCH /v1/orgs/{id}/members/{user_id}` · on `/admin/mcp` · needs a signed-in member with `member:write`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization ID |
| `role` | one of `owner`, `admin`, `member`, `viewer` | yes |  |
| `user_id` | string | yes | Member user ID |

### `delete_org`

Delete an organization (requires org:delete membership).

`DELETE /v1/orgs/{id}` · on `/admin/mcp` · needs a signed-in member with `org:delete`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization ID |

### `delete_org_provider_credential`

Delete a credential for an org (provider_cred:delete).

`DELETE /v1/orgs/{org_id}/provider-credentials/{provider}` · on `/admin/mcp` · needs a signed-in member with `provider_cred:delete`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `org_id` | string | yes | Organization ID |
| `provider` | string | yes | Provider name |

### `get_org`

Get an organization (requires org:read membership).

`GET /v1/orgs/{id}` · on `/admin/mcp` · needs a signed-in member with `org:read`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization ID |

### `get_org_allowed_models`

The org's model pool (org read).

`GET /v1/orgs/{id}/allowed-models` · on `/admin/mcp` · needs a signed-in member with `org:read`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization ID |

### `list_org_provider_credentials`

List BYO credentials for an org (provider_cred:read). Never returns plaintext — only `ProviderCredentialInfo`.

`GET /v1/orgs/{org_id}/provider-credentials` · on `/admin/mcp` · needs a signed-in member with `provider_cred:read`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `org_id` | string | yes | Organization ID |

### `list_orgs`

List the orgs the caller belongs to (any session user).

`GET /v1/orgs` · on `/admin/mcp` · needs a signed-in user

No arguments.

### `set_org_allowed_models`

Replace the org's model pool (org write).

`PUT /v1/orgs/{id}/allowed-models` · on `/admin/mcp` · needs a signed-in member with `org:write`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization ID |
| `models` | array of string | yes |  |

### `set_org_provider_credential`

Store a BYO credential for an org (provider_cred:write). Encrypts the credential JSON; returns `ProviderCredentialInfo` (no plaintext).

`POST /v1/orgs/{org_id}/provider-credentials` · on `/admin/mcp` · needs a signed-in member with `provider_cred:write`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `credentials` | any | yes | The provider's secret fields, e.g. |
| `org_id` | string | yes | Organization ID |
| `provider` | string | yes |  |

### `transfer_org_ownership`

Transfer ownership (requires org:transfer_owner).

`POST /v1/orgs/{id}/transfer-owner` · on `/admin/mcp` · needs a signed-in member with `org:transfer_owner`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization ID |
| `new_owner_user_id` | string | yes |  |

### `update_org`

Rename an organization (requires org:write membership).

`PATCH /v1/orgs/{id}` · on `/admin/mcp` · needs a signed-in member with `org:write`, or the platform admin

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | Organization ID |
| `name` | string | yes |  |

### `get_spend_report`

Spend and request counts grouped by one dimension.

`GET /v1/spend/report` · on `/admin/mcp` · needs org read access (`read` or `admin` scope, or a member role with `org:read`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | no |  |
| `end_user` | string | no |  |
| `from` | string | no | Inclusive lower bound: RFC 3339 timestamp or `YYYY-MM-DD`. |
| `group_by` | string | no | day \| model \| provider \| media_type \| status \| org \| app \| key \| user \| end_user \| tag (report only; default day) |
| `key_id` | string | no |  |
| `model` | string | no |  |
| `org_id` | string | no | Platform admin only: another org. |
| `page` | integer | no | Spend logs only (default 1). |
| `per_page` | integer | no | Spend logs only (default 50, max 500). |
| `provider` | string | no |  |
| `tag` | string | no |  |
| `to` | string | no | Inclusive upper bound: RFC 3339 timestamp or `YYYY-MM-DD` (the whole day). |
| `user_id` | string | no |  |

### `list_spend_logs`

Attributed request log (key, user, end user, tags), newest first.

`GET /v1/spend/logs` · on `/admin/mcp` · needs org read access (`read` or `admin` scope, or a member role with `org:read`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `app_id` | string | no |  |
| `end_user` | string | no |  |
| `from` | string | no | Inclusive lower bound: RFC 3339 timestamp or `YYYY-MM-DD`. |
| `group_by` | string | no | day \| model \| provider \| media_type \| status \| org \| app \| key \| user \| end_user \| tag (report only; default day) |
| `key_id` | string | no |  |
| `model` | string | no |  |
| `org_id` | string | no | Platform admin only: another org. |
| `page` | integer | no | Spend logs only (default 1). |
| `per_page` | integer | no | Spend logs only (default 50, max 500). |
| `provider` | string | no |  |
| `tag` | string | no |  |
| `to` | string | no | Inclusive upper bound: RFC 3339 timestamp or `YYYY-MM-DD` (the whole day). |
| `user_id` | string | no |  |

### `clear_cache`

Clear the generation cache.

`DELETE /v1/cache` · on `/admin/mcp` · needs the `admin` scope

No arguments.

### `get_provider_health`

Health check for all providers.

Checks each provider configured with the gateway's own keys, side by side, and reports what each vendor answered. It reads the deployment's own state, so it takes the master key, or, in single-tenant mode, the `read` scope in the deployment's org.

`GET /health` · on `/admin/mcp` · needs the platform admin (single-tenant: the `read` scope in the deployment's org)

No arguments.

### `delete_user`

Soft-delete (deactivate) a user (requires user:delete:any).

`DELETE /v1/users/{id}` · on `/admin/mcp` · needs the platform admin (single-tenant: a user with `user:delete:any`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | User ID |

### `invite_user`

Invite a user (requires invitation:send).

`POST /v1/users` · on `/admin/mcp` · needs a signed-in user with `invitation:send` (single-tenant: also the platform admin)

| Argument | Type | Required | Description |
|---|---|---|---|
| `email` | string | yes |  |
| `role` | one of `owner`, `admin`, `member`, `viewer` | yes |  |

### `list_users`

List all users (requires user:read:any).

`GET /v1/users` · on `/admin/mcp` · needs the platform admin (single-tenant: a user with `user:read:any`)

No arguments.

### `transfer_platform_ownership`

Transfer ownership to another user (Owner only).

`POST /v1/users/transfer-owner` · on `/admin/mcp` · needs the platform admin (single-tenant: a user with `system:transfer_owner`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `new_owner_id` | string | yes |  |

### `update_user`

Update user role or active status (requires user:write:any).

`PATCH /v1/users/{id}` · on `/admin/mcp` · needs the platform admin (single-tenant: a user with `user:write:any`)

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | User ID |
| `is_active` | boolean | no |  |
| `role` | one of `owner`, `admin`, `member`, `viewer` | no |  |

### `list_connected_apps`

The apps you signed in to LiteGen with OAuth (Claude, ChatGPT and others): the endpoint and scopes each may use, and when it last called.

`GET /v1/oauth/grants` · on `/admin/mcp` · needs a signed-in user

| Argument | Type | Required | Description |
|---|---|---|---|
| `user_id` | string | no | Platform admin only: whose connected apps to list. |

### `revoke_connected_app`

Disconnect an app you signed in with OAuth: its tokens stop working at once. Revoking the app you are using ends this session.

`DELETE /v1/oauth/grants/{id}` · on `/admin/mcp` · needs a signed-in user

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | The connected app's grant id |

### `wait_for_generation`

Wait for a video, 3D or other generation to finish, up to timeout_seconds (default 45, max 230). Returns the final result, or the current progress if it is still running; then call it again.

polls the job's status route · on `/mcp` · needs the `generate` or `read` scope

| Argument | Type | Required | Description |
|---|---|---|---|
| `id` | string | yes | The job id generate_video, generate_3d_model or another generation returned. |
| `timeout_seconds` | integer | no | How long to wait before returning the job's current state. |


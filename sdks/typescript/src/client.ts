import type { components } from "./generated/schema";
import { LiteGenAPIError, LiteGenConnectionError, LiteGenError, LiteGenTimeoutError } from "./errors";
import {
  lastUpdate,
  MODEL3D_KIND,
  pollWithin,
  withModel3dDefaults,
  type WaitForCompletionOptions,
} from "./polling";
import { newIdempotencyKey, pauseBeforeRetry, pauseWhileRunning, READ_RETRIES, sleep } from "./waits";

type Schemas = components["schemas"];
type ImageRequest = Schemas["ImageGenerationRequest"];
type ImageResponse = Schemas["ImageGenerationResponse"];
type SegmentRequest = Schemas["ImageSegmentationRequest"];
type SegmentResponse = Schemas["ImageSegmentationResponse"];
type VideoRequest = Schemas["VideoGenerationRequest"];
type VideoResponse = Schemas["VideoGenerationResponse"];
type Model3dRequest = Schemas["Model3dGenerationRequest"];
type Model3dResponse = Schemas["Model3dGenerationResponse"];
type CostEstimate = Schemas["CostEstimate"];
type ModelInfo = Schemas["ModelInfo"];
type ModelSchema = Schemas["ModelSchema"];
type ModelListResponse = Schemas["ModelListResponse"];
type HealthResponse = Schemas["HealthResponse"];
type LivenessResponse = Schemas["LivenessResponse"];
type ReadinessResponse = Schemas["ReadinessResponse"];
type ProxyStats = Schemas["ProxyStats"];
type RequestLog = Schemas["RequestLog"];
type ApiKeyInfo = Schemas["ApiKeyInfo"];
type ApiKeyDetail = Schemas["ApiKeyDetail"];
type ApiKeyCreatedResponse = Schemas["ApiKeyCreatedResponse"];
type RotatedKeyResponse = Schemas["RotatedKeyResponse"];
type RevokeKeyResponse = Schemas["RevokeKeyResponse"];
type CacheClearedResponse = Schemas["CacheClearedResponse"];
// Auth + user types
type SignupRequest = Schemas["SignupRequest"];
type LoginRequest = Schemas["LoginRequest"];
type AuthResponse = Schemas["AuthResponse"];
type MeResponse = Schemas["MeResponse"];
type CsrfResponse = Schemas["CsrfResponse"];
/** Public auth-method discovery (`GET /v1/auth/config`). */
export type AuthConfigResponse = Schemas["AuthConfigResponse"];
/** One file litegen kept for a generation; see `generations.assets`. */
export type GenerationAsset = Schemas["GenerationAsset"];
/** `GET /v1/generations/{id}/assets`. */
export type GenerationAssetList = Schemas["GenerationAssetList"];
type PasswordResetRequestBody = Schemas["PasswordResetRequestBody"];
type PasswordResetConfirmBody = Schemas["PasswordResetConfirmBody"];
type InvitationView = Schemas["InvitationView"];
type AcceptInvitationRequest = Schemas["AcceptInvitationRequest"];
type InviteRequest = Schemas["InviteRequest"];
type InviteResponse = Schemas["InviteResponse"];
type PasswordResetLink = Schemas["PasswordResetLink"];
type PendingInvitation = Schemas["PendingInvitation"];
type WebhookDeliveryState = Schemas["WebhookDeliveryState"];
type PublicUser = Schemas["PublicUser"];
type PatchUserRequest = Schemas["PatchUserRequest"];
type TransferOwnerRequest = Schemas["TransferOwnerRequest"];
type AccountUser = Schemas["AccountUser"];
type PatchAccountRequest = Schemas["PatchAccountRequest"];
type SessionInfo = Schemas["SessionInfo"];
// MCP OAuth consent
export type OAuthRequestView = Schemas["OAuthRequestView"];
export type ApproveOAuthRequest = Schemas["ApproveOAuthRequest"];
export type OAuthRedirect = Schemas["OAuthRedirect"];
export type ConnectedApp = Schemas["ConnectedApp"];
export type RevokedGrant = Schemas["RevokedGrant"];
// Tenancy (orgs / apps / members / provider credentials)
type OrgView = Schemas["OrgView"];
type OrgSummary = Schemas["OrgSummary"];
type MemberView = Schemas["MemberView"];
type Application = Schemas["Application"];
type ListedApplication = Schemas["ListedApplication"];
type ProviderCredentialInfo = Schemas["ProviderCredentialInfo"];
type AppStorageInfo = Schemas["AppStorageInfo"];
type PutAppStorageRequest = Schemas["PutAppStorageRequest"];
type AppAccessSettings = Schemas["AppAccessSettings"];
type LinksRevoked = Schemas["LinksRevoked"];
type PutAppAccessRequest = Schemas["PutAppAccessRequest"];
type CreateOrgRequest = Schemas["CreateOrgRequest"];
type UpdateOrgRequest = Schemas["UpdateOrgRequest"];
type CreateAppRequest = Schemas["CreateAppRequest"];
type UpdateAppRequest = Schemas["UpdateAppRequest"];
type AddMemberRequest = Schemas["AddMemberRequest"];
type UpdateMemberRequest = Schemas["UpdateMemberRequest"];
type OrgTransferOwnerRequest = Schemas["OrgTransferOwnerRequest"];
type CreateProviderCredentialRequest = Schemas["CreateProviderCredentialRequest"];
// Management (budgets/limits, end users, spend, gateway admin)
type EntityLimits = Schemas["EntityLimits"];
type LimitsInput = Schemas["LimitsInput"];
type LimitsListResponse = Schemas["LimitsListResponse"];
type EntityType = Schemas["EntityType"];
type OrgCapView = Schemas["OrgCapView"];
type KeyActiveResponse = Schemas["KeyActiveResponse"];
type DeletedResponse = Schemas["DeletedResponse"];
type EndUserView = Schemas["EndUserView"];
type EndUserListResponse = Schemas["EndUserListResponse"];
type CreateEndUserRequest = Schemas["CreateEndUserRequest"];
type UpdateEndUserRequest = Schemas["UpdateEndUserRequest"];
type SpendGroupBy = Schemas["SpendGroupBy"];
type SpendReportResponse = Schemas["SpendReportResponse"];
type SpendLogsResponse = Schemas["SpendLogsResponse"];
type SpendLogEntry = Schemas["SpendLogEntry"];
type AdminModelView = Schemas["AdminModelView"];
type AdminModelListResponse = Schemas["AdminModelListResponse"];
type ProviderConfigView = Schemas["ProviderConfigView"];
type ProviderConfigListResponse = Schemas["ProviderConfigListResponse"];
type PutProviderConfigRequest = Schemas["PutProviderConfigRequest"];
type PatchProviderConfigRequest = Schemas["PatchProviderConfigRequest"];
type ImportProviderKeysRequest = Schemas["ImportProviderKeysRequest"];
type Upload = Schemas["Upload"];
type UploadLink = Schemas["UploadLink"];
type ImportProviderKeysResponse = Schemas["ImportProviderKeysResponse"];
type RoutesDocument = Schemas["RoutesDocument"];
type RouteSpec = Schemas["RouteSpec"];
type GatewaySettings = Schemas["GatewaySettings"];
type GatewaySettingsView = Schemas["GatewaySettingsView"];

/** The models an organization allows: its pool. */
export interface OrgAllowedModels {
  /** `all`: every model, those added later included. `select`: only `models`, so none while it is empty. */
  mode: 'all' | 'select';
  models: string[];
}

export interface AppModelAccess {
  mode: 'all' | 'select';
  models: string[];
}

export interface SetOrgAllowedModelsRequest {
  /**
   * Left out, an empty `models` allows every model and any other allows only
   * its own. `select` with an empty `models` allows none, on a gateway of this
   * release: an older one doesn't know `mode`, and allows every model.
   */
  mode?: 'all' | 'select';
  /** Needed unless `mode` is `all`. */
  models?: string[];
}

export interface SetAppModelAccessRequest {
  mode: 'all' | 'select';
  models?: string[];
}

interface PaginatedLogs {
  data: RequestLog[];
  total: number;
  page: number;
  per_page: number;
  total_pages: number;
}

// ─── Types not yet in generated schema ──────────────────────────────────────

export interface AuditLogEntry {
  id: string;
  /**
   * The account behind it: the person signed in, or the owner of the key that
   * acted, whatever their address is by now. Null for the master key, for a key
   * of the organization's own and for litegen itself.
   */
  actor_user_id?: string | null;
  actor_key_id: string | null;
  actor_label: string;
  action: string;
  target_type: string;
  target_id: string;
  before_json: string | null;
  after_json: string | null;
  created_at: string;
  /**
   * The organization this entry is filed under: the one whose object the
   * action changed, else the one the caller acted in. Absent for an entry
   * filed under no org (in hosted mode, the master key's changes to the
   * gateway and to accounts, and an account change by a person who belongs to
   * no org); only the master key reads those.
   */
  org_id?: string | null;
  /** In a list, what isn't here because it is over 16 KiB: `before_json` or `after_json`. `audit.get` has it. */
  left_out?: string[];
}

/** Who a key is, and what it may do (`keys.current`). */
export type KeyIdentity = Schemas["KeyIdentity"];

/** What a vendor says of a key that is stored (`admin.providers.check`, `orgs.providerCredentials.check`). */
export type StoredKeyCheck = Schemas["StoredKeyCheck"];

export interface PaginatedResponse<T> {
  data: T[];
  total: number;
  page: number;
  per_page: number;
  total_pages: number;
}

/**
 * One page of a list when awaited, and every row from that page on when gone
 * through, each once, with the pages fetched as they are needed:
 *
 * ```ts
 * const { data, total } = await client.generations.list({ per_page: 100 });
 * for await (const generation of client.generations.list({ per_page: 100 })) { ... }
 * ```
 */
export type PagedList<T, Page = PaginatedResponse<T>> = Promise<Page> & AsyncIterable<T>;

/**
 * A DB-backed generation row (image, video, or 3D model). Mirrors the backend
 * `Generation` struct in litegen-core (`src/types/mod.rs`) exactly — field names
 * and nullability match the serialized JSON. The real failure reason is
 * `error_message` (there is no `error` field), and there is no `request_body`.
 */
export interface Generation {
  /** Locally-minted ID (e.g. "litegen-vid-<uuid>"). */
  id: string;
  /** API key that submitted this generation; null when the master key was used. */
  key_id: string | null;
  model: string;
  provider: string;
  /** "image" | "video" | "model3d". */
  media_type: string;
  status: "pending" | "processing" | "completed" | "failed" | "cancelled";
  /** Progress percentage (0–100). */
  progress: number;
  /** Provider-assigned job ID used for polling. */
  provider_job_id?: string | null;
  /** Final result URL when completed. */
  result_url?: string | null;
  /** Failure reason when status is "failed". */
  error_message?: string | null;
  cost_usd: number;
  created_at: string;
  completed_at?: string | null;
  /**
   * What litegen keeps on the row. `metadata.request.metadata` is the caller's
   * own `metadata`, as sent.
   */
  metadata?: Record<string, unknown> | null;
  /** Owning tenant (organization). Absent for pre-tenancy / untenanted rows. */
  org_id?: string;
  /** Owning application. Absent for pre-tenancy / untenanted rows. */
  app_id?: string;
  /**
   * Until when LiteGen keeps its files: it deletes them after that. Absent where
   * they stay until somebody deletes them, where it kept none, and once they are gone.
   */
  files_kept_until?: string | null;
  /** When LiteGen deleted its kept files. Absent while they are kept. */
  files_deleted_at?: string | null;
  /**
   * Why: `deleted` (on request), `retention` (after the days that somebody set for
   * the app or the gateway) or `local_store` (nobody set any, and LiteGen's own disk
   * had kept them for its days).
   */
  files_deleted_reason?: string | null;
  /** How many of them it could not delete, since no store it uses now holds them. Absent when there were none. */
  files_left?: number | null;
  /**
   * In a list, what isn't here because it is large: `metadata.request` (what was
   * asked for), all of `metadata`, or a long `error_message`, `result_url` or
   * `provider_job_id`. `generations.get` has it.
   */
  left_out?: string[];
}

/** What `generations.cancel` resolves to: the row as settled, and whether the vendor took the cancel. */
export interface CancelledGeneration extends Generation {
  /**
   * True when the vendor accepted the cancel, so a queued job will not run;
   * false when it has no cancel, had already finished, or did not answer
   * within 5 seconds. The job is `cancelled` and refunded either way.
   */
  vendor_cancelled: boolean;
}

/** What a request sent and what came of it (`logs.getArtifact`). */
export interface RequestArtifact {
  request_id: string;
  /** The organization and the application it was made in. */
  org_id?: string | null;
  app_id?: string | null;
  media_type: string;
  prompt: string | null;
  negative_prompt: string | null;
  params_json: Record<string, unknown> | null;
  refs_meta_json: unknown[] | null;
  /**
   * What `output_value` holds: `b64`, the image (at most 2 MiB of it:
   * `output_truncated`); `url`, a link to the output; `generation`, the id of
   * the one a cached answer came from, which has the image. Or why it holds
   * nothing: `not_kept`, `deleted`, or `error` (`error_message`).
   */
  output_kind: string;
  output_value: string | null;
  output_mime: string | null;
  output_truncated: boolean;
  error_message: string | null;
  created_at: string;
}

export interface WebhookDelivery {
  id: string;
  key_id: string;
  generation_id: string;
  url: string;
  attempt_number: number;
  status_code: number | null;
  success: boolean;
  /** The first 16 KiB of the endpoint's reply, cut at a character boundary. The rest is never read. */
  response_body: string | null;
  error_message: string | null;
  /**
   * The webhook as sent, when the reader is inside the app's owner scope for
   * its generation (or the app's files are `public`). Any other reader gets
   * the generation as stored now, presented for that reader, or `{}` once it
   * is gone. The payload is stored once per delivery, so every attempt of one
   * delivery shows the payload of its latest attempt.
   */
  payload_json: string;
  created_at: string;
  /**
   * The delivery this attempt belongs to, `whd-` and a UUID: the
   * `X-Litegen-Delivery-Id` the receiver got. Every attempt of one delivery
   * has the same one; `null` on attempts recorded before migration 029.
   */
  delivery_id: string | null;
  /**
   * In a list, what isn't here because it is over 16 KiB, or found no room on a
   * page that brings 4 MiB of such texts: `payload_json` (then `""`),
   * `response_body` or `error_message`. Or a `url` of more than 2,048
   * characters, which is cut. `keys.getWebhookDelivery` has it.
   */
  left_out?: string[];
}

export interface TestWebhookResponse {
  delivered: boolean;
  status_code: number | null;
  error: string | null;
}

/**
 * The body of `keys.patch`, a JSON merge patch: a field left out stays as it
 * is, and `null` clears `token_quota`, `rpm_limit`, `webhook_url` (so does
 * `""`) and `expires_at`. `name`, `scopes` and `is_active` can't be cleared.
 */
export interface PatchKeyBody {
  name?: string;
  /** What the key may spend in all, in US dollars. */
  token_quota?: number | null;
  /** How many requests it may make a minute. */
  rpm_limit?: number | null;
  /** `["generate", "read", "admin"]`, or a text with commas between them. */
  scopes?: string | string[];
  webhook_url?: string | null;
  /** RFC 3339 date-time; `null` removes the expiry. */
  expires_at?: string | null;
  /**
   * `false` blocks the key, `true` unblocks it, as `keys.block` and
   * `keys.unblock` do. `true` is refused for a key that was revoked (409
   * `key_revoked`), and for your own key when somebody else blocked it (403
   * `blocked_by_another`), unless you are the organization's Owner.
   */
  is_active?: boolean;
}

export interface CreateKeyBody {
  name: string;
  /** What the key may spend in all, in US dollars. A budget that starts anew each month, say, goes into `limits`. */
  token_quota?: number;
  /** How many requests it may make a minute. Reading a job's state is counted apart, by a bound ten times as high. */
  rpm_limit?: number;
  /** `["generate", "read"]`, as when left out, or a text with commas between them. */
  scopes?: string | string[];
  webhook_url?: string;
  expires_at?: string;
  /** Its budget and limits, as `keys.limits.set` takes them: the key is made with them, or not at all. */
  limits?: LimitsInput;
}

/** What `keys.list` looks for. */
export interface ListKeysOptions {
  /** In the name, the public id, or the beginning of the secret that is shown. */
  q?: string;
  status?: "active" | "blocked" | "expired" | "revoked";
}

export interface ListAuditLogOptions {
  page?: number;
  per_page?: number;
  /** Who did it: a person's e-mail address, or an API key's id. */
  actor?: string;
  actor_key_id?: string;
  /** What it was done to, by its id: a key, an application, a person. */
  target_id?: string;
  action?: string;
  from?: string;
  to?: string;
  /**
   * The master key only: the organization whose entries to read. Omit for the
   * org the caller acts in (the hosted master key: the entries filed under no
   * org). Anyone else may name only their own.
   */
  org_id?: string;
}

/** What `audit.exportCsv` takes: the filters of `audit.list`, and which `page` of 10,000 rows (default 1, the newest). */
export type ExportAuditLogOptions = Omit<ListAuditLogOptions, "per_page">;

export interface GetLogsOptions {
  page?: number;
  per_page?: number;
  /** One request, by its id: the generation's, when it made one. */
  id?: string;
  model?: string;
  provider?: string;
  /** `pending`, `completed`, `failed` or `cancelled`. */
  status?: string;
  media_type?: Schemas["MediaType"];
  /** Whose requests: an API key's, a person's, or one of your customers'. */
  key_id?: string;
  user_id?: string;
  end_user?: string;
  /** Only requests with this tag. */
  tag?: string;
  /** A day (`2026-12-01`) or a time, both included. */
  from?: string;
  to?: string;
  /** The master key only: the organization whose requests to read. */
  org_id?: string;
  /** Only requests whose `metadata` holds every pair (sent as `metadata.<key>`). */
  metadata?: Record<string, string>;
}

/** Filter options for `stats.get`. */
export interface GetStatsOptions {
  /** How many days back to count, 1 to 365 (default 30). The answer's `since` is where it starts. */
  days?: number;
  /** Only requests whose `metadata` holds every pair: spend per project or asset, in those `days`. */
  metadata?: Record<string, string>;
  /** The master key only: the organization whose requests to count. */
  org_id?: string;
}

/** Which page of `generations.list`, and what narrows it. */
export interface ListGenerationsOptions {
  page?: number;
  per_page?: number;
  status?: Generation["status"];
  media_type?: Schemas["MediaType"];
  model?: string;
  key_id?: string;
  /** What this person made, signed in or with a key of theirs, by their account's id. */
  user_id?: string;
  /** One of your customers (`endUser` of the call that made it). */
  end_user?: string;
  /** Only what was made with this tag. */
  tag?: string;
  /** A day (`2026-12-01`) or a time, both included. */
  from?: string;
  to?: string;
  /** The master key only: the organization whose generations to read. */
  org_id?: string;
}

/** What narrows `admin.models.list`. */
export interface ListAdminModelsOptions {
  provider?: string;
  media_type?: Schemas["MediaType"];
  /** `catalog`: litegen's own; `runtime`: added on this gateway. */
  source?: Schemas["ModelSource"];
  /** Only those switched off, or only those that aren't. */
  disabled?: boolean;
}

/** What `logs.exportCsv` takes: the filters of `logs.list`, and which `page` of 10,000 rows (default 1, the newest). */
export type ExportLogsOptions = Omit<GetLogsOptions, "per_page">;

export interface ListWebhookDeliveriesOptions {
  page?: number;
  per_page?: number;
}

/** One field the dashboard must collect for a provider credential, per pool entry. */
export interface CredentialFieldSpec {
  /** Its JSON key: within each pool entry for one of `fields` (e.g. "key", "key_id", "key_secret", "region"), beside the pool for one of `settings`. */
  key: string;
  /** Human-readable label for the input. */
  label: string;
  /** Whether the value is secret and should be rendered masked. */
  secret: boolean;
  /** Whether the field may be left empty. */
  optional?: boolean;
}

/** Describes a provider and how to render its credential form (from GET /v1/providers). */
export interface ProviderCatalogEntry {
  /** Provider id (e.g. "openai", "bedrock"). */
  name: string;
  /** Which media this provider serves — any of "image", "video", "model3d". */
  modalities: string[];
  /** Coarse auth scheme: "api_key" | "aws_sigv4" | "tencent_tc3". */
  auth_scheme: string;
  /** Which credentials array to submit: "api_keys" (bearer) or "credential_sets" (signing). */
  pool_field: string;
  /** Fields to collect per pool entry, besides the universal weight/label. */
  fields: CredentialFieldSpec[];
  /**
   * What stands once beside the keys, none of it secret: a region, a workspace, a bucket. At the top of the
   * `credentials` an organization stores; in the gateway's own config, `region` or an entry of `credentials_extra`.
   */
  settings: CredentialFieldSpec[];
}

/** A request body sent as raw bytes rather than JSON. */
type RawBody = Blob | ArrayBuffer | ArrayBufferView;

function isRawBody(body: unknown): body is RawBody {
  return (
    (typeof Blob !== "undefined" && body instanceof Blob) ||
    body instanceof ArrayBuffer ||
    ArrayBuffer.isView(body)
  );
}

/**
 * `file`, which has to be a file's content. Anything else would go out as JSON
 * and be taken for the file: a path, which Python's client reads, or a stream.
 */
function contentOf(file: RawBody, call: string): RawBody {
  if (isRawBody(file)) return file;
  throw new TypeError(`${call} takes the file itself, its bytes or a Blob, and neither its path nor a stream: \`await readFile(path)\` of "node:fs/promises" reads it, and in a browser a file input's \`files[0]\` is one`);
}

/** What `models3d.convert` hands back. */
export interface Model3dConversion {
  /**
   * The converted file. `blob.type` is the target's Content-Type (e.g.
   * `model/obj`), or `application/zip` when `package: "zip"` was asked for.
   */
  blob: Blob;
  /** The container it is in — the `to` that was asked for. */
  format: Schemas["Model3dFormat"];
  /**
   * A file name for it: the server's Content-Disposition (`model.<to>`), or the
   * same name built locally when a cross-origin response hides that header.
   */
  filename: string;
  /**
   * What this file lost on the way to the target container, from the
   * `X-Litegen-Conversion-Losses` response header — e.g. `["materials", "uvs"]`. Worked
   * out from the input's actual content, not the format pair: a mesh with no
   * normals, materials or UVs loses nothing to STL. Known kinds: `animation`, `skins`,
   * `morph_targets`, `normals`, `uvs`, `vertex_colors`, `textures`,
   * `image_formats`, `materials`, `alpha`, `hierarchy`, `meshes`,
   * `texture_sampling`, `texture_transforms`, `geometry`, `lights`, `cameras`,
   * `points`, `lines`; a kind added later passes through as-is. Empty when
   * nothing was lost (or by a server that does not report losses yet).
   */
  losses: string[];
  /**
   * What reading the input itself dropped or approximated, in prose, from the
   * `X-Litegen-Conversion-Warnings` header (split on `; `): a material library or
   * texture the upload could not include, cubic and NURBS curves, an FBX
   * animation layer. Non-ASCII characters arrive as `?`. Empty when the reader
   * had nothing to say.
   */
  warnings: string[];
}

/** A unit for a container with none of its own (STL, OBJ, PLY). */
export type Model3dUnit = "m" | "cm" | "mm" | "in" | "ft";

/** Options for `models3d.convert`. Which pairs work: `models3d.convertFormats()`. */
export interface ConvertModel3dOptions {
  /** The container the input is in. A file that is not one is a 400 `format_mismatch`. */
  from: Schemas["Model3dFormat"];
  /** The container to convert it to. */
  to: Schemas["Model3dFormat"];
  /**
   * Only when `to` is `stl`, `obj` or `ply`, which carry no units: the unit the
   * written numbers are in, `m` unless set. Slicers read STL as millimetres.
   */
  units?: Model3dUnit;
  /**
   * Only when `to` is `stl`, `obj` or `ply`: the written up axis, `y` (glTF's, the
   * default) or `z` (slicers, CAD, Blender) — +Y up becomes +Z up, the front -Y.
   */
  up?: "y" | "z";
  /** Only when `from` is `stl`, `obj` or `ply`: the unit the input's numbers are in. */
  fromUnits?: Model3dUnit;
  /** Only when `from` is `stl`, `obj` or `ply`: the input's up axis. */
  fromUp?: "y" | "z";
  /**
   * Only when `from` or `to` is `fbx`: how FBX material and light colours are
   * stored at that end — `srgb` (the default; three.js reads them so) or
   * `linear` (Blender, ufbx and assimp read both so, and Unity and Unreal
   * material colours). Vertex colours are sRGB either way.
   */
  fbxColorSpace?: "srgb" | "linear";
  /**
   * `file` (the default) answers with the converted file alone. `zip` answers
   * with a zip (`application/zip`, `model.<to>.zip`) holding the main file first
   * and anything that goes beside it, such as an OBJ's `.mtl` and textures. A
   * single-file `to` gives a one-entry zip. The SDK passes the zip through
   * unopened.
   */
  package?: "file" | "zip";
  /**
   * What happens to a KTX2 (Basis Universal) texture. `png` (the default)
   * re-encodes it as PNG, so no container drops it and no glTF requires
   * `KHR_texture_basisu`; one that cannot be decoded, or that would pass the
   * 64 MiB texture budget, is left out and named as an `image_formats` loss.
   * `keep` leaves it byte for byte when `to` is `glb` or `gltf`, which then
   * require `KHR_texture_basisu`, so a reader with no KTX2 support may refuse
   * the file: it suits viewers that upload KTX2 to the GPU (three.js with
   * KTX2Loader, Babylon.js, Godot). Every other `to` gets PNG either way.
   */
  ktx2Textures?: "png" | "keep";
  /**
   * Only when `from` or `to` is `fbx`: the units FBX light strengths are
   * stored in, at that end. `photometric` (the default) is the scene's own,
   * glTF's: `Intensity` is 100 × the candela or lux, as three.js's FBXLoader
   * and ufbx read it. `blender` stores 100 × the `energy` Blender's own glTF
   * importer gives the same light, so it opens in Blender as bright as the
   * glTF does. Colour, cones and range are the same either way.
   */
  fbxLightUnits?: "photometric" | "blender";
  /**
   * Only when `from` or `to` is `usdz`, `usda` or `usdc`: the units USD light
   * strengths are stored in, at that end. `photometric` (the default) is
   * UsdLux's own, by the schema (Storm, usdview's renderer, agrees on the sun
   * and draws a point or spot light's sphere 4× brighter). `blender` writes
   * what Blender's USD exporter writes for the same light, so it opens in
   * Blender as bright as the glTF does. A file litegen wrote keeps its exact
   * strengths in `customData`, which wins on read either way.
   */
  usdLightUnits?: "photometric" | "blender";
  /**
   * Only when `to` is `fbx`: `binary` (the default), or `ascii`, the same model
   * as text, for a person or a diff to read. Autodesk's programs, Unity, Unreal,
   * Godot, three.js and Blender's importer since 4.5 read both; Blender's older
   * importer refuses the text.
   */
  fbxEncoding?: "binary" | "ascii";
  /**
   * Only when `to` is `dae`: how Collada's morph targets (blend shapes) are
   * written. `bake` (the default) applies the targets at each node's weights
   * and drops their weight animation, which every Collada reader opens. `keep`
   * writes them as `<morph>` controllers with their weight animation, which
   * SceneKit (and so Xcode) and Godot read, while three.js's ColladaLoader and
   * assimp refuse the whole file, so choose it only for a reader that opens
   * controllers.
   */
  daeMorphs?: "bake" | "keep";
  /**
   * Only when `to` is `usdz`: what the package's root layer, its first entry,
   * is. `usda` (the default) is USDA text, which `usdchecker --arkit` accepts
   * (the rule demanding a crate was removed in OpenUSD 24.03) and which
   * `<model-viewer>` hands to AR Quick Look as it is. `usdc` is the binary
   * crate, as Apple's own packagers write it: the package is `model.usdc` and
   * its textures, every entry stored and 64-byte aligned either way. The two
   * read back as one scene.
   */
  usdzRoot?: "usda" | "usdc";
  /**
   * Only when `to` is `usda`, `usdc` or `usdz`: which animation clips the USD
   * file holds. `all` keeps every clip as an alternative, a variant set
   * `Animation` on the default prim with one variant per clip, the first
   * selected, so a reader that composes variants can switch between them and
   * one that does not plays the first. Every clip's skeletal and blend-shape
   * animation is kept; rigid (node) motion is the first clip's only, the other
   * clips' is named in the losses, and a scene whose clips are all rigid
   * writes as `first`. `first` keeps the first clip alone. The default is
   * `all` for `usda` and `usdc`, `first` for `usdz` until AR Quick Look's
   * behaviour with variants is checked on a device.
   */
  usdClips?: "all" | "first";
  signal?: AbortSignal;
  /**
   * Milliseconds for the whole call (the upload, the conversion and the
   * download) in place of the client-wide `timeoutMs`,
   * {@link DEFAULT_TIMEOUT_MS} unless set. A large file takes a while: 100 MB
   * over a 10 Mbps uplink takes 80 s to upload alone, and the converter takes
   * up to 128 MiB.
   */
  timeoutMs?: number;
}

/** Response header naming what a conversion lost, comma-joined (omitted when nothing was). */
const CONVERSION_LOSSES_HEADER = "x-litegen-conversion-losses";

/** Response header with what reading the input said, `; `-joined (omitted when nothing). */
const CONVERSION_WARNINGS_HEADER = "x-litegen-conversion-warnings";

/** `filename="model.obj"` out of a Content-Disposition value, if it has one. */
function dispositionFilename(value: string | null): string | null {
  const m = value ? /filename="?([^";]+)"?/i.exec(value) : null;
  return m?.[1] ?? null;
}

/**
 * A `Retry-After` value (delta-seconds or an HTTP date) in milliseconds.
 * @internal
 */
export function parseRetryAfter(value: string | null): number | undefined {
  if (!value?.trim()) return undefined;
  const secs = Number(value);
  if (Number.isFinite(secs)) return Math.max(0, secs * 1000);
  const at = Date.parse(value);
  return Number.isNaN(at) ? undefined : Math.max(0, at - Date.now());
}

/** Filters for `models.list` (`GET /v1/models`). */
export interface ListModelsOptions {
  /** Only models of this family: `"image"`, `"video"` or `"model3d"`. */
  media_type?: Schemas["MediaType"];
  /** Only this provider's models, by its name in an id: `"fal"` for `fal/flux-2-pro`. */
  provider?: string;
  /**
   * Every model the gateway serves, not only the ones the caller's org pool,
   * app access and limits allow (generations still enforce all three).
   */
  all?: boolean;
  /**
   * Only the models whose provider is set up for the caller (`is_available`),
   * so a generation would reach a vendor.
   */
  available?: boolean;
  /** Only models that can do this, or all of these: `["transparent_background", "image_to_image"]`, the `supports_…` of `capabilities`. */
  supports?: string | string[];
  /** Only models that do this: `"generate"`, or an operation such as `"extend"` or `"rig"`. */
  task?: Schemas["ModelTask"];
}

// ─── Lax-mode dropped params ─────────────────────────────────────────────────

/**
 * Response header naming what `strict: false` made the server drop instead of
 * refusing the request: params the model does not take, and fields the request
 * has no such name for (one inside an object by its path,
 * `reference_images[0].weight`). The generation POSTs set it (the image 202
 * included), and so do the three `/cost` quotes and `images.segment`; it is
 * absent when nothing was dropped. {@link readResponseMeta} reads it off any
 * response.
 */
export const DROPPED_PARAMS_HEADER = "x-litegen-dropped-params";

/**
 * Parse an `X-Litegen-Dropped-Params` value — a comma-joined list such as
 * `"rig,symmetry,reference_images[view-top]"` — into its entries. The server
 * lists at most 32 names, each 1–64 visible ASCII characters without a comma,
 * and counts every other name in a last entry, `+N more`, kept here as it came
 * (it holds a space, so it is never a name). A missing or empty header means
 * nothing was dropped.
 */
export function parseDroppedParams(value: string | null | undefined): string[] {
  if (!value) return [];
  return value.split(",").map((p) => p.trim()).filter((p) => p !== "");
}

// ─── Response headers ────────────────────────────────────────────────────────

/** What litegen's response headers say about one response. */
export interface LiteGenResponseMeta {
  /**
   * `X-Litegen-Dropped-Params`: what `strict: false` dropped instead of
   * refusing, by name, and a last `+N more` when there were more than the
   * header lists ({@link parseDroppedParams}).
   */
  droppedParams: string[];
  /** `X-RateLimit-*`, sent for a key with a requests-per-minute limit. */
  rateLimit?: { limit: number; remaining: number; resetAt?: Date };
  /** `Idempotent-Replayed: true`: the stored first answer to this `Idempotency-Key`, billed nothing. */
  idempotentReplayed: boolean;
  /** `Retry-After`, in milliseconds (a 429 or 503). */
  retryAfterMs?: number;
  /** `X-Request-Id`: this request's id, which every line the server logged about it carries. */
  requestId?: string;
}

/** Read litegen's headers off a response's {@link Headers}. */
export function readResponseMeta(headers: Headers): LiteGenResponseMeta {
  const int = (name: string) => {
    const v = headers.get(name);
    return v !== null && v.trim() !== "" && Number.isFinite(Number(v)) ? Number(v) : undefined;
  };
  const limit = int("x-ratelimit-limit");
  const remaining = int("x-ratelimit-remaining");
  const reset = int("x-ratelimit-reset");
  return {
    droppedParams: parseDroppedParams(headers.get(DROPPED_PARAMS_HEADER)),
    rateLimit:
      limit !== undefined && remaining !== undefined
        ? { limit, remaining, ...(reset !== undefined ? { resetAt: new Date(reset * 1000) } : {}) }
        : undefined,
    idempotentReplayed: headers.get("idempotent-replayed")?.trim().toLowerCase() === "true",
    retryAfterMs: parseRetryAfter(headers.get("retry-after")),
    requestId: headers.get("x-request-id") ?? undefined,
  };
}

/** One response, as {@link LiteGenClientOptions.onResponse} sees it. */
export interface LiteGenResponseInfo {
  method: string;
  /** The path asked for, with its query string. */
  path: string;
  status: number;
  headers: Headers;
  meta: LiteGenResponseMeta;
}

/**
 * How long a request may take when no `timeoutMs` is given: 11.5 minutes. A
 * synchronous call can keep the server busy for three vendor attempts of up
 * to 120 s each (`server.vendor_timeout_secs`), after fetching a 3D
 * operation's URL source for up to 300 s, and a client that gives up first
 * loses an answer the server is still producing — and billing.
 */
export const DEFAULT_TIMEOUT_MS = 300_000 + 3 * 120_000 + 30_000;

// ─── Node's own limits ───────────────────────────────────────────────────────

interface Dispatcher {
  dispatch(options: object, handler: unknown): boolean;
}

/**
 * Node's `fetch` gives up on an answer that takes 300 s to begin, or pauses
 * that long, whatever the request's signal allows. Its dispatcher takes both
 * limits per request, so a request goes through the dispatcher `fetch` would
 * use anyway (a proxy's, a test's) with them off: `timeoutMs` is the limit.
 * Undefined where `fetch` has no such dispatcher: browsers, Deno and Bun.
 */
function withoutNodesLimits(): Dispatcher | undefined {
  const { process } = globalThis as { process?: { versions?: Record<string, string | undefined> } };
  const undici = Number.parseInt(process?.versions?.undici ?? "", 10);
  if (Number.isNaN(undici)) return undefined;
  // Node loads its fetch, and the dispatcher, on first use. A bundler drops a use that decides nothing.
  if (typeof globalThis.Headers !== "function") return undefined;
  // The slot this Node's own fetch reads. Another undici in the program may fill the other one.
  const slot = Symbol.for(`undici.globalDispatcher.${undici >= 8 ? 2 : 1}`);
  const node = (globalThis as unknown as Record<symbol, Dispatcher | undefined>)[slot];
  if (typeof node?.dispatch !== "function") return undefined;
  const lifted = Object.create(node) as Dispatcher;
  lifted.dispatch = (options, handler) => node.dispatch({ ...options, headersTimeout: 0, bodyTimeout: 0 }, handler);
  return lifted;
}

// ─── Client options ──────────────────────────────────────────────────────────

export type FetchLike = typeof fetch;

export interface LiteGenClientOptions {
  /**
   * Where LiteGen answers, with or without a `/v1` at its end. Left out:
   * `LITEGEN_BASE_URL` of the environment, else `http://localhost:4000`. On a
   * page that LiteGen's own origin serves, `""`.
   */
  baseUrl?: string;
  /**
   * Static API key — set as Bearer token on every request. Left out:
   * `LITEGEN_API_KEY` of the environment, unless the client acts for somebody
   * who is signed in (`getAuthToken`, `getCsrfToken` or a `litegen_session`
   * cookie), whom the server would take the key for.
   */
  apiKey?: string;
  /** Dynamic API-key getter — called per-request; result set as Bearer when non-empty. */
  getAuthToken?: () => string | undefined;
  /** Passed as `credentials` option on every fetch call (default: "same-origin"). */
  credentials?: RequestCredentials;
  /**
   * Called before non-GET requests.  If it returns a string the value is sent
   * as the `X-CSRF-Token` header.
   */
  getCsrfToken?: () => Promise<string | undefined>;
  /**
   * Called before the error of a non-2xx response is thrown, so not for one
   * that is tried again. Receives HTTP status and the parsed body (or null).
   */
  onError?: (status: number, body: unknown) => void;
  /**
   * A `fetch` of your own. Its limits are yours to set: Node's gives up after
   * 300 s without an answer, which this client lifts only on the built-in one.
   */
  fetch?: FetchLike;
  /**
   * Milliseconds a request may take, its answer read to the end. Default
   * {@link DEFAULT_TIMEOUT_MS}. For a file being downloaded
   * (`generations.downloadAsset` and `downloadSigned`, `logs.exportCsv`,
   * `audit.exportCsv`) it is the longest silence instead: before the first
   * byte, or between two pieces.
   */
  timeoutMs?: number;
  /**
   * How often a request is sent again that failed for the moment: a 429, 502,
   * 503 or 504, or a connection that was refused or cut. It waits as long as
   * the server's `Retry-After` says, else half a second, then twice as long
   * each time.
   *
   * Left out, a read or a price (`estimateCost`) is sent again, twice at most,
   * and nothing else is. Set, it holds for what is billed too
   * (`images.generate`, `submit` and `segment`, `videos.generate`,
   * `models3d.generate`). Those then carry one `Idempotency-Key` for all their
   * tries, yours or one made here, so each is made and billed once, and a try
   * cut off in the middle is answered with what the server made of it. For
   * that the server keeps a keyed answer for 24 hours. Every other change (a
   * key made, a limit set) is sent once. 0 turns all of it off.
   */
  maxRetries?: number;
  defaultHeaders?: Record<string, string>;
  /**
   * Called with every response as it arrives — errors included, before they
   * throw — for the headers no method returns: the rate limit, an idempotent
   * replay, what lax mode dropped.
   */
  onResponse?: (response: LiteGenResponseInfo) => void;
  /** Initial active organization id — sent as `X-Litegen-Org-Id`. */
  activeOrgId?: string;
  /** Initial active application id — sent as `X-Litegen-App-Id`. */
  activeAppId?: string;
}

/** An error body's own words: a proxy's web page says nothing its status doesn't. */
function plainText(body: string, contentType: string | null): string {
  if (contentType?.includes("html")) return "";
  const text = body.trim();
  return text.length > 500 ? `${text.slice(0, 500)}…` : text;
}

/** What one call may say of how it is sent. */
export interface RequestOptions {
  signal?: AbortSignal;
  /**
   * Milliseconds this call may take, its answer read to the end, in place of
   * the client's `timeoutMs`. With `maxRetries`, each try has as long.
   */
  timeoutMs?: number;
  /** Headers of this call alone, over the client's own: an `X-Request-Id` of yours, say, or a trace. */
  headers?: Record<string, string>;
  /** In place of the client's {@link LiteGenClientOptions.maxRetries}. */
  maxRetries?: number;
}

/** What a request is sent with, beside its method and path. @internal */
export interface SendOptions extends RequestOptions {
  body?: unknown;
  /** It costs money once it runs, whoever has stopped waiting for it. */
  billed?: boolean;
  /** The option that sets its `timeoutMs`, for the error to name. */
  timeoutOption?: string;
}

interface Answer<T> {
  body: T;
  headers: Headers;
}

/** What a runtime says of a connection that failed. Node's reason is in `cause`, and has no message when it tried several addresses. */
function reasonOf(err: unknown): string {
  const { message, cause } = err as { message?: string; cause?: { message?: string; code?: string } };
  return (cause?.message || cause?.code || message || String(err)).trim();
}

/** No connection came about, so nothing was sent: nobody there, no way there, no certificate to trust, or no address at all. */
const NEVER_MADE = /^(E(CONNREFUSED|HOSTUNREACH|HOSTDOWN|NETUNREACH|ADDRNOTAVAIL|NOTFOUND|AI_|PROTO)|ERR_(INVALID_URL|SSL|TLS)|UND_ERR_CONNECT_TIMEOUT|UNABLE_TO_|unknown scheme|bad port)|CERT/;
/** One was there, and broke. */
const CUT = /^(ECONNRESET|EPIPE|ETIMEDOUT|UND_ERR_SOCKET)$/;

/** What a billed request that got no whole answer may have come to. */
const MADE_ALL_THE_SAME = "may still be made there, and billed: its row is in `logs.list()`.";
/** What an address is, more often than not, that answers and isn't the API's. */
const THE_DASHBOARDS = "the dashboard's, beside which the API is often at /api";

/**
 * What to say of a request that got no answer from the server at `address`.
 * Whether it can have arrived tells the code of the failure, which Node has on
 * the cause and Bun on the error itself. Browsers tell nothing.
 */
function unanswered(address: string, err: unknown, billed: boolean): string {
  const { code, cause } = err as { code?: string; cause?: { code?: string; message?: string; syscall?: string; errors?: Array<{ syscall?: string }> } };
  const what = String(cause?.code ?? code ?? cause?.message ?? "");
  const during = cause?.syscall ?? cause?.errors?.[0]?.syscall; // of the addresses a name stands for
  const why = reasonOf(err);
  if (NEVER_MADE.test(what) || during === "connect") return `Can't reach LiteGen at ${address} (\`baseUrl\`): ${why}`;
  const [failed, it] = CUT.test(what)
    ? [`The connection to LiteGen at ${address} was cut`, "It"]
    : [`No answer from LiteGen at ${address} (\`baseUrl\`)`, "If the request arrived, it"];
  return billed ? `${failed}: ${why.replace(/\.$/, "")}. ${it} ${MADE_ALL_THE_SAME}` : `${failed}: ${why}`;
}

/** Where a redirect led that `fetch` followed: the address, and what of it stands in place of the `baseUrl` when it is a route of the API's still. */
function redirectOf(res: Response, path: string): { to: string; baseUrl?: string } | undefined {
  if (!res.redirected || !res.url) return undefined;
  const { origin, pathname } = new URL(res.url);
  return { to: origin + pathname, ...(res.url.endsWith(path) ? { baseUrl: res.url.slice(0, -path.length) } : {}) };
}

/** A variable of the environment, where there is one that is set: not in a browser, nor in Deno without the permission to read it. */
function fromEnvironment(name: string): string | undefined {
  try {
    return (globalThis as { process?: { env?: Record<string, string | undefined> } }).process?.env?.[name] || undefined;
  } catch {
    return undefined;
  }
}

/** Whether a client sends the cookie of somebody signed in. */
function sendsSession(headers: Record<string, string> = {}): boolean {
  return Object.entries(headers).some(([name, value]) => name.toLowerCase() === "cookie" && /(?:^|;)\s*litegen_session=/.test(value));
}

/** `headers` with every header of `over` in place of its own, whatever case the two write it in. */
function withHeaders(headers: Record<string, string>, over: Record<string, string> = {}): Record<string, string> {
  const replaced = new Set(Object.keys(over).map((name) => name.toLowerCase()));
  return { ...Object.fromEntries(Object.entries(headers).filter(([name]) => !replaced.has(name.toLowerCase()))), ...over };
}

// ─── Client ──────────────────────────────────────────────────────────────────

export class LiteGenClient {
  private readonly baseUrl: string;
  private readonly apiKey?: string;
  private readonly getAuthToken?: () => string | undefined;
  private readonly credentials: RequestCredentials;
  private readonly getCsrfToken?: () => Promise<string | undefined>;
  private readonly onError?: (status: number, body: unknown) => void;
  private readonly onResponse?: (response: LiteGenResponseInfo) => void;
  private readonly fetchImpl: FetchLike;
  private readonly builtInFetch: boolean;
  private readonly timeoutMs: number;
  private readonly maxRetries?: number;
  private readonly defaultHeaders: Record<string, string>;
  /** Active tenant context sent as `X-Litegen-Org-Id` / `X-Litegen-App-Id`. */
  private activeOrgId?: string;
  private activeAppId?: string;

  readonly images: ImagesNamespace;
  readonly videos: VideosNamespace;
  readonly models3d: Models3dNamespace;
  readonly models: ModelsNamespace;
  readonly providers: ProvidersNamespace;
  readonly health: HealthNamespace;
  readonly stats: StatsNamespace;
  readonly logs: LogsNamespace;
  readonly keys: KeysNamespace;
  readonly cache: CacheNamespace;
  readonly auth: AuthNamespace;
  readonly users: UsersNamespace;
  readonly account: AccountNamespace;
  readonly audit: AuditNamespace;
  readonly generations: GenerationsNamespace;
  /** Files from your machine, to use as inputs. */
  readonly uploads: UploadsNamespace;
  readonly orgs: OrgsNamespace;
  readonly apps: AppsNamespace;
  /** Budgets and limits across keys, orgs, apps and members. */
  readonly limits: LimitsNamespace;
  /** End users (your callers' customers), named per request with `x-litegen-end-user`. */
  readonly endUsers: EndUsersNamespace;
  /** Spend reports and the attributed request log. */
  readonly spend: SpendNamespace;
  /** Gateway admin: runtime models, provider configs, routes and settings. */
  readonly admin: AdminNamespace;
  /** Sign-in for MCP clients: the consent page's requests. */
  readonly oauth: OAuthNamespace;

  constructor(opts: LiteGenClientOptions = {}) {
    // OpenAI's clients are given an address that ends in /v1, which every path
    // here begins with. An empty one is a page's own origin.
    this.baseUrl = (opts.baseUrl ?? fromEnvironment("LITEGEN_BASE_URL") ?? "http://localhost:4000").replace(/\/+$/, "").replace(/\/v1$/, "");
    // The server reads a key before a session, and would act for the key.
    const signedIn = opts.getAuthToken !== undefined || opts.getCsrfToken !== undefined || sendsSession(opts.defaultHeaders);
    this.apiKey = opts.apiKey ?? (signedIn ? undefined : fromEnvironment("LITEGEN_API_KEY"));
    this.getAuthToken = opts.getAuthToken;
    this.credentials = opts.credentials ?? "same-origin";
    this.getCsrfToken = opts.getCsrfToken;
    this.onError = opts.onError;
    this.onResponse = opts.onResponse;
    this.fetchImpl = opts.fetch ?? globalThis.fetch.bind(globalThis);
    this.builtInFetch = opts.fetch === undefined;
    this.timeoutMs = opts.timeoutMs ?? DEFAULT_TIMEOUT_MS;
    this.maxRetries = opts.maxRetries;
    this.defaultHeaders = opts.defaultHeaders ?? {};

    this.images = new ImagesNamespace(this);
    this.videos = new VideosNamespace(this);
    this.models3d = new Models3dNamespace(this);
    this.models = new ModelsNamespace(this);
    this.providers = new ProvidersNamespace(this);
    this.health = new HealthNamespace(this);
    this.stats = new StatsNamespace(this);
    this.logs = new LogsNamespace(this);
    this.keys = new KeysNamespace(this);
    this.cache = new CacheNamespace(this);
    this.auth = new AuthNamespace(this);
    this.users = new UsersNamespace(this);
    this.account = new AccountNamespace(this);
    this.audit = new AuditNamespace(this);
    this.generations = new GenerationsNamespace(this);
    this.uploads = new UploadsNamespace(this);
    this.orgs = new OrgsNamespace(this);
    this.apps = new AppsNamespace(this);
    this.limits = new LimitsNamespace(this);
    this.endUsers = new EndUsersNamespace(this);
    this.spend = new SpendNamespace(this);
    this.admin = new AdminNamespace(this);
    this.oauth = new OAuthNamespace(this);

    this.activeOrgId = opts.activeOrgId;
    this.activeAppId = opts.activeAppId;
  }

  /**
   * Set (or clear) the active organization / application. When set, every
   * request includes `X-Litegen-Org-Id` and/or `X-Litegen-App-Id` headers so
   * the backend resolves the caller's active tenant context. Pass `undefined`
   * for either argument to clear it.
   */
  setActiveTenant(orgId?: string, appId?: string): void {
    this.activeOrgId = orgId;
    this.activeAppId = appId;
  }

  /** The currently active org id, if any. */
  getActiveOrgId(): string | undefined {
    return this.activeOrgId;
  }

  /** The currently active app id, if any. */
  getActiveAppId(): string | undefined {
    return this.activeAppId;
  }

  /**
   * Build the headers sent on every request — Bearer token, active-tenant
   * context (`X-Litegen-Org-Id` / `X-Litegen-App-Id`), and (for mutating
   * methods) the CSRF token. Shared by {@link request} and {@link requestBlob}
   * so non-JSON downloads (e.g. CSV export) are scoped to the same tenant.
   * They come over `defaultHeaders`, and the call's own over all of them.
   */
  private async buildHeaders(
    method: string,
    own?: Record<string, string>,
  ): Promise<Record<string, string>> {
    const headers: Record<string, string> = {};

    // Bearer token: static apiKey takes precedence, then dynamic getter.
    const token = this.apiKey ?? this.getAuthToken?.();
    if (token) headers["Authorization"] = `Bearer ${token}`;

    // Active-tenant context headers (set via setActiveTenant / constructor opts).
    if (this.activeOrgId) headers["X-Litegen-Org-Id"] = this.activeOrgId;
    if (this.activeAppId) headers["X-Litegen-App-Id"] = this.activeAppId;

    // CSRF token for mutating requests.
    const isMutating = !["GET", "HEAD", "OPTIONS"].includes(method.toUpperCase());
    if (isMutating && this.getCsrfToken) {
      const csrf = await this.getCsrfToken();
      if (csrf) headers["X-CSRF-Token"] = csrf;
    }

    const sent = [this.defaultHeaders, headers, own].reduce<Record<string, string>>(withHeaders, { "Content-Type": "application/json" });
    // A value that no header can hold is the caller's mistake: said here, not taken for a connection's failure.
    void new Headers(sent);
    return sent;
  }

  /**
   * Send a request with the shared auth/tenant/CSRF headers and `read` its
   * answer, again while `maxRetries` allows it when it failed for the moment.
   * Throws {@link LiteGenAPIError} on a non-2xx. Everything the client sends
   * goes through here.
   * @internal
   */
  async send<T>(
    method: string,
    asked: string,
    read: (res: Response, restart: () => void) => Promise<T>,
    options: SendOptions = {},
  ): Promise<Answer<T>> {
    const path = asked.replace(/\?$/, ""); // a list that nothing narrows has an empty query
    const { signal, timeoutMs = this.timeoutMs, maxRetries = method === "GET" ? this.readRetries : 0, billed = false } = options;
    let failures = 0;
    let since = Date.now();
    for (;;) {
      try {
        return await this.sendOnce(method, path, read, { ...options, timeoutMs });
      } catch (err) {
        let pause = maxRetries > 0 ? pauseWhileRunning(err, Date.now() - since, timeoutMs) : undefined;
        if (pause !== undefined) {
          await sleep(pause, signal);
          continue;
        }
        pause = failures < maxRetries ? pauseBeforeRetry(err, ++failures, billed) : undefined;
        if (pause === undefined) {
          if (err instanceof LiteGenAPIError) this.onError?.(err.status, err.body ?? null);
          throw err;
        }
        await sleep(pause, signal);
        since = Date.now();
      }
    }
  }

  /** How often what costs nothing and changes nothing is sent again. @internal */
  get readRetries(): number {
    return this.maxRetries ?? READ_RETRIES;
  }

  /** One try of {@link send}, within the timeout and the caller's signal. `read` may start the timeout again, with `restart`. */
  private async sendOnce<T>(
    method: string,
    path: string,
    read: (res: Response, restart: () => void) => Promise<T>,
    { body, signal, headers: own, timeoutMs, billed = false, timeoutOption = "timeoutMs" }: SendOptions & { timeoutMs: number },
  ): Promise<Answer<T>> {
    const url = `${this.baseUrl}${path}`;
    const headers = await this.buildHeaders(method, own);
    // An abort listener added to an already-aborted signal never fires, so a
    // caller that cancelled before this point (or while the CSRF token was
    // fetched) would otherwise still send the request — for a submit, a paid
    // job.
    if (signal?.aborted) throw new DOMException("Request aborted", "AbortError");

    const ctrl = new AbortController();
    const abort = () => ctrl.abort();
    signal?.addEventListener("abort", abort, { once: true });
    // A timer that is told to wait longer than it can count goes off at once.
    const inTime = () => setTimeout(abort, Math.min(timeoutMs, 2 ** 31 - 1));
    let timeout = inTime();
    let begun = false;
    const restart = () => {
      clearTimeout(timeout);
      timeout = inTime();
      begun = true;
    };
    const asked = `${method} ${path.split("?")[0]}`;
    const madeAllTheSame = billed ? ` It ${MADE_ALL_THE_SAME}` : "";
    // `fetch` rejects with a TypeError when no answer comes, and each runtime words it in its own way.
    const gaveNone = (err: unknown): never => {
      if (ctrl.signal.aborted || (err as Error | undefined)?.name !== "TypeError") throw err;
      throw new LiteGenConnectionError(unanswered(this.address, err, billed), { cause: err });
    };
    // Reading an answer that breaks off fails in any way a runtime likes: in
    // Firefox it is an `AbortError` that nobody asked for. What came whole and
    // isn't JSON is a SyntaxError.
    const unread = (err: unknown, res: Response): never => {
      if (ctrl.signal.aborted || err instanceof LiteGenError) throw err;
      if (err instanceof SyntaxError) throw this.notTheApis(res, asked, path, "JSON", err);
      throw new LiteGenConnectionError(`LiteGen's answer to ${asked} broke off: ${reasonOf(err)}${madeAllTheSame && `.${madeAllTheSame}`}`, { cause: err });
    };
    const dispatcher = this.builtInFetch ? withoutNodesLimits() : undefined;
    try {
      const res = await this.fetchImpl(url, {
        method,
        headers,
        // Bytes (a file to convert) go as they are; everything else is JSON.
        // The cast is for TS >= 5.7, whose BodyInit only admits views over a
        // plain ArrayBuffer; spelling that generically in RawBody would break
        // consumers compiling our .d.ts with an older TypeScript.
        body: body === undefined ? undefined : isRawBody(body) ? (body as BodyInit) : JSON.stringify(body),
        credentials: this.credentials,
        signal: ctrl.signal,
        ...(dispatcher ? { dispatcher } : {}),
      }).catch(gaveNone);
      this.onResponse?.({ method, path, status: res.status, headers: res.headers, meta: readResponseMeta(res.headers) });
      if (!res.ok) throw await this.apiError(res, path, billed, ctrl.signal);
      return { body: await read(res, restart).catch((err: unknown) => unread(err, res)), headers: res.headers };
    } catch (err) {
      if (ctrl.signal.aborted && !signal?.aborted && !(err instanceof LiteGenAPIError)) {
        const waited = timeoutMs < 1000 ? `${timeoutMs} ms` : `${timeoutMs / 1000} s`;
        const what = begun ? `sent no more of its answer to ${asked} for` : `didn't answer ${asked} within`;
        throw new LiteGenTimeoutError(`LiteGen ${what} ${waited} (\`${timeoutOption}\`).${madeAllTheSame}`);
      }
      throw err;
    } finally {
      clearTimeout(timeout);
      signal?.removeEventListener("abort", abort);
    }
  }

  /** The server's address, for an error to name. */
  private get address(): string {
    return this.baseUrl || "this page's own address";
  }

  /**
   * The error for a 2xx answer that isn't what its route gives, but `wanted`
   * is: another server's, at an address that isn't the API's. A dashboard's
   * answers whatever it is asked for with its page.
   */
  private notTheApis(res: Response, asked: string, path: string, wanted: "JSON" | "CSV", cause?: SyntaxError): LiteGenError {
    const page = res.headers.get("content-type")?.includes("html") || cause?.message.includes("'<'");
    const redirect = redirectOf(res, path);
    const at = `${this.address} (\`baseUrl\`)${redirect ? ` redirects to ${redirect.to}, which` : ""}`;
    return new LiteGenError(
      page
        ? `${asked} was answered with a web page, not with ${wanted}: ${at} isn't the API's address. It may be ${THE_DASHBOARDS}.`
        : `${asked} wasn't answered with ${wanted}, so ${at} may not be the API's address: ${cause?.message}`,
      { cause },
    );
  }

  /** What a non-2xx answer says, as the error to throw. Its status alone, when the connection breaks off before the rest. */
  private async apiError(res: Response, path: string, billed: boolean, ended: AbortSignal): Promise<LiteGenAPIError> {
    const text = await res.text().catch((err: unknown) => {
      if (ended.aborted) throw err;
      return "";
    });
    let parsedBody: unknown = null;
    try {
      parsedBody = JSON.parse(text) as unknown;
    } catch {
      // A framework's or a proxy's own answer.
    }
    const said = (parsedBody as { error?: unknown } | null)?.error;
    const litegens = said !== null && typeof said === "object";
    const detail: Schemas["ErrorDetail"] = {
      ...(litegens ? (said as Schemas["ErrorDetail"]) : { type: "http_error", code: String(res.status), message: "" }),
    };
    // Never empty: people read it, and programs show it. HTTP/2 has no status text.
    detail.message ||= plainText(text, res.headers.get("content-type")) || `HTTP ${res.status} ${res.statusText}`.trim();
    // `fetch` follows a redirect, but takes no key along to another origin, and
    // makes a GET of a POST after a 301 or 302, which no route takes then: the
    // refusal is of what was lost on the way, not of what the caller sent.
    const redirect = redirectOf(res, path);
    const words = detail.message.replace(/\.$/, "");
    if (redirect?.baseUrl !== undefined && (res.status === 405 || !this.isAt(redirect.to))) {
      detail.message = `${this.address} redirects to ${redirect.baseUrl}, and on the way a request loses its key, or what it sends: set \`baseUrl\` to ${redirect.baseUrl} instead. What came back was HTTP ${res.status}: ${detail.message}`;
    } else if (!litegens && !redirect && (res.status === 404 || res.status === 405)) {
      detail.message = `${words}, and not in LiteGen's words: ${this.address} (\`baseUrl\`) may not be the API's address, but ${THE_DASHBOARDS}.`;
    } else if (!litegens && billed && res.status > 500 && res.status !== 503) {
      // A proxy that waited less long than litegen takes. One that is at its own limits (503) passes nothing on.
      detail.message = `${words}. If the request arrived, it ${MADE_ALL_THE_SAME}`;
    }
    return new LiteGenAPIError(res.status, detail, parseRetryAfter(res.headers.get("retry-after")), res.headers, parsedBody ?? undefined);
  }

  /** Whether an address is at the origin of this client's own. */
  private isAt(url: string): boolean {
    const { location } = globalThis as { location?: { href: string } };
    return new URL(this.baseUrl, location?.href ?? url).origin === new URL(url).origin;
  }

  /**
   * The parsed body of an answer.
   * @internal
   */
  async request<T>(method: string, path: string, body?: unknown, how?: AbortSignal | SendOptions): Promise<T> {
    return (await this.requestWithHeaders<T>(method, path, body, how)).body;
  }

  /**
   * Like {@link request}, but also hands back the response headers — for the
   * endpoints whose contract includes one, such as the generation POSTs'
   * `X-Litegen-Dropped-Params`.
   * @internal
   */
  async requestWithHeaders<T>(method: string, path: string, body?: unknown, how?: AbortSignal | SendOptions): Promise<Answer<T>> {
    const read = async (res: Response): Promise<T> => {
      // 204 No Content and similar empty responses — return undefined cast to T.
      if (res.status === 204 || res.headers.get("content-length") === "0") return undefined as unknown as T;
      return (await res.json()) as T;
    };
    return this.send(method, path, read, { ...optionsOf(how), body });
  }

  /**
   * Send a request that is billed once it runs: once, unless `maxRetries` asks
   * for more. Every try then carries one `Idempotency-Key`, so that the server
   * makes it once and gives each the same answer.
   * @internal
   */
  async submit<T>(method: string, path: string, body: unknown, opts: SubmitOptions & Pick<SendOptions, "timeoutOption">): Promise<Answer<T>> {
    const { signal, timeoutMs, timeoutOption, maxRetries = this.maxRetries ?? 0 } = opts;
    const idempotencyKey = opts.idempotencyKey || (maxRetries > 0 ? newIdempotencyKey() : undefined);
    const headers = {
      ...attributionHeaders(opts),
      ...(idempotencyKey ? { "Idempotency-Key": idempotencyKey } : {}),
      ...(opts.keepOutputs === false ? { "X-Litegen-Keep-Outputs": "false" } : {}),
    };
    return this.requestWithHeaders<T>(method, path, body, {
      signal, timeoutMs, timeoutOption, maxRetries, billed: true, headers: withHeaders(headers, opts.headers),
    });
  }

  /**
   * The price of a request: a POST, though it changes nothing, so it is sent
   * again as a read is.
   * @internal
   */
  async quote(method: string, path: string, body: unknown, given?: AbortSignal | QuoteOptions): Promise<CostEstimate> {
    const { signal, timeoutMs, headers, maxRetries = this.readRetries, ...attribution } = optionsOf<QuoteOptions>(given);
    return this.request(method, path, body, { signal, timeoutMs, maxRetries, headers: withHeaders(attributionHeaders(attribution), headers) });
  }

  /** One read of a job's state, for a poll that has `leftMs`, and that reads again itself when this fails. @internal */
  readState<T>(method: string, path: string, { signal, headers, requestTimeoutMs = this.timeoutMs }: PollOptions, leftMs: number): Promise<T> {
    return this.request(method, path, undefined, { signal, headers, timeoutMs: Math.min(requestTimeoutMs, leftMs), maxRetries: 0 });
  }

  /**
   * Like {@link request} but returns the response body as a {@link Blob} —
   * for non-JSON downloads such as CSV export. Reuses the same auth +
   * active-tenant headers, so the download is scoped to the caller's active
   * org/app rather than the server-side first-org fallback. Its timeout is for
   * a silence, and starts again with every piece that arrives. `wanted` names
   * the one kind of file its route gives, where a web page is no file.
   * @internal
   */
  async requestBlob(
    method: string,
    path: string,
    signal?: AbortSignal,
    wanted?: "CSV",
  ): Promise<Blob> {
    const read = async (res: Response, restart: () => void): Promise<Blob> => {
      restart();
      if (wanted && res.headers.get("content-type")?.includes("html")) throw this.notTheApis(res, `${method} ${path.split("?")[0]}`, path, wanted);
      // A `fetch` that streams no body shows no pieces: all of it has the one timeout.
      if (typeof res.body?.getReader !== "function") return res.blob();
      const body = res.body.getReader();
      const pieces: BlobPart[] = [];
      for (let next = await body.read(); !next.done; next = await body.read()) {
        restart();
        pieces.push(next.value);
      }
      return new Blob(pieces, { type: res.headers.get("content-type") ?? "" });
    };
    return (await this.send(method, path, read, { signal })).body;
  }
}

/**
 * An `Idempotency-Key` for a paid request. The same key with the same request
 * within 24 hours gets the first response back (`Idempotent-Replayed: true`)
 * and is billed nothing; the same key with a different request is a 409
 * `idempotency_key_reused`. Use one key per logical request, e.g. a hash of
 * it, and send the same key when retrying it: a failure that may pass
 * (`retryable`) doesn't use it up.
 */
export interface IdempotencyOptions {
  idempotencyKey?: string;
}

/**
 * `keepOutputs: false` keeps nothing for this request (`X-Litegen-Keep-Outputs:
 * false`, docs/storage-access.md): no copy of the output is stored anywhere,
 * and the answer carries the image itself or the vendor's own link. A request
 * can keep less than its app does, never more.
 */
export interface KeepOutputsOptions {
  keepOutputs?: false;
}

/**
 * Whom a request is for, among your own customers, and how it is tagged. A
 * customer's budget, block and spend (`endUsers`, `spend.report`) hold only
 * for the requests that name them.
 */
export interface AttributionOptions {
  /** Your customer's id, in any alphabet (`X-Litegen-End-User`). litegen registers it when it first sees it. */
  endUser?: string;
  /** Labels to split spend by: `spend.report({ groupBy: "tag" })` (`X-Litegen-Tags`). */
  tags?: string[];
}

/** Options for the three `estimateCost`. */
export type QuoteOptions = RequestOptions & AttributionOptions;

/** What every billed call takes. */
type SubmitOptions = RequestOptions & IdempotencyOptions & KeepOutputsOptions & AttributionOptions;

/** Options for `images.generate` and `images.segment`. */
export interface ImageGenerateOptions extends RequestOptions, IdempotencyOptions, KeepOutputsOptions, AttributionOptions {}

/**
 * Options for `images.submit` (docs/async-images.md): `waitSeconds` lets the
 * server wait that long for the vendor's job before answering 202; omitted,
 * it answers as soon as the vendor has the job.
 */
export interface ImageSubmitOptions extends ImageGenerateOptions {
  waitSeconds?: number;
}

/** The 202 answer of `images.submit`: the generation litegen delivers the image to. */
export type ImageGenerationAccepted = Schemas["ImageGenerationAccepted"];

/**
 * What `images.submit` answers: the image, when its job finished within the
 * wait (or the model's vendor answers at once), or the generation to come —
 * `images.waitForCompletion(id)` waits for that one.
 */
export type ImageSubmitResult = ImageResponse | ImageGenerationAccepted;

/** Whether `images.submit` answered with the generation to come rather than the image. */
export function isAccepted(r: ImageSubmitResult): r is ImageGenerationAccepted {
  return (r as ImageGenerationAccepted).object === "image.generation";
}

/** An image generation and how far it is (`images.getStatus`): the picture as `images.generate` answers it, once there is one. */
export type ImageGenerationState = Schemas["ImageGenerationState"];

/** How the client waits for a job, and how it asks for its state. */
export interface PollOptions extends WaitForCompletionOptions {
  /** Headers of each request, over the client's own. */
  headers?: Record<string, string>;
  /** Milliseconds each request may take, in place of the client's `timeoutMs`: here, `timeoutMs` is how long to wait for the job. */
  requestTimeoutMs?: number;
}

/** Options for `videos.generate` and `models3d.generate`: the wait for the job, and what its submit takes. */
export type JobGenerateOptions = PollOptions & IdempotencyOptions & KeepOutputsOptions & AttributionOptions & Pick<RequestOptions, "maxRetries">;

/** The options of a call that may be given a bare `AbortSignal` in their place, as it once took nothing else. */
function optionsOf<O extends RequestOptions>(given: AbortSignal | O | undefined): Partial<O> {
  return isAbortSignal(given) ? ({ signal: given } as Partial<O>) : (given ?? {});
}

/** Text for a header, which `fetch` takes as one character a byte: UTF-8, as litegen reads it. */
const inUtf8 = (text: string) => Array.from(new TextEncoder().encode(text), (byte) => String.fromCharCode(byte)).join("");

function attributionHeaders({ endUser, tags = [] }: AttributionOptions): Record<string, string> {
  const split = tags.find((tag) => tag.includes(","));
  if (split !== undefined) throw new TypeError(`The tag '${split}' holds a comma, which would make two of it`);
  return {
    ...(endUser ? { "X-Litegen-End-User": inUtf8(endUser) } : {}),
    ...(tags.length > 0 ? { "X-Litegen-Tags": inUtf8(tags.join(",")) } : {}),
  };
}

class ImagesNamespace {
  constructor(private readonly client: LiteGenClient) {}
  /** `opts` may also be a bare `AbortSignal`, as before the options object existed. */
  async generate(req: ImageRequest, opts?: AbortSignal | ImageGenerateOptions): Promise<ImageResponse> {
    return (await this.client.submit<ImageResponse>("POST", "/v1/images/generations", req, optionsOf(opts))).body;
  }
  /**
   * Generate an image without waiting for a slow vendor job (`Prefer:
   * respond-async`, RFC 7240): the image itself when the job beat the wait,
   * else the generation it will be delivered to. A model whose vendor
   * answers at once, or a request that keeps nothing, is answered as by
   * `generate`.
   *
   * ```ts
   * const r = await client.images.submit({ model: "bfl/flux-pro-1.1", prompt: "a lighthouse" });
   * const image = isAccepted(r) ? await client.images.waitForCompletion(r.id) : r;
   * console.log(image.data[0]?.url);
   * ```
   */
  async submit(req: ImageRequest, opts: ImageSubmitOptions = {}): Promise<ImageSubmitResult> {
    const wait = opts.waitSeconds === undefined ? "" : `, wait=${Math.max(0, Math.floor(opts.waitSeconds))}`;
    const headers = withHeaders({ Prefer: `respond-async${wait}` }, opts.headers);
    return (await this.client.submit<ImageSubmitResult>("POST", "/v1/images/generations", req, { ...opts, headers })).body;
  }
  /**
   * Quote an image request without running it (`POST /v1/images/cost`). It
   * runs the generation's own validation and calls no vendor: a request this
   * refuses, `generate` refuses too.
   */
  estimateCost(req: ImageRequest, opts?: AbortSignal | QuoteOptions): Promise<CostEstimate> {
    return this.client.quote("POST", "/v1/images/cost", req, opts);
  }
  /**
   * Masks for what point, box or text prompts select (PixelGenie L7), answered
   * at once. Like a generation, `strict: false` drops a field the request has
   * no such name for instead of refusing it, and names it in
   * `X-Litegen-Dropped-Params` ({@link LiteGenClientOptions.onResponse}).
   */
  async segment(req: SegmentRequest, opts: ImageGenerateOptions = {}): Promise<SegmentResponse> {
    return (await this.client.submit<SegmentResponse>("POST", "/v1/images/segmentations", req, opts)).body;
  }
  /** An image that `submit` didn't wait for, or whose `generate` ran out of time, and how far it is (`GET /v1/images/{id}`). */
  getStatus(id: string, signal?: AbortSignal): Promise<ImageGenerationState> {
    return this.client.request("GET", `/v1/images/${encodeURIComponent(id)}`, undefined, signal);
  }
  /** Wait for such an image until it is there, failed or cancelled: one that failed is resolved to, with its `error`. */
  waitForCompletion(id: string, opts?: PollOptions): Promise<ImageGenerationState> {
    return lastUpdate(this.poll(id, opts));
  }
  /** The same wait, read by read: `for await (const update of client.images.poll(id)) { ... }`. */
  poll(id: string, opts: PollOptions = {}): AsyncGenerator<ImageGenerationState, ImageGenerationState, void> {
    return pollWithin(id, (image, leftMs) => this.client.readState<ImageGenerationState>("GET", `/v1/images/${encodeURIComponent(image)}`, opts, leftMs), opts, "image");
  }
}

/** What a generation POST returned: its body, plus anything lax mode dropped. */
export interface JobSubmission<T> {
  body: T;
  /**
   * Parsed `X-Litegen-Dropped-Params` ({@link parseDroppedParams}); empty when
   * nothing was dropped.
   */
  droppedParams: string[];
}

/**
 * The shape every async generation handle shares: submit once, then poll the
 * job to a terminal status. {@link VideoJob} and {@link Model3dJob} are this
 * class under their own response type rather than copies of each other, so a
 * fix to how a job submits or polls lands in both.
 *
 * A promise of the final completed / failed / cancelled job, and
 * async-iterable (yields every poll, including the terminal one). There's no
 * SSE on the wire — it submits then polls under the hood. Submission is lazy
 * and memoized: the POST fires on first use, exactly once.
 */
export class GenerationJob<T extends { id: string }> implements Promise<T>, AsyncIterable<T> {
  readonly [Symbol.toStringTag] = "GenerationJob";
  private submission?: Promise<JobSubmission<T>>;
  private submittedBody?: Promise<T>;
  private completion?: Promise<T>;

  /**
   * @internal Jobs come from `client.videos.generate` / `client.models3d.generate`;
   * constructing one directly is not part of the public API.
   */
  constructor(
    private readonly submitFn: () => Promise<JobSubmission<T>>,
    private readonly pollFn: (id: string) => AsyncGenerator<T, T, void>,
  ) {}

  private submit(): Promise<JobSubmission<T>> {
    if (!this.submission) this.submission = this.submitFn();
    return this.submission;
  }

  /** The initial submit response (id, status) — does not wait for completion. */
  get submitted(): Promise<T> {
    if (!this.submittedBody) this.submittedBody = this.submit().then((s) => s.body);
    return this.submittedBody;
  }

  /**
   * What the server dropped rather than refused, because the request set
   * `strict: false`: params the model does not take and fields the request
   * has no such name for, one inside an object by its path — e.g. `["rig",
   * "reference_images[view-top]", "animations[0].duration"]`. The header
   * lists at most 32 names; a last `+N more` counts the rest. Always empty
   * under `strict: true`, which refuses them with a 400 instead. Resolves
   * once the job is submitted (submitting it if nothing else has yet).
   */
  get droppedParams(): Promise<string[]> {
    return this.submit().then((s) => s.droppedParams);
  }

  then<TResult1 = T, TResult2 = never>(
    onfulfilled?: ((value: T) => TResult1 | PromiseLike<TResult1>) | null,
    onrejected?: ((reason: any) => TResult2 | PromiseLike<TResult2>) | null,
  ): Promise<TResult1 | TResult2> {
    return this.completed().then(onfulfilled, onrejected);
  }

  catch<TResult = never>(onrejected?: ((reason: any) => TResult | PromiseLike<TResult>) | null): Promise<T | TResult> {
    return this.completed().catch(onrejected);
  }

  finally(onfinally?: (() => void) | null): Promise<T> {
    return this.completed().finally(onfinally);
  }

  async *[Symbol.asyncIterator](): AsyncGenerator<T, void, void> {
    const job = await this.submitted;
    yield* this.pollFn(job.id);
  }

  /** The wait for the job, one for all who wait. After one that ran out of time, the next starts anew: the job runs on. */
  private completed(): Promise<T> {
    if (!this.completion) {
      const completion = this.submitted.then((job) => lastUpdate(this.pollFn(job.id)));
      this.completion = completion;
      completion.catch(() => (this.completion = undefined));
    }
    return this.completion;
  }
}

/** A job's options as its submit takes them: `timeoutMs` is there how long to wait for the job. */
function submitOptions({ requestTimeoutMs, ...opts }: JobGenerateOptions): SubmitOptions & Pick<SendOptions, "timeoutOption"> {
  return { ...opts, timeoutMs: requestTimeoutMs, timeoutOption: "requestTimeoutMs" };
}

/** A generation POST's body, with its dropped-params header parsed alongside. */
async function withDroppedParams<T>(
  response: Promise<{ body: T; headers: Headers }>,
): Promise<JobSubmission<T>> {
  const { body, headers } = await response;
  return { body, droppedParams: parseDroppedParams(headers.get(DROPPED_PARAMS_HEADER)) };
}

/**
 * Handle returned by `videos.generate`. Video generation is async, so this is
 * both awaitable and async-iterable:
 *
 * ```ts
 * // await → the final completed / failed / cancelled job
 * const video = await client.videos.generate({ ... });
 * console.log(video.video_url);
 *
 * // for await → stream progress (each update carries the unified 0–100 progress)
 * for await (const update of client.videos.generate({ ... })) {
 *   console.log(`${update.status} — ${update.progress}%`);
 * }
 * ```
 *
 * Use `await job.submitted` if you only want the initial job id without
 * waiting, and `await job.droppedParams` to see what lax mode dropped.
 */
export class VideoJob extends GenerationJob<VideoResponse> {}

class VideosNamespace {
  constructor(private readonly client: LiteGenClient) {}
  /**
   * Submit a video job (`POST /v1/videos/generations`). The returned
   * {@link VideoJob} is awaitable (resolves to the finished job) and
   * async-iterable (streams progress).
   */
  generate(req: VideoRequest, opts: JobGenerateOptions = {}): VideoJob {
    return new VideoJob(
      () => withDroppedParams(this.client.submit<VideoResponse>("POST", "/v1/videos/generations", req, submitOptions(opts))),
      (id) => this.poll(id, opts),
    );
  }
  /**
   * Quote a video request without running it (`POST /v1/videos/cost`). It
   * runs the generation's own validation and calls no vendor: a request this
   * refuses, `generate` refuses too.
   */
  estimateCost(req: VideoRequest, opts?: AbortSignal | QuoteOptions): Promise<CostEstimate> {
    return this.client.quote("POST", "/v1/videos/cost", req, opts);
  }
  /** Current state of a video job (`GET /v1/videos/{id}`). */
  getStatus(id: string, signal?: AbortSignal): Promise<VideoResponse> {
    return this.client.request("GET", `/v1/videos/${encodeURIComponent(id)}`, undefined, signal);
  }
  waitForCompletion(id: string, opts?: PollOptions): Promise<VideoResponse> {
    return lastUpdate(this.poll(id, opts));
  }
  /**
   * Stream progress updates for a video job as an async iterable:
   * `for await (const update of client.videos.poll(job.id)) { ... }`.
   * Yields each poll (incl. the terminal one); `update.progress` is the unified
   * 0–100 value.
   */
  poll(id: string, opts: PollOptions = {}): AsyncGenerator<VideoResponse, VideoResponse, void> {
    return pollWithin(id, (video, leftMs) => this.client.readState<VideoResponse>("GET", `/v1/videos/${encodeURIComponent(video)}`, opts, leftMs), opts, "video");
  }
}

/**
 * Handle returned by `models3d.generate`. 3D generation is always async, so
 * this is both awaitable and async-iterable — the same shape as {@link VideoJob}:
 *
 * ```ts
 * const job = await client.models3d.generate({ model, prompt, output_formats: ["glb", "obj"] });
 * if (job.status === "completed") {
 *   const glb = job.assets?.find((a) => a.kind === "mesh" && a.format === "glb");
 * }
 *
 * for await (const update of client.models3d.generate({ ... })) {
 *   console.log(`${update.status} — ${update.progress}%`);
 * }
 * ```
 *
 * `output_formats` is a promise, not a hint: a `completed` job carries a
 * `kind: "mesh"` asset for every format it asked for (plus any texture and
 * preview files), each with an absolute URL. A job that could not deliver one
 * ends `failed` with `error` set — there is no partial success to check for.
 * Polling defaults to {@link MODEL3D_DEFAULT_TIMEOUT_MS}.
 */
export class Model3dJob extends GenerationJob<Model3dResponse> {}

/** `client.models3d` — the 3D family (`/v1/models3d/*`). */
class Models3dNamespace {
  constructor(private readonly client: LiteGenClient) {}
  /**
   * Submit a 3D job (`POST /v1/models3d/generations`). The returned
   * {@link Model3dJob} is awaitable (resolves to the finished job) and
   * async-iterable (streams progress). Validation failures — an unsupported
   * format, too many formats for the model, a missing required reference
   * image — reject before the provider is called, so they cost nothing.
   */
  generate(req: Model3dRequest, opts: JobGenerateOptions = {}): Model3dJob {
    return new Model3dJob(
      () => withDroppedParams(this.client.submit<Model3dResponse>("POST", "/v1/models3d/generations", req, submitOptions(opts))),
      (id) => this.poll(id, opts),
    );
  }
  /**
   * Quote a 3D job without running it (`POST /v1/models3d/cost`). It runs the
   * generation's own validation and calls no vendor: a request this refuses,
   * `generate` refuses too.
   */
  estimateCost(req: Model3dRequest, opts?: AbortSignal | QuoteOptions): Promise<CostEstimate> {
    return this.client.quote("POST", "/v1/models3d/cost", req, opts);
  }
  /** One poll of a 3D job (`GET /v1/models3d/{id}`). */
  getStatus(id: string, signal?: AbortSignal): Promise<Model3dResponse> {
    return this.client.request("GET", `/v1/models3d/${encodeURIComponent(id)}`, undefined, signal);
  }
  /** Poll a submitted 3D job until it is completed, failed or cancelled. */
  waitForCompletion(id: string, opts?: PollOptions): Promise<Model3dResponse> {
    return lastUpdate(this.poll(id, opts));
  }
  /**
   * Stream progress updates for a 3D job as an async iterable:
   * `for await (const update of client.models3d.poll(job.id)) { ... }`.
   * Yields each poll (incl. the terminal one); `update.progress` is the unified
   * 0–100 value. Cancel a job with `client.generations.cancel(id)`.
   */
  poll(id: string, opts: PollOptions = {}): AsyncGenerator<Model3dResponse, Model3dResponse, void> {
    return pollWithin(
      id,
      (job, leftMs) => this.client.readState<Model3dResponse>("GET", `/v1/models3d/${encodeURIComponent(job)}`, opts, leftMs),
      withModel3dDefaults(opts),
      MODEL3D_KIND,
    );
  }
  /**
   * Convert a mesh file you already have to another container
   * (`POST /v1/utils/models3d/convert`). A standalone utility: no provider,
   * no generation, nothing billed.
   *
   * ```ts
   * const { blob, filename } = await client.models3d.convert(glbBytes, { from: "glb", to: "stl" });
   * ```
   *
   * A model that comes with other files (an OBJ's `.mtl` and textures, a glTF's
   * `.bin`) goes in as one zip of them, `from` being the model's own format.
   *
   * Rejects with `LiteGenAPIError` on a pair the converter does not support
   * (400 `format_unsupported`, `param` says which), a file that is not a `from`
   * file (400 `format_mismatch`), one over the size cap (413), a mesh it
   * cannot read or convert (422 `mesh_malformed` / `mesh_unsupported` /
   * `mesh_empty`), or 503 `server_at_capacity` (`retryAfterMs` set) while every
   * conversion slot is busy or too many uploads are arriving at once.
   */
  async convert(input: RawBody, opts: ConvertModel3dOptions): Promise<Model3dConversion> {
    const content = contentOf(input, "models3d.convert");
    const query = new URLSearchParams({ from: opts.from, to: opts.to });
    for (const [name, value] of [
      ["units", opts.units],
      ["up", opts.up],
      ["from_units", opts.fromUnits],
      ["from_up", opts.fromUp],
      ["fbx_color_space", opts.fbxColorSpace],
      ["package", opts.package],
      ["ktx2_textures", opts.ktx2Textures],
      ["fbx_light_units", opts.fbxLightUnits],
      ["usd_light_units", opts.usdLightUnits],
      ["fbx_encoding", opts.fbxEncoding],
      ["dae_morphs", opts.daeMorphs],
      ["usdz_root", opts.usdzRoot],
      ["usd_clips", opts.usdClips],
    ] as const) {
      if (value !== undefined) query.set(name, value);
    }
    const { body: blob, headers } = await this.client.send("POST", `/v1/utils/models3d/convert?${query.toString()}`, (res) => res.blob(), {
      body: content,
      signal: opts.signal,
      headers: { "Content-Type": "application/octet-stream" },
      timeoutMs: opts.timeoutMs,
    });
    return {
      blob,
      format: opts.to,
      filename:
        dispositionFilename(headers.get("content-disposition")) ??
        (opts.package === "zip" ? `model.${opts.to}.zip` : `model.${opts.to}`),
      // Same comma-joined shape as the dropped-params header, so the same parser.
      losses: parseDroppedParams(headers.get(CONVERSION_LOSSES_HEADER)),
      warnings: (headers.get(CONVERSION_WARNINGS_HEADER) ?? "").split("; ").filter((w) => w.length > 0),
    };
  }
  /**
   * What the converter accepts (`GET /v1/utils/models3d/formats`): the
   * containers usable as both `from` and `to` — any pair converts — and the
   * largest input it takes. Today every `Model3dFormat`; it follows litegen's
   * converter, so read it rather than hard-coding it.
   */
  convertFormats(signal?: AbortSignal): Promise<Schemas["Model3dConvertFormats"]> {
    return this.client.request("GET", "/v1/utils/models3d/formats", undefined, signal);
  }
}

/** True for an AbortSignal from any realm (polyfilled fetch brings its own). */
function isAbortSignal(v: unknown): v is AbortSignal {
  return (
    typeof v === "object" &&
    v !== null &&
    typeof (v as AbortSignal).aborted === "boolean" &&
    typeof (v as AbortSignal).addEventListener === "function"
  );
}

/** What narrows a list, and its signal, which may stand in the other's place: it did before there was anything to narrow by. */
function narrowed<F extends object>(opts: AbortSignal | F | undefined, signal: AbortSignal | undefined): [Partial<F>, AbortSignal | undefined] {
  return isAbortSignal(opts) ? [{}, opts] : [opts ?? {}, signal];
}

class ModelsNamespace {
  constructor(private readonly client: LiteGenClient) {}
  /**
   * The models the caller may use (`GET /v1/models`), optionally narrowed to
   * one family, `models.list({ media_type: "model3d" })`, or one vendor,
   * `models.list({ provider: "fal" })`. `{ available: true }`
   * leaves out the ones whose provider isn't set up; `{ all: true }` lists
   * every model the gateway serves. `models.list(signal)` — the original
   * signature — still works.
   */
  async list(
    opts?: ListModelsOptions | AbortSignal,
    signal?: AbortSignal,
  ): Promise<ModelInfo[]> {
    const [options, sig] = narrowed(opts, signal);
    const query = new URLSearchParams();
    addFilters(query, {
      media_type: options.media_type,
      provider: options.provider,
      all: options.all || undefined,
      available: options.available || undefined,
      supports: options.supports && [options.supports].flat().join(","),
      task: options.task,
    });
    const qs = query.toString();
    const resp = qs
      ? await this.client.request<ModelListResponse>("GET", `/v1/models?${qs}`, undefined, sig)
      : await this.client.request<ModelListResponse>("GET", "/v1/models", undefined, sig);
    return resp.data;
  }
  /**
   * One model's full capability schema (`GET /v1/models/{id}`): its params
   * with their allowed values, the fields litegen applies to it itself
   * (`litegen_params`, in the same shape), prompt rules, reference-image
   * roles and provider passthrough keys with their types (`extra_allowlist`,
   * `extra_params`) — everything needed to build a valid request.
   */
  get(id: string, signal?: AbortSignal): Promise<ModelSchema> {
    return this.client.request("GET", `/v1/models/${encodeURIComponent(id)}`, undefined, signal);
  }
  /** Alias kept for compatibility with older callers. */
  getSchema(id: string, signal?: AbortSignal): Promise<ModelSchema> {
    return this.get(id, signal);
  }
}

class ProvidersNamespace {
  constructor(private readonly client: LiteGenClient) {}
  /** Catalog of providers and the credential fields each one needs. Drives the
   *  dashboard's dynamic credential form so it never hard-codes per-provider knowledge. */
  list(signal?: AbortSignal): Promise<ProviderCatalogEntry[]> {
    return this.client.request("GET", "/v1/providers", undefined, signal);
  }
}

/** A `/health` body (the report a 503 also carries when a provider is down). */
function isHealthBody(body: unknown): body is HealthResponse {
  const b = body as Partial<HealthResponse> | null | undefined;
  return typeof b?.status === "string" && Array.isArray(b.providers) && typeof b.cache === "object" && b.cache !== null;
}

/** How the server is right now: a question asked once, whatever `maxRetries` says. */
class HealthNamespace {
  constructor(private readonly client: LiteGenClient) {}
  /**
   * Each provider set up with the gateway's own keys, checked side by side
   * (`GET /health`): one entry per provider and `modality`. It reports on the
   * deployment's own keys, so it takes the master key, or in single-tenant
   * mode the `read` scope in the deployment's org; other credentials get 403.
   */
  async check(signal?: AbortSignal): Promise<HealthResponse> {
    try {
      return await this.client.request<HealthResponse>("GET", "/health", undefined, { signal, maxRetries: 0 });
    } catch (err) {
      // A provider that did not check healthy makes it a 503 with the same
      // body (`status: "degraded"`, each provider's answer): the report, not a
      // failure. A 503 without that body (something in front of the gateway,
      // the server at capacity) and any other refusal still throw.
      if (err instanceof LiteGenAPIError && err.status === 503 && isHealthBody(err.body)) return err.body;
      throw err;
    }
  }
  /** Alias used by Health page. */
  get(signal?: AbortSignal): Promise<HealthResponse> {
    return this.check(signal);
  }
  live(signal?: AbortSignal): Promise<LivenessResponse> {
    return this.client.request("GET", "/health/live", undefined, { signal, maxRetries: 0 });
  }
  /**
   * The readiness probe (`GET /health/ready`, no auth): ready when the
   * database answers. No vendor is called; `checks.providers` names the
   * providers set up with the gateway's own keys, which {@link check} checks.
   * Not ready is a 503, thrown as `LiteGenAPIError`.
   */
  ready(signal?: AbortSignal): Promise<ReadinessResponse> {
    return this.client.request("GET", "/health/ready", undefined, { signal, maxRetries: 0 });
  }
}

/** Append what is given of `filters`, each by its own name. */
function addFilters(params: URLSearchParams, filters: Record<string, string | boolean | undefined>): void {
  for (const [name, value] of Object.entries(filters)) if (value !== undefined && value !== "") params.set(name, String(value));
}

/** Append `metadata.<key>=<value>` for each pair a request's metadata must hold. */
function applyMetadataFilter(params: URLSearchParams, metadata?: Record<string, string>): void {
  for (const [k, v] of Object.entries(metadata ?? {})) params.set(`metadata.${k}`, v);
}

class StatsNamespace {
  constructor(private readonly client: LiteGenClient) {}
  /** Usage stats for the caller's org (and app) over the last 30 days, or `days`, optionally narrowed by `metadata`. */
  get(opts?: GetStatsOptions, signal?: AbortSignal): Promise<ProxyStats>;
  /** The pre-filter form, kept so existing `get(signal)` calls compile. */
  get(signal?: AbortSignal): Promise<ProxyStats>;
  get(a?: GetStatsOptions | AbortSignal, b?: AbortSignal): Promise<ProxyStats> {
    const [opts, signal] = narrowed(a, b);
    const params = new URLSearchParams();
    if (opts.days !== undefined) params.set("days", String(opts.days));
    addFilters(params, { org_id: opts.org_id });
    applyMetadataFilter(params, opts.metadata);
    return this.client.request("GET", `/v1/stats?${params.toString()}`, undefined, signal);
  }
}

/** The query of a list as a CSV file: page `page` of it, or the first. */
function exportParams(page: number | undefined): URLSearchParams {
  return new URLSearchParams({ format: "csv", ...(page ? { page: String(page) } : {}) });
}

/** Append the filters of the request log, for its list and its CSV export alike. */
function applyLogFilters(params: URLSearchParams, opts: ExportLogsOptions): void {
  const { id, model, provider, status, media_type, key_id, user_id, end_user, tag, from, to, org_id } = opts;
  addFilters(params, { id, model, provider, status, media_type, key_id, user_id, end_user, tag, from, to, org_id });
  applyMetadataFilter(params, opts.metadata);
}

/** Append the filters of the audit log, for its list and its CSV export alike. */
function applyAuditFilters(params: URLSearchParams, { actor, actor_key_id, target_id, action, from, to, org_id }: ExportAuditLogOptions): void {
  addFilters(params, { actor, actor_key_id, target_id, action, from, to, org_id });
}

class LogsNamespace {
  constructor(private readonly client: LiteGenClient) {}
  list(opts: GetLogsOptions = {}, signal?: AbortSignal): PagedList<RequestLog> {
    const { per_page = 50 } = opts;
    return pagedList((page) => {
      const params = new URLSearchParams({ page: String(page), per_page: String(per_page) });
      applyLogFilters(params, opts);
      return this.client.request<PaginatedResponse<RequestLog>>("GET", `/v1/logs?${params.toString()}`, undefined, signal);
    }, opts.page, (log) => log.id);
  }
  /**
   * Download the request logs as CSV for the given filters. Hits the same
   * `/v1/logs` endpoint with `format=csv` and returns the body as a {@link Blob}.
   * Reuses the client's auth + active-tenant headers, so the export is scoped
   * to the caller's active org/app (not the server-side first-org fallback).
   * A file holds 10,000 rows, `page` 1 the newest. One that isn't all of them
   * says so in the answer's `X-Litegen-Truncated` header (`10000 of 12345`),
   * which the client's `onResponse` sees. The client's `timeoutMs` bounds each
   * silence of the download, not its length.
   */
  exportCsv(opts: ExportLogsOptions = {}, signal?: AbortSignal): Promise<Blob> {
    const params = exportParams(opts.page);
    applyLogFilters(params, opts);
    return this.client.requestBlob("GET", `/v1/logs?${params.toString()}`, signal, "CSV");
  }
  /**
   * One request's row, as `list` shows it. Its id is the generation's when the
   * request made one. The master key names another organization with `org_id`.
   */
  get(id: string, opts?: AbortSignal | Pick<GetLogsOptions, "org_id">, signal?: AbortSignal): Promise<RequestLog> {
    const [{ org_id }, sig] = narrowed(opts, signal);
    const params = new URLSearchParams();
    addFilters(params, { org_id });
    return this.client.request("GET", `/v1/logs/${encodeURIComponent(id)}?${params.toString()}`, undefined, sig);
  }
  getArtifact(id: string, signal?: AbortSignal): Promise<RequestArtifact> {
    return this.client.request(
      "GET",
      `/v1/logs/${encodeURIComponent(id)}/artifact`,
      undefined,
      signal,
    );
  }
}

class KeyLimitsNamespace {
  constructor(private readonly client: LiteGenClient) {}
  get(keyId: string, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("GET", `/v1/keys/${encodeURIComponent(keyId)}/limits`, undefined, signal);
  }
  /** Replace the key's budget window, soft budget, model allowlist, rpm and parallel caps. */
  set(keyId: string, limits: LimitsInput, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("PUT", `/v1/keys/${encodeURIComponent(keyId)}/limits`, limits, signal);
  }
  delete(keyId: string, signal?: AbortSignal): Promise<DeletedResponse> {
    return this.client.request("DELETE", `/v1/keys/${encodeURIComponent(keyId)}/limits`, undefined, signal);
  }
  /** Zero the key's spend for the current window. */
  resetSpend(keyId: string, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("POST", `/v1/keys/${encodeURIComponent(keyId)}/limits/reset`, undefined, signal);
  }
}

class KeysNamespace {
  readonly limits: KeyLimitsNamespace;
  constructor(private readonly client: LiteGenClient) {
    this.limits = new KeyLimitsNamespace(client);
  }
  /**
   * Create a key (`POST /v1/keys`). A 400 names an unknown scope, or is
   * `invalid_webhook_url`: a `webhook_url` the key may not use (a public
   * address, unless in single-tenant mode the key is the deployment's own).
   */
  create(body: CreateKeyBody | string, signal?: AbortSignal): Promise<ApiKeyCreatedResponse> {
    // Accept either a full body object or just a name string for back-compat.
    const reqBody = typeof body === "string" ? { name: body } : body;
    return this.client.request("POST", "/v1/keys", reqBody, signal);
  }
  /** Every key of the application one acts in, newest first, or those a search leaves. */
  list(opts?: AbortSignal | ListKeysOptions, signal?: AbortSignal): Promise<ApiKeyInfo[]> {
    const [{ q, status }, sig] = narrowed(opts, signal);
    const params = new URLSearchParams();
    addFilters(params, { q, status });
    return everyRow(this.client, `/v1/keys?${params.toString()}`, (key) => key.id, sig);
  }
  /** The key this client acts with: whose it is, where it acts and what it may do (`GET /v1/auth/key`). */
  current(signal?: AbortSignal): Promise<KeyIdentity> {
    return this.client.request("GET", "/v1/auth/key", undefined, signal);
  }
  /** One key's detail (`GET /v1/keys/{id}`). */
  get(id: string, signal?: AbortSignal): Promise<ApiKeyDetail> {
    return this.client.request("GET", `/v1/keys/${encodeURIComponent(id)}`, undefined, signal);
  }
  /** Refuse every request made with this key until {@link unblock}ed. */
  block(id: string, signal?: AbortSignal): Promise<KeyActiveResponse> {
    return this.client.request("POST", `/v1/keys/${encodeURIComponent(id)}/block`, undefined, signal);
  }
  unblock(id: string, signal?: AbortSignal): Promise<KeyActiveResponse> {
    return this.client.request("POST", `/v1/keys/${encodeURIComponent(id)}/unblock`, undefined, signal);
  }
  /**
   * Edit a key (`PATCH /v1/keys/{id}`). A 400 names an unknown scope or is
   * `invalid_webhook_url`; a 403 `forbidden_permission` says the caller may not
   * edit this key, and a 403 `forbidden` that they may not grant a scope it
   * lists, or that the key's owner can't hold one (`admin` unless their role
   * can grant it, `generate` for a Viewer), since a key acts for its owner.
   * {@link PatchKeyBody.is_active} has two refusals more. The key is unchanged
   * after any of them.
   */
  patch(id: string, body: PatchKeyBody, signal?: AbortSignal): Promise<ApiKeyDetail> {
    // Server returns ApiKeyDetail (key_prefix; no public_id/app_id) — not ApiKeyInfo.
    return this.client.request("PATCH", `/v1/keys/${encodeURIComponent(id)}`, body, signal);
  }
  revoke(id: string, signal?: AbortSignal): Promise<RevokeKeyResponse> {
    return this.client.request("DELETE", `/v1/keys/${encodeURIComponent(id)}`, undefined, signal);
  }
  /** Alias: plan calls `client.keys.delete` */
  delete(id: string, signal?: AbortSignal): Promise<RevokeKeyResponse> {
    return this.revoke(id, signal);
  }
  rotate(id: string, signal?: AbortSignal): Promise<RotatedKeyResponse> {
    // Server returns RotatedKeyResponse (no created_at) — not ApiKeyCreatedResponse.
    return this.client.request("POST", `/v1/keys/${encodeURIComponent(id)}/rotate`, undefined, signal);
  }
  /**
   * Send the key's webhook a test delivery (`POST /v1/keys/{id}/test-webhook`).
   * A 400 is `no_webhook_configured`, or `invalid_webhook_url`: a `webhook_url`
   * the key may not use any more (its owner was demoted or left).
   */
  testWebhook(id: string, signal?: AbortSignal): Promise<TestWebhookResponse> {
    return this.client.request("POST", `/v1/keys/${encodeURIComponent(id)}/test-webhook`, undefined, signal);
  }
  /**
   * The key's webhook deliveries, newest first
   * (`GET /v1/keys/{id}/webhook-deliveries`). What `payload_json` holds
   * depends on the reader: see {@link WebhookDelivery}.
   */
  listWebhookDeliveries(id: string, opts: ListWebhookDeliveriesOptions = {}, signal?: AbortSignal): PagedList<WebhookDelivery> {
    const { per_page = 20 } = opts;
    return pagedList((page) => this.client.request<PaginatedResponse<WebhookDelivery>>(
      "GET", `/v1/keys/${encodeURIComponent(id)}/webhook-deliveries?page=${page}&per_page=${per_page}`, undefined, signal,
    ), opts.page, (attempt) => attempt.id);
  }
  /**
   * One attempt of a webhook delivery, all of it
   * (`GET /v1/keys/{id}/webhook-deliveries/{attempt_id}`): what its row in
   * {@link listWebhookDeliveries} leaves out because it is long, and names in
   * `left_out`. `attemptId` is the row's own `id`, not its `delivery_id`.
   */
  getWebhookDelivery(id: string, attemptId: string, signal?: AbortSignal): Promise<WebhookDelivery> {
    return this.client.request(
      "GET",
      `/v1/keys/${encodeURIComponent(id)}/webhook-deliveries/${encodeURIComponent(attemptId)}`,
      undefined,
      signal,
    );
  }
  /**
   * Send one of the key's webhook deliveries again
   * (`POST /v1/keys/{id}/webhook-deliveries/{delivery_id}/redeliver`): a fresh
   * series of attempts under the same delivery id (`delivery_id` in
   * {@link listWebhookDeliveries}), answered 202 with the delivery's state.
   * A delivery still being sent is a 409 `delivery_pending`; one redelivered
   * less than a minute ago a 429 `redeliver_too_soon` (`retryAfterMs` set).
   */
  redeliverWebhookDelivery(id: string, deliveryId: string, signal?: AbortSignal): Promise<WebhookDeliveryState> {
    return this.client.request(
      "POST",
      `/v1/keys/${encodeURIComponent(id)}/webhook-deliveries/${encodeURIComponent(deliveryId)}/redeliver`,
      undefined,
      signal,
    );
  }
}

class CacheNamespace {
  constructor(private readonly client: LiteGenClient) {}
  /**
   * Empty the response cache (`DELETE /v1/cache`). With Redis, a 503
   * `cache_clear_incomplete` (`retryAfterMs` 1 s) says only this replica's
   * cache was emptied and the shared one was not, so the other replicas keep
   * their answers: call it again once Redis answers.
   */
  clear(signal?: AbortSignal): Promise<CacheClearedResponse> {
    return this.client.request("DELETE", "/v1/cache", undefined, signal);
  }
}

class AuthNamespace {
  constructor(private readonly client: LiteGenClient) {}

  /** GET /v1/auth/config — public; reports which auth methods are enabled. */
  config(signal?: AbortSignal): Promise<AuthConfigResponse> {
    return this.client.request("GET", "/v1/auth/config", undefined, signal);
  }
  signup(req: SignupRequest, signal?: AbortSignal): Promise<AuthResponse> {
    return this.client.request("POST", "/v1/auth/signup", req, signal);
  }
  login(req: LoginRequest, signal?: AbortSignal): Promise<AuthResponse> {
    return this.client.request("POST", "/v1/auth/login", req, signal);
  }
  logout(signal?: AbortSignal): Promise<void> {
    return this.client.request("POST", "/v1/auth/logout", undefined, signal);
  }
  /**
   * GET /v1/auth/me — the signed-in person: each organization they belong to
   * with their `role` there and the `permissions` it holds, worked out as the
   * server checks every request (the deployment's own, such as
   * `system:config`, only in a single-tenant deployment's default
   * organization), and the `active_org` and `active_app` the request acts in.
   * Offer what `permissions` lists; the server still checks each call.
   */
  me(signal?: AbortSignal): Promise<MeResponse> {
    return this.client.request("GET", "/v1/auth/me", undefined, signal);
  }
  csrf(signal?: AbortSignal): Promise<CsrfResponse> {
    return this.client.request("GET", "/v1/auth/csrf", undefined, signal);
  }
  passwordResetRequest(req: PasswordResetRequestBody, signal?: AbortSignal): Promise<unknown> {
    return this.client.request("POST", "/v1/auth/password-reset/request", req, signal);
  }
  passwordResetConfirm(req: PasswordResetConfirmBody, signal?: AbortSignal): Promise<void> {
    return this.client.request("POST", "/v1/auth/password-reset/confirm", req, signal);
  }
  oauthGithubStart(signal?: AbortSignal): Promise<void> {
    return this.client.request("GET", "/v1/auth/oauth/github/start", undefined, signal);
  }
  oauthGoogleStart(signal?: AbortSignal): Promise<void> {
    return this.client.request("GET", "/v1/auth/oauth/google/start", undefined, signal);
  }
  getInvitation(token: string, signal?: AbortSignal): Promise<InvitationView> {
    return this.client.request(
      "GET",
      `/v1/auth/invitations/${encodeURIComponent(token)}`,
      undefined,
      signal,
    );
  }
  acceptInvitation(token: string, req: AcceptInvitationRequest, signal?: AbortSignal): Promise<AuthResponse> {
    return this.client.request(
      "POST",
      `/v1/auth/invitations/${encodeURIComponent(token)}/accept`,
      req,
      signal,
    );
  }
}

class UsersNamespace {
  constructor(private readonly client: LiteGenClient) {}

  list(signal?: AbortSignal): Promise<PublicUser[]> {
    return everyRow(this.client, "/v1/users", (user) => user.id, signal);
  }
  invite(req: InviteRequest, signal?: AbortSignal): Promise<InviteResponse> {
    return this.client.request("POST", "/v1/users", req, signal);
  }
  patch(id: string, req: PatchUserRequest, signal?: AbortSignal): Promise<PublicUser> {
    return this.client.request("PATCH", `/v1/users/${encodeURIComponent(id)}`, req, signal);
  }
  delete(id: string, signal?: AbortSignal): Promise<void> {
    return this.client.request("DELETE", `/v1/users/${encodeURIComponent(id)}`, undefined, signal);
  }
  transferOwner(req: TransferOwnerRequest, signal?: AbortSignal): Promise<void> {
    return this.client.request("POST", "/v1/users/transfer-owner", req, signal);
  }
  /**
   * Issue a password reset link for an account (`POST /v1/users/{id}/password-reset`):
   * the master key, or a signed-in person who outranks the account in every
   * org it belongs to, never for their own account. For a deactivated account,
   * only someone who may reactivate it may issue a link, since confirming the
   * link reactivates it. litegen sends no email: the
   * answer's `token` (and `reset_url`, null when the server has no
   * `server.public_base_url`) is shown only here, for the caller to hand to
   * the account's owner. It sets the password once, until `expires_at`.
   */
  passwordResetLink(id: string, signal?: AbortSignal): Promise<PasswordResetLink> {
    return this.client.request("POST", `/v1/users/${encodeURIComponent(id)}/password-reset`, undefined, signal);
  }
}

/**
 * The account of the person signed in. An API key gets a 403
 * `session_required` here, as on `auth.me` and `orgs.list`: it belongs to an
 * organization, not to somebody's sign-in, so nobody was signed out.
 */
class AccountNamespace {
  constructor(private readonly client: LiteGenClient) {}

  get(signal?: AbortSignal): Promise<AccountUser> {
    return this.client.request("GET", "/v1/account", undefined, signal);
  }
  /**
   * Change the password (`new_password`), the address one signs in with
   * (`email`), or both. Every other session of the account ends, and its apps'
   * sign-ins with it; this one stays. A 409 `email_taken`: another account has
   * this address.
   */
  patch(req: PatchAccountRequest, signal?: AbortSignal): Promise<AccountUser> {
    return this.client.request("PATCH", "/v1/account", req, signal);
  }
  /**
   * Connect GitHub or Google to the account, to sign in with it from then on.
   * Send the browser that made this call to `authorize_url` within ten
   * minutes: the answer set the cookies it needs there.
   */
  connect(provider: "github" | "google", signal?: AbortSignal): Promise<{ authorize_url: string }> {
    return this.client.request("POST", `/v1/account/connections/${encodeURIComponent(provider)}`, undefined, signal);
  }
  /**
   * Take GitHub or Google off the account, which ends its other sign-ins. A
   * 404 is `not_connected`; a 409, `last_sign_in_method`: the account has no
   * other way to sign in.
   */
  disconnect(provider: "github" | "google", signal?: AbortSignal): Promise<void> {
    return this.client.request("DELETE", `/v1/account/connections/${encodeURIComponent(provider)}`, undefined, signal);
  }
  /**
   * Join the organization an invitation is for, with this account and no
   * password. A 403 `email_mismatch`: it is for another address. Someone
   * without an account uses `auth.acceptInvitation`.
   */
  acceptInvitation(token: string, signal?: AbortSignal): Promise<OrgSummary> {
    return this.client.request("POST", `/v1/account/invitations/${encodeURIComponent(token)}/accept`, undefined, signal);
  }
  listSessions(signal?: AbortSignal): Promise<SessionInfo[]> {
    return everyRow(this.client, "/v1/account/sessions", (session) => session.id, signal);
  }
  revokeSession(id: string, signal?: AbortSignal): Promise<void> {
    return this.client.request(
      "DELETE",
      `/v1/account/sessions/${encodeURIComponent(id)}`,
      undefined,
      signal,
    );
  }
}

/**
 * Sign-in for MCP clients. The consent page's API, for a signed-in dashboard
 * session: read a sign-in request, then approve or deny it and send the
 * browser to the returned `redirect_to`. And the apps a person has connected.
 */
class OAuthNamespace {
  constructor(private readonly client: LiteGenClient) {}

  /** The caller's connected apps; the platform admin names whose with `userId`. */
  listGrants(opts: { userId?: string } = {}, signal?: AbortSignal): Promise<ConnectedApp[]> {
    const params = new URLSearchParams();
    if (opts.userId) params.set("user_id", opts.userId);
    return everyRow(this.client, `/v1/oauth/grants?${params.toString()}`, (app) => app.id, signal);
  }
  /** Disconnect an app: its tokens stop working at once. */
  revokeGrant(id: string, signal?: AbortSignal): Promise<RevokedGrant> {
    return this.client.request("DELETE", `/v1/oauth/grants/${encodeURIComponent(id)}`, undefined, signal);
  }

  getRequest(id: string, signal?: AbortSignal): Promise<OAuthRequestView> {
    return this.client.request("GET", `/v1/oauth/requests/${encodeURIComponent(id)}`, undefined, signal);
  }
  approveRequest(id: string, body: ApproveOAuthRequest, signal?: AbortSignal): Promise<OAuthRedirect> {
    return this.client.request("POST", `/v1/oauth/requests/${encodeURIComponent(id)}/approve`, body, signal);
  }
  denyRequest(id: string, signal?: AbortSignal): Promise<OAuthRedirect> {
    return this.client.request("POST", `/v1/oauth/requests/${encodeURIComponent(id)}/deny`, undefined, signal);
  }
}

class AuditNamespace {
  constructor(private readonly client: LiteGenClient) {}

  list(opts: ListAuditLogOptions = {}, signal?: AbortSignal): PagedList<AuditLogEntry> {
    const { per_page = 50 } = opts;
    return pagedList((page) => {
      const params = new URLSearchParams({ page: String(page), per_page: String(per_page) });
      applyAuditFilters(params, opts);
      return this.client.request<PaginatedResponse<AuditLogEntry>>("GET", `/v1/audit?${params.toString()}`, undefined, signal);
    }, opts.page, (entry) => entry.id);
  }
  /**
   * One entry, all of it. In a list, what is over 16 KiB is left out, and
   * `left_out` names it. The master key names the organization the entry is
   * filed under, as in `list`.
   */
  get(id: string, opts: Pick<ListAuditLogOptions, "org_id"> = {}, signal?: AbortSignal): Promise<AuditLogEntry> {
    const params = new URLSearchParams();
    applyAuditFilters(params, opts);
    return this.client.request("GET", `/v1/audit/${encodeURIComponent(id)}?${params.toString()}`, undefined, signal);
  }
  /**
   * Download the audit log as CSV for the given filters. Hits the same
   * `/v1/audit` endpoint with `format=csv` and returns the body as a {@link Blob}.
   * Reuses the client's auth + active-tenant headers, so the export is scoped
   * to the caller's active org/app (not the server-side first-org fallback).
   * Its pages, and the header of one that isn't all of the log, are those of
   * {@link LogsNamespace.exportCsv}. The client's `timeoutMs` bounds each
   * silence of the download, not its length.
   */
  exportCsv(opts: ExportAuditLogOptions = {}, signal?: AbortSignal): Promise<Blob> {
    const params = exportParams(opts.page);
    applyAuditFilters(params, opts);
    return this.client.requestBlob("GET", `/v1/audit?${params.toString()}`, signal, "CSV");
  }
}

class UploadsNamespace {
  constructor(private readonly client: LiteGenClient) {}

  /**
   * Send a file from your machine, to use as an input: makes a link
   * ({@link create}) and puts the file on it ({@link put}). The answer's
   * `reference` is a reference image, a source clip or a source mesh as it
   * stands. Only your own app can use it, and LiteGen deletes it 24 hours
   * later.
   *
   * ```ts
   * const photo = await client.uploads.send(await readFile("photo.png"));
   * await client.images.generate({
   *   model: "fal/flux-2-pro",
   *   prompt: "make it night",
   *   reference_images: [{ ...photo.reference, role: "init" }],
   * });
   * ```
   */
  async send(file: RawBody, signal?: AbortSignal): Promise<Upload> {
    const content = contentOf(file, "uploads.send");
    return this.put(await this.create(signal), content, signal);
  }

  /** Make a link that takes one file within 15 minutes (`POST /v1/uploads`), to send it from elsewhere. */
  create(signal?: AbortSignal): Promise<UploadLink> {
    return this.client.request("POST", "/v1/uploads", undefined, signal);
  }

  /**
   * Send `file`, raw, to a link {@link create} made (`PUT /v1/uploads/{id}`),
   * at the address this client reaches the server by. A try that failed can be
   * made again; a link that has taken its file answers 409
   * `upload_already_used`.
   */
  async put(link: Pick<UploadLink, "id" | "upload_url">, file: RawBody, signal?: AbortSignal): Promise<Upload> {
    const content = contentOf(file, "uploads.put");
    const query = new URL(link.upload_url).search.slice(1);
    return this.client.request("PUT", `/v1/uploads/${encodeURIComponent(link.id)}?${query}`, content, {
      signal,
      headers: { "Content-Type": "application/octet-stream" },
    });
  }
}

class GenerationsNamespace {
  constructor(private readonly client: LiteGenClient) {}

  list({ page: first, per_page = 25, ...filters }: ListGenerationsOptions = {}, signal?: AbortSignal): PagedList<Generation> {
    return pagedList((page) => {
      const params = new URLSearchParams({ page: String(page), per_page: String(per_page) });
      addFilters(params, filters);
      return this.client.request<PaginatedResponse<Generation>>("GET", `/v1/generations?${params.toString()}`, undefined, signal);
    }, first, (generation) => generation.id);
  }

  /**
   * Fetch one generation row by id. Rejects with `LiteGenAPIError` (status 404)
   * when the row does not exist — which, just after submitting an async job,
   * can simply mean the row has not been persisted yet.
   */
  get(id: string, signal?: AbortSignal): Promise<Generation> {
    return this.client.request("GET", `/v1/generations/${encodeURIComponent(id)}`, undefined, signal);
  }

  /**
   * Poll one generation's row until it is completed, failed or cancelled,
   * whatever it makes. The picture, clip or mesh itself is what the
   * `waitForCompletion` of `images`, `videos` and `models3d` resolves to.
   */
  waitForCompletion(id: string, opts: PollOptions = {}): Promise<Generation> {
    return lastUpdate(
      pollWithin(id, (row, leftMs) => this.client.readState<Generation>("GET", `/v1/generations/${encodeURIComponent(row)}`, opts, leftMs), opts, "generation"),
    );
  }

  /**
   * Every file litegen kept for a generation (`GET /v1/generations/{id}/assets`):
   * its images, its video, its meshes, textures and previews, each with its
   * URL, size and SHA-256. They are there whatever happens to the vendor's own
   * URLs, and `files_kept_until` says how long.
   */
  assets(id: string, signal?: AbortSignal): Promise<GenerationAssetList> {
    return this.client.request(
      "GET",
      `/v1/generations/${encodeURIComponent(id)}/assets`,
      undefined,
      signal,
    );
  }

  /**
   * The bytes of one kept file (`GET /v1/generations/{id}/assets/{index}`),
   * with only a litegen key. `index` is the asset's `index` in {@link assets}.
   * The client's `timeoutMs` bounds each silence of the download, not its length.
   */
  downloadAsset(id: string, index: number, signal?: AbortSignal): Promise<Blob> {
    return this.client.requestBlob(
      "GET",
      `/v1/generations/${encodeURIComponent(id)}/assets/${index}`,
      signal,
    );
  }

  /**
   * The same picture small, for the row of a list: at most 96 pixels wide and
   * high, a JPEG, or a PNG where part of it is transparent. What has none (a
   * clip, a mesh, a picture as small already) comes as it is.
   */
  downloadThumbnail(id: string, index: number, signal?: AbortSignal): Promise<Blob> {
    return this.client.requestBlob("GET", `/v1/generations/${encodeURIComponent(id)}/assets/${index}?thumbnail=true`, signal);
  }

  /**
   * Cancel an in-flight async job — video or 3D — by id
   * (`PATCH /v1/generations/{id}` with `{ status: "cancelled" }`). Resolves to
   * the row as settled (a cancelled job is refunded: `cost_usd` 0) and
   * `vendor_cancelled`, whether the vendor took the cancel. Rejects with
   * `LiteGenAPIError` status 409 once the job is no longer pending or
   * processing, and 404 for an unknown id.
   */
  cancel(id: string, signal?: AbortSignal): Promise<CancelledGeneration> {
    return this.client.request(
      "PATCH",
      `/v1/generations/${encodeURIComponent(id)}`,
      { status: "cancelled" },
      signal,
    );
  }

  /**
   * Delete a finished generation's kept files and its request (prompt and
   * params), keeping its billing record (`DELETE /v1/generations/{id}`).
   * Resolves to the row with `files_deleted_at` set. Rejects with 409 while
   * the job runs: cancel it first.
   */
  delete(id: string, signal?: AbortSignal): Promise<Generation> {
    return this.client.request(
      "DELETE",
      `/v1/generations/${encodeURIComponent(id)}`,
      undefined,
      signal,
    );
  }

  /**
   * End every link litegen signed to this generation's files
   * (`POST /v1/generations/{id}/revoke-links`). A bucket's own presigned
   * links work until they expire.
   */
  revokeLinks(id: string, signal?: AbortSignal): Promise<LinksRevoked> {
    return this.client.request(
      "POST",
      `/v1/generations/${encodeURIComponent(id)}/revoke-links`,
      undefined,
      signal,
    );
  }

  /**
   * The bytes behind a link litegen signed
   * (`GET /v1/generations/{id}/assets/{index}/signed?…`): it needs no
   * credentials. `query` is the link's own query string (`expires`, `issued`,
   * `signature`), as it came. The client's `timeoutMs` bounds each silence of
   * the download, not its length.
   */
  downloadSigned(id: string, index: number, query: string, signal?: AbortSignal): Promise<Blob> {
    return this.client.requestBlob(
      "GET",
      `/v1/generations/${encodeURIComponent(id)}/assets/${index}/signed?${query.replace(/^\?/, "")}`,
      signal,
    );
  }
}

// ─── Tenancy namespaces ────────────────────────────────────────────────────────

class OrgMembersNamespace {
  constructor(private readonly client: LiteGenClient) {}

  list(orgId: string, signal?: AbortSignal): Promise<MemberView[]> {
    return everyRow(this.client, `/v1/orgs/${encodeURIComponent(orgId)}/members`, (member) => member.user_id, signal);
  }
  /**
   * Invite someone to the org (`POST /v1/orgs/{id}/members`). litegen sends no
   * email: the answer's `token` and `invite_url` (null when the server has no
   * `server.public_base_url`) are shown only here, for the inviter to hand over.
   */
  invite(orgId: string, req: AddMemberRequest, signal?: AbortSignal): Promise<InviteResponse> {
    return this.client.request(
      "POST",
      `/v1/orgs/${encodeURIComponent(orgId)}/members`,
      req,
      signal,
    );
  }
  updateRole(
    orgId: string,
    userId: string,
    req: UpdateMemberRequest,
    signal?: AbortSignal,
  ): Promise<unknown> {
    return this.client.request(
      "PATCH",
      `/v1/orgs/${encodeURIComponent(orgId)}/members/${encodeURIComponent(userId)}`,
      req,
      signal,
    );
  }
  remove(orgId: string, userId: string, signal?: AbortSignal): Promise<void> {
    return this.client.request(
      "DELETE",
      `/v1/orgs/${encodeURIComponent(orgId)}/members/${encodeURIComponent(userId)}`,
      undefined,
      signal,
    );
  }
}

class OrgInvitationsNamespace {
  constructor(private readonly client: LiteGenClient) {}

  /** The org's invitations not yet accepted or expired, newest first, without their tokens (`member:invite`). */
  list(orgId: string, signal?: AbortSignal): Promise<PendingInvitation[]> {
    return everyRow(this.client, `/v1/orgs/${encodeURIComponent(orgId)}/invitations`, (invitation) => invitation.id, signal);
  }
  /** Revoke an invitation, so its link opens nothing (`invitation:revoke`). */
  revoke(orgId: string, invitationId: string, signal?: AbortSignal): Promise<void> {
    return this.client.request(
      "DELETE",
      `/v1/orgs/${encodeURIComponent(orgId)}/invitations/${encodeURIComponent(invitationId)}`,
      undefined,
      signal,
    );
  }
}

class OrgProviderCredentialsNamespace {
  constructor(private readonly client: LiteGenClient) {}

  list(orgId: string, signal?: AbortSignal): Promise<ProviderCredentialInfo[]> {
    return this.client.request("GET", `/v1/orgs/${encodeURIComponent(orgId)}/provider-credentials`, undefined, signal);
  }
  create(orgId: string, req: CreateProviderCredentialRequest, signal?: AbortSignal): Promise<ProviderCredentialInfo> {
    return this.client.request("POST", `/v1/orgs/${encodeURIComponent(orgId)}/provider-credentials`, req, signal);
  }
  delete(orgId: string, provider: string, signal?: AbortSignal): Promise<void> {
    return this.client.request("DELETE", `/v1/orgs/${encodeURIComponent(orgId)}/provider-credentials/${encodeURIComponent(provider)}`, undefined, signal);
  }
  /** Ask the vendor whether it takes the key the organization stored, as {@link AdminProvidersNamespace.check} asks about the gateway's. */
  check(orgId: string, provider: string, signal?: AbortSignal): Promise<StoredKeyCheck> {
    return this.client.request("POST", `/v1/orgs/${encodeURIComponent(orgId)}/provider-credentials/${encodeURIComponent(provider)}/check`, undefined, signal);
  }
}

class OrgAllowedModelsNamespace {
  constructor(private readonly client: LiteGenClient) {}

  get(orgId: string, signal?: AbortSignal): Promise<OrgAllowedModels> {
    return this.client.request(
      'GET',
      `/v1/orgs/${encodeURIComponent(orgId)}/allowed-models`,
      undefined,
      signal,
    );
  }

  /**
   * Replace the organization's models. To allow none, `{ mode: "select",
   * models: [] }`, the gateway must be of this release: an older one takes the
   * empty list for every model, and its answer has no `mode`.
   */
  set(orgId: string, req: SetOrgAllowedModelsRequest, signal?: AbortSignal): Promise<OrgAllowedModels> {
    return this.client.request(
      'PUT',
      `/v1/orgs/${encodeURIComponent(orgId)}/allowed-models`,
      req,
      signal,
    );
  }
}

class OrgAppsNamespace {
  constructor(private readonly client: LiteGenClient) {}

  list(orgId: string, signal?: AbortSignal): Promise<ListedApplication[]> {
    return everyRow(this.client, `/v1/orgs/${encodeURIComponent(orgId)}/apps`, (app) => app.id, signal);
  }
  create(orgId: string, req: CreateAppRequest, signal?: AbortSignal): Promise<Application> {
    return this.client.request(
      "POST",
      `/v1/orgs/${encodeURIComponent(orgId)}/apps`,
      req,
      signal,
    );
  }
}

class OrgLimitsNamespace {
  constructor(private readonly client: LiteGenClient) {}
  get(orgId: string, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("GET", `/v1/orgs/${encodeURIComponent(orgId)}/limits`, undefined, signal);
  }
  set(orgId: string, limits: LimitsInput, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("PUT", `/v1/orgs/${encodeURIComponent(orgId)}/limits`, limits, signal);
  }
  delete(orgId: string, signal?: AbortSignal): Promise<DeletedResponse> {
    return this.client.request("DELETE", `/v1/orgs/${encodeURIComponent(orgId)}/limits`, undefined, signal);
  }
  resetSpend(orgId: string, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("POST", `/v1/orgs/${encodeURIComponent(orgId)}/limits/reset`, undefined, signal);
  }
}

class OrgMemberLimitsNamespace {
  constructor(private readonly client: LiteGenClient) {}
  get(orgId: string, userId: string, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("GET", `/v1/orgs/${encodeURIComponent(orgId)}/members/${encodeURIComponent(userId)}/limits`, undefined, signal);
  }
  /** A member's budget inside the org: covers their session requests and every key they own. */
  set(orgId: string, userId: string, limits: LimitsInput, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("PUT", `/v1/orgs/${encodeURIComponent(orgId)}/members/${encodeURIComponent(userId)}/limits`, limits, signal);
  }
  delete(orgId: string, userId: string, signal?: AbortSignal): Promise<DeletedResponse> {
    return this.client.request("DELETE", `/v1/orgs/${encodeURIComponent(orgId)}/members/${encodeURIComponent(userId)}/limits`, undefined, signal);
  }
  resetSpend(orgId: string, userId: string, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("POST", `/v1/orgs/${encodeURIComponent(orgId)}/members/${encodeURIComponent(userId)}/limits/reset`, undefined, signal);
  }
}

class OrgsNamespace {
  readonly members: OrgMembersNamespace;
  readonly invitations: OrgInvitationsNamespace;
  readonly apps: OrgAppsNamespace;
  readonly allowedModels: OrgAllowedModelsNamespace;
  readonly providerCredentials: OrgProviderCredentialsNamespace;
  readonly limits: OrgLimitsNamespace;
  readonly memberLimits: OrgMemberLimitsNamespace;

  constructor(private readonly client: LiteGenClient) {
    this.members = new OrgMembersNamespace(client);
    this.invitations = new OrgInvitationsNamespace(client);
    this.apps = new OrgAppsNamespace(client);
    this.allowedModels = new OrgAllowedModelsNamespace(client);
    this.providerCredentials = new OrgProviderCredentialsNamespace(client);
    this.limits = new OrgLimitsNamespace(client);
    this.memberLimits = new OrgMemberLimitsNamespace(client);
  }

  list(signal?: AbortSignal): Promise<OrgSummary[]> {
    return everyRow(this.client, "/v1/orgs", (org) => org.id, signal);
  }
  create(req: CreateOrgRequest, signal?: AbortSignal): Promise<OrgView> {
    return this.client.request("POST", "/v1/orgs", req, signal);
  }
  get(id: string, signal?: AbortSignal): Promise<OrgView> {
    return this.client.request("GET", `/v1/orgs/${encodeURIComponent(id)}`, undefined, signal);
  }
  update(id: string, req: UpdateOrgRequest, signal?: AbortSignal): Promise<OrgView> {
    return this.client.request("PATCH", `/v1/orgs/${encodeURIComponent(id)}`, req, signal);
  }
  delete(id: string, signal?: AbortSignal): Promise<void> {
    return this.client.request("DELETE", `/v1/orgs/${encodeURIComponent(id)}`, undefined, signal);
  }
  transferOwner(
    orgId: string,
    req: OrgTransferOwnerRequest,
    signal?: AbortSignal,
  ): Promise<void> {
    return this.client.request(
      "POST",
      `/v1/orgs/${encodeURIComponent(orgId)}/transfer-owner`,
      req,
      signal,
    );
  }
}

class AppStorageNamespace {
  constructor(private readonly client: LiteGenClient) {}

  get(appId: string, signal?: AbortSignal): Promise<AppStorageInfo> {
    return this.client.request(
      "GET",
      `/v1/apps/${encodeURIComponent(appId)}/storage`,
      undefined,
      signal,
    );
  }
  put(
    appId: string,
    req: PutAppStorageRequest,
    signal?: AbortSignal,
  ): Promise<AppStorageInfo> {
    return this.client.request(
      "PUT",
      `/v1/apps/${encodeURIComponent(appId)}/storage`,
      req,
      signal,
    );
  }
  delete(appId: string, signal?: AbortSignal): Promise<void> {
    return this.client.request(
      "DELETE",
      `/v1/apps/${encodeURIComponent(appId)}/storage`,
      undefined,
      signal,
    );
  }
}

/** Who may open an app's stored files: `public`, `signed` or `private` links,
 * and which keys pass the owner check (docs/storage-access.md). */
class AppAccessNamespace {
  constructor(private readonly client: LiteGenClient) {}

  /** The app's own settings, and the ones its files follow. */
  get(appId: string, signal?: AbortSignal): Promise<AppAccessSettings> {
    return this.client.request(
      "GET",
      `/v1/apps/${encodeURIComponent(appId)}/access`,
      undefined,
      signal,
    );
  }

  /** Replace the app's settings; an omitted or `null` field uses the gateway's. */
  put(
    appId: string,
    req: PutAppAccessRequest,
    signal?: AbortSignal,
  ): Promise<AppAccessSettings> {
    return this.client.request(
      "PUT",
      `/v1/apps/${encodeURIComponent(appId)}/access`,
      req,
      signal,
    );
  }

  /**
   * End every link litegen signed to the app's files. A bucket's own
   * presigned links work until they expire (`signed_links: "litegen"` makes
   * every signed link revocable).
   */
  revokeLinks(appId: string, signal?: AbortSignal): Promise<LinksRevoked> {
    return this.client.request(
      "POST",
      `/v1/apps/${encodeURIComponent(appId)}/access/revoke-links`,
      undefined,
      signal,
    );
  }
}

class AppModelAccessNamespace {
  constructor(private readonly client: LiteGenClient) {}

  get(appId: string, signal?: AbortSignal): Promise<AppModelAccess> {
    return this.client.request(
      'GET',
      `/v1/apps/${encodeURIComponent(appId)}/allowed-models`,
      undefined,
      signal,
    );
  }

  set(appId: string, req: SetAppModelAccessRequest, signal?: AbortSignal): Promise<AppModelAccess> {
    return this.client.request(
      'PUT',
      `/v1/apps/${encodeURIComponent(appId)}/allowed-models`,
      req,
      signal,
    );
  }
}

class AppLimitsNamespace {
  constructor(private readonly client: LiteGenClient) {}
  get(appId: string, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("GET", `/v1/apps/${encodeURIComponent(appId)}/limits`, undefined, signal);
  }
  set(appId: string, limits: LimitsInput, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("PUT", `/v1/apps/${encodeURIComponent(appId)}/limits`, limits, signal);
  }
  delete(appId: string, signal?: AbortSignal): Promise<DeletedResponse> {
    return this.client.request("DELETE", `/v1/apps/${encodeURIComponent(appId)}/limits`, undefined, signal);
  }
  resetSpend(appId: string, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("POST", `/v1/apps/${encodeURIComponent(appId)}/limits/reset`, undefined, signal);
  }
}

class AppsNamespace {
  readonly storage: AppStorageNamespace;
  readonly access: AppAccessNamespace;
  readonly allowedModels: AppModelAccessNamespace;
  readonly limits: AppLimitsNamespace;

  constructor(private readonly client: LiteGenClient) {
    this.storage = new AppStorageNamespace(client);
    this.access = new AppAccessNamespace(client);
    this.allowedModels = new AppModelAccessNamespace(client);
    this.limits = new AppLimitsNamespace(client);
  }

  get(appId: string, signal?: AbortSignal): Promise<Application> {
    return this.client.request("GET", `/v1/apps/${encodeURIComponent(appId)}`, undefined, signal);
  }
  update(appId: string, req: UpdateAppRequest, signal?: AbortSignal): Promise<Application> {
    return this.client.request("PATCH", `/v1/apps/${encodeURIComponent(appId)}`, req, signal);
  }
  delete(appId: string, signal?: AbortSignal): Promise<void> {
    return this.client.request("DELETE", `/v1/apps/${encodeURIComponent(appId)}`, undefined, signal);
  }
}

// ─── Management: limits, end users, spend, gateway admin ─────────────────────

/** Options for {@link LimitsNamespace.list}. */
export interface ListLimitsOptions {
  entityType?: EntityType;
  /** Platform admin only: another org. */
  orgId?: string;
}

/** Which page of a list to read, and how many rows it holds (at most 500, as when left out). */
export interface PageOptions {
  page?: number;
  perPage?: number;
}

function pageParams(params: URLSearchParams, { page, perPage }: PageOptions): string {
  if (page !== undefined) params.set("page", String(page));
  if (perPage !== undefined) params.set("per_page", String(perPage));
  return params.toString();
}

/** What of a page the way through a list needs. */
type PageOf<T> = Pick<PaginatedResponse<T>, "data" | "total_pages">;

/**
 * Every row of a list the server answers in pages, from `page` on, whose first
 * is `first`. Rows are told apart by `idOf`: one made meanwhile moves the
 * others down, so one could come twice.
 */
async function* eachRow<T>(first: Promise<PageOf<T>>, read: (page: number) => Promise<PageOf<T>>, idOf: (row: T) => string, page = 1): AsyncGenerator<T, void, void> {
  const seen = new Set<string>();
  for (let answer = await first; ; answer = await read(page)) {
    for (const row of answer.data) {
      if (seen.has(idOf(row))) continue;
      seen.add(idOf(row));
      yield row;
    }
    // A gateway from before the pages answers every row at once.
    if (++page > (answer.total_pages ?? 1)) return;
  }
}

/** A page of a list, asked for now, and the way through the rest. */
function pagedList<T, Page extends PageOf<T>>(read: (page: number) => Promise<Page>, page = 1, idOf: (row: T) => string): PagedList<T, Page> {
  const first = read(page);
  return Object.assign(first, { [Symbol.asyncIterator]: () => eachRow<T>(first, read, idOf, page) });
}

/** Every row of such a list at once. */
async function everyPage<T>(read: (at: PageOptions) => Promise<PageOf<T>>, idOf: (row: T) => string): Promise<T[]> {
  const rows: T[] = [];
  for await (const row of eachRow(read({}), (page) => read({ page }), idOf)) rows.push(row);
  return rows;
}

/**
 * Every row of a list whose answer has nothing but rows. It brings 10,000 at
 * once unless it is asked for fewer, and says while there are more
 * (`X-Litegen-Truncated: 10000 of 12345`): those are its next pages.
 */
function everyRow<T>(client: LiteGenClient, path: string, idOf: (row: T) => string, signal?: AbortSignal): Promise<T[]> {
  const [route, query] = path.split("?");
  return everyPage(async ({ page }) => {
    const params = new URLSearchParams(query);
    if (page) params.set("page", String(page));
    const { body, headers } = await client.requestWithHeaders<T[] | { data: T[] }>("GET", `${route}?${params.toString()}`, undefined, signal);
    const total = Number(headers.get("x-litegen-truncated")?.split(" of ")[1] ?? 0);
    return { data: Array.isArray(body) ? body : body.data, total_pages: Math.ceil(total / 10_000) };
  }, idOf);
}

class LimitsNamespace {
  constructor(private readonly client: LiteGenClient) {}
  /** Every limits row in the active org, optionally of one entity type: page after page. */
  list(opts: ListLimitsOptions = {}, signal?: AbortSignal): Promise<EntityLimits[]> {
    return everyPage((at) => this.listPage({ ...opts, ...at }, signal), (row) => `${row.entity_type} ${row.entity_id}`);
  }
  /** One page of `list`, with the totals. */
  listPage(opts: ListLimitsOptions & PageOptions = {}, signal?: AbortSignal): Promise<PaginatedResponse<EntityLimits>> {
    const params = new URLSearchParams();
    if (opts.entityType) params.set("entity_type", opts.entityType);
    if (opts.orgId) params.set("org_id", opts.orgId);
    return this.client.request("GET", `/v1/limits?${pageParams(params, opts)}`, undefined, signal);
  }
  /**
   * The limits set for the caller: its key, org, app and member rows, and what the gateway's operator lets its org use
   * (`org_cap`). What its key was given itself, such as a quota, has no row: `mine` has that too.
   */
  async me(signal?: AbortSignal): Promise<EntityLimits[]> {
    return (await this.mine(signal)).data;
  }
  /**
   * Everything that limits the caller: the rows of `me` (`data`), its key's own quota, what it has spent and its requests
   * a minute (`key`), and whether its org or app allows some models only (`models_restricted_by`).
   */
  mine(signal?: AbortSignal): Promise<LimitsListResponse> {
    return this.client.request("GET", "/v1/limits/me", undefined, signal);
  }
}

/** Platform admin only: act on another org's end users. */
export interface EndUserOptions {
  orgId?: string;
}

/** Query string for {@link EndUserOptions}; empty when there is nothing to send. */
function orgQuery(opts: EndUserOptions | undefined): string {
  return opts?.orgId ? new URLSearchParams({ org_id: opts.orgId }).toString() : "";
}

class EndUserLimitsNamespace {
  constructor(private readonly client: LiteGenClient) {}
  get(endUserId: string, opts?: EndUserOptions, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("GET", `/v1/end-users/${encodeURIComponent(endUserId)}/limits?${orgQuery(opts)}`, undefined, signal);
  }
  /**
   * Set them, every field replaced. They take the place of the gateway's default
   * budget for end users, so while there is one, say what of the budget:
   * `max_budget_usd`, a number, or `null` for no bound at all (400
   * `invalid_limits` without it).
   */
  set(endUserId: string, limits: LimitsInput, opts?: EndUserOptions, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("PUT", `/v1/end-users/${encodeURIComponent(endUserId)}/limits?${orgQuery(opts)}`, limits, signal);
  }
  delete(endUserId: string, opts?: EndUserOptions, signal?: AbortSignal): Promise<DeletedResponse> {
    return this.client.request("DELETE", `/v1/end-users/${encodeURIComponent(endUserId)}/limits?${orgQuery(opts)}`, undefined, signal);
  }
  resetSpend(endUserId: string, opts?: EndUserOptions, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("POST", `/v1/end-users/${encodeURIComponent(endUserId)}/limits/reset?${orgQuery(opts)}`, undefined, signal);
  }
}

class EndUsersNamespace {
  readonly limits: EndUserLimitsNamespace;
  constructor(private readonly client: LiteGenClient) {
    this.limits = new EndUserLimitsNamespace(client);
  }
  /** Every end user of the org, newest first: page after page. */
  list(opts: EndUserOptions = {}, signal?: AbortSignal): Promise<EndUserView[]> {
    return everyPage((at) => this.listPage({ ...opts, ...at }, signal), (user) => user.id);
  }
  /** One page of `list`, with the totals. */
  listPage(opts: EndUserOptions & PageOptions = {}, signal?: AbortSignal): Promise<PaginatedResponse<EndUserView>> {
    const params = new URLSearchParams(orgQuery(opts));
    return this.client.request("GET", `/v1/end-users?${pageParams(params, opts)}`, undefined, signal);
  }
  /** Register one before its first request. What its `limits` have to say, {@link EndUserLimitsNamespace.set} says. */
  create(req: CreateEndUserRequest, opts?: EndUserOptions, signal?: AbortSignal): Promise<EndUserView> {
    return this.client.request("POST", `/v1/end-users?${orgQuery(opts)}`, req, signal);
  }
  get(endUserId: string, opts?: EndUserOptions, signal?: AbortSignal): Promise<EndUserView> {
    return this.client.request("GET", `/v1/end-users/${encodeURIComponent(endUserId)}?${orgQuery(opts)}`, undefined, signal);
  }
  update(endUserId: string, req: UpdateEndUserRequest, opts?: EndUserOptions, signal?: AbortSignal): Promise<EndUserView> {
    return this.client.request("PATCH", `/v1/end-users/${encodeURIComponent(endUserId)}?${orgQuery(opts)}`, req, signal);
  }
  delete(endUserId: string, opts?: EndUserOptions, signal?: AbortSignal): Promise<DeletedResponse> {
    return this.client.request("DELETE", `/v1/end-users/${encodeURIComponent(endUserId)}?${orgQuery(opts)}`, undefined, signal);
  }
  /** Refuse this end user's requests (403 `end_user_blocked`). Registers unseen ids. */
  block(endUserId: string, opts?: EndUserOptions, signal?: AbortSignal): Promise<EndUserView> {
    return this.client.request("POST", `/v1/end-users/${encodeURIComponent(endUserId)}/block?${orgQuery(opts)}`, undefined, signal);
  }
  unblock(endUserId: string, opts?: EndUserOptions, signal?: AbortSignal): Promise<EndUserView> {
    return this.client.request("POST", `/v1/end-users/${encodeURIComponent(endUserId)}/unblock?${orgQuery(opts)}`, undefined, signal);
  }
}

/** Filters shared by {@link SpendNamespace.report} and {@link SpendNamespace.logs}. */
export interface SpendFilterOptions {
  /** RFC 3339 timestamp or `YYYY-MM-DD` (inclusive). */
  from?: string;
  /** RFC 3339 timestamp or `YYYY-MM-DD` (inclusive, the whole day). */
  to?: string;
  /** Platform admin only. */
  orgId?: string;
  appId?: string;
  keyId?: string;
  userId?: string;
  endUser?: string;
  model?: string;
  provider?: string;
  tag?: string;
  /** `pending`, `completed`, `failed` or `cancelled`. */
  status?: string;
}

export interface SpendReportOptions extends SpendFilterOptions {
  /** Default `day`. */
  groupBy?: SpendGroupBy;
}

export interface SpendLogsOptions extends SpendFilterOptions {
  /** One request, by its id. */
  id?: string;
  page?: number;
  perPage?: number;
}

function spendParams(opts: SpendFilterOptions): URLSearchParams {
  const p = new URLSearchParams();
  addFilters(p, {
    from: opts.from,
    to: opts.to,
    org_id: opts.orgId,
    app_id: opts.appId,
    key_id: opts.keyId,
    user_id: opts.userId,
    end_user: opts.endUser,
    model: opts.model,
    provider: opts.provider,
    tag: opts.tag,
    status: opts.status,
  });
  return p;
}

class SpendNamespace {
  constructor(private readonly client: LiteGenClient) {}
  /**
   * Spend and request counts grouped by one dimension (hour, day, model, key,
   * end_user, tag, …). `truncated` says there are more groups than the 1,000
   * an answer holds: it has the latest hours or days, or the dearest others.
   */
  report(opts: SpendReportOptions = {}, signal?: AbortSignal): Promise<SpendReportResponse> {
    const params = spendParams(opts);
    if (opts.groupBy) params.set("group_by", opts.groupBy);
    const qs = params.toString();
    return this.client.request("GET", `/v1/spend/report?${qs}`, undefined, signal);
  }
  /** The attributed request log (key, user, end user, tags), newest first. */
  logs(opts: SpendLogsOptions = {}, signal?: AbortSignal): PagedList<SpendLogEntry, SpendLogsResponse> {
    return pagedList((page) => {
      const params = spendParams(opts);
      addFilters(params, { id: opts.id });
      params.set("page", String(page));
      if (opts.perPage) params.set("per_page", String(opts.perPage));
      return this.client.request<SpendLogsResponse>("GET", `/v1/spend/logs?${params.toString()}`, undefined, signal);
    }, opts.page, (log) => log.id);
  }
}

class AdminModelsNamespace {
  constructor(private readonly client: LiteGenClient) {}
  /** Every model, catalog and runtime, enabled or not, or those the filters leave. */
  async list(opts?: AbortSignal | ListAdminModelsOptions, signal?: AbortSignal): Promise<AdminModelView[]> {
    const [filters, sig] = narrowed(opts, signal);
    const params = new URLSearchParams();
    addFilters(params, { ...filters });
    const resp = await this.client.request<AdminModelListResponse>("GET", `/v1/admin/models?${params.toString()}`, undefined, sig);
    return resp.data;
  }
  get(id: string, signal?: AbortSignal): Promise<AdminModelView> {
    return this.client.request("GET", `/v1/admin/models/${encodeURIComponent(id)}`, undefined, signal);
  }
  /**
   * Add a model at runtime. The body is a full model schema, validated like
   * `models/*.yaml`. A schema `models.get(id)` served may be sent back as it
   * came: its `litegen_params` and `status` are read and ignored, since the
   * server works both out itself.
   */
  create(schema: ModelSchema, signal?: AbortSignal): Promise<AdminModelView> {
    return this.client.request("POST", "/v1/admin/models", schema, signal);
  }
  /** Replace a runtime model's schema, taken as {@link create} takes it. Catalog models are read-only. */
  replace(id: string, schema: ModelSchema, signal?: AbortSignal): Promise<AdminModelView> {
    return this.client.request("PUT", `/v1/admin/models/${encodeURIComponent(id)}`, schema, signal);
  }
  /** Enable or disable any model platform-wide. */
  setDisabled(id: string, disabled: boolean, signal?: AbortSignal): Promise<AdminModelView> {
    return this.client.request("PATCH", `/v1/admin/models/${encodeURIComponent(id)}`, { disabled }, signal);
  }
  delete(id: string, signal?: AbortSignal): Promise<DeletedResponse> {
    return this.client.request("DELETE", `/v1/admin/models/${encodeURIComponent(id)}`, undefined, signal);
  }
}

class AdminProvidersNamespace {
  constructor(private readonly client: LiteGenClient) {}
  /** Every provider adapter and its effective config. Secrets come back masked. */
  async list(signal?: AbortSignal): Promise<ProviderConfigView[]> {
    const resp = await this.client.request<ProviderConfigListResponse>("GET", "/v1/admin/providers", undefined, signal);
    return resp.data;
  }
  get(name: string, signal?: AbortSignal): Promise<ProviderConfigView> {
    return this.client.request("GET", `/v1/admin/providers/${encodeURIComponent(name)}`, undefined, signal);
  }
  /** Set keys, api_base, model mapping, headers, options or the enabled flag at runtime. */
  configure(name: string, config: PutProviderConfigRequest, signal?: AbortSignal): Promise<ProviderConfigView> {
    return this.client.request("PUT", `/v1/admin/providers/${encodeURIComponent(name)}`, config, signal);
  }
  /**
   * Change some of a provider's runtime config and keep the rest
   * (`PATCH /v1/admin/providers/{name}`): a field sent is set, `null` clears
   * it (back to the env/YAML config), and a field left out keeps its stored
   * value. A key left out, blank or `null` keeps its stored value, as with
   * `configure`; a map or `options` sent replaces the stored one whole.
   */
  patch(name: string, changes: PatchProviderConfigRequest, signal?: AbortSignal): Promise<ProviderConfigView> {
    return this.client.request("PATCH", `/v1/admin/providers/${encodeURIComponent(name)}`, changes, signal);
  }
  /**
   * Copy provider keys from a file on the server's disk into its database,
   * encrypted (`POST /v1/admin/providers/import-keys`). Only a file the
   * operator listed in `provider_key_files` can be read; `file` may be left
   * out when one is listed. The answer names providers, variables and each
   * key's last four characters, never a key. `{ dry_run: true }` stores nothing.
   */
  importKeys(what: ImportProviderKeysRequest = {}, signal?: AbortSignal): Promise<ImportProviderKeysResponse> {
    return this.client.request("POST", "/v1/admin/providers/import-keys", what, signal);
  }
  /**
   * Ask the vendor whether it takes the gateway's own key for it
   * (`POST /v1/admin/providers/{name}/check`), with a request that costs
   * nothing: `accepted`, `refused`, or `unknown` when it couldn't be asked.
   * Of a pool of keys each is asked about. Nothing changes.
   */
  check(name: string, signal?: AbortSignal): Promise<StoredKeyCheck> {
    return this.client.request("POST", `/v1/admin/providers/${encodeURIComponent(name)}/check`, undefined, signal);
  }
  /** Drop the runtime config; the provider falls back to its env/YAML config. */
  reset(name: string, signal?: AbortSignal): Promise<ProviderConfigView> {
    return this.client.request("DELETE", `/v1/admin/providers/${encodeURIComponent(name)}`, undefined, signal);
  }
}

class AdminRoutesNamespace {
  constructor(private readonly client: LiteGenClient) {}
  get(signal?: AbortSignal): Promise<RoutesDocument> {
    return this.client.request("GET", "/v1/admin/routes", undefined, signal);
  }
  /** Replace every model route. The first matching route wins. */
  replace(routes: RouteSpec[], signal?: AbortSignal): Promise<RoutesDocument> {
    return this.client.request("PUT", "/v1/admin/routes", { routes }, signal);
  }
  /** Go back to the routes in litegen.yaml. */
  reset(signal?: AbortSignal): Promise<RoutesDocument> {
    return this.client.request("DELETE", "/v1/admin/routes", undefined, signal);
  }
}

class AdminSettingsNamespace {
  constructor(private readonly client: LiteGenClient) {}
  get(signal?: AbortSignal): Promise<GatewaySettingsView> {
    return this.client.request("GET", "/v1/admin/settings", undefined, signal);
  }
  /**
   * Replace the gateway settings; an omitted field is cleared, except `encrypt_provider_credentials` and the default
   * budgets with their windows (`default_org_…`, `default_end_user_…`), which keep their stored values: `null` takes one off.
   */
  update(settings: GatewaySettings, signal?: AbortSignal): Promise<GatewaySettingsView> {
    return this.client.request("PUT", "/v1/admin/settings", settings, signal);
  }
}

/**
 * What the gateway lets each organization use. Its people can read these
 * limits (`limits.list`, `limits.me`: `entity_type` is `org_cap`) and not
 * change them; the ones they set themselves are `orgs.limits`.
 */
class AdminOrgLimitsNamespace {
  constructor(private readonly client: LiteGenClient) {}
  /**
   * One page of every organization, newest first (500 a page unless you say, as
   * many as there can be), each with its limits: its own, the gateway's default
   * (`follows_default`), or `null` when nothing holds it. `q` finds those that have
   * it in their name, or whose id begins with it.
   */
  listPage({ q, ...page }: PageOptions & { q?: string } = {}, signal?: AbortSignal): Promise<PaginatedResponse<OrgCapView>> {
    return this.client.request("GET", `/v1/admin/orgs/limits?${pageParams(new URLSearchParams(q ? { q } : {}), page)}`, undefined, signal);
  }
  get(orgId: string, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("GET", `/v1/admin/orgs/${encodeURIComponent(orgId)}/limits`, undefined, signal);
  }
  /**
   * Set them, every field replaced. They take the place of the gateway's
   * default, so while there is one, say what of the budget: `max_budget_usd`, a
   * number, or `null` for no bound at all (400 `invalid_limits` without it). That
   * budget counts only what the organization runs on the gateway's own vendor
   * keys: with 0 it can use only the models it has keys of its own for.
   */
  set(orgId: string, limits: LimitsInput, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("PUT", `/v1/admin/orgs/${encodeURIComponent(orgId)}/limits`, limits, signal);
  }
  /** Take them away. The gateway's default, if there is one, holds from then on. */
  delete(orgId: string, signal?: AbortSignal): Promise<DeletedResponse> {
    return this.client.request("DELETE", `/v1/admin/orgs/${encodeURIComponent(orgId)}/limits`, undefined, signal);
  }
  /** Zero what was spent in the current window. */
  resetSpend(orgId: string, signal?: AbortSignal): Promise<EntityLimits> {
    return this.client.request("POST", `/v1/admin/orgs/${encodeURIComponent(orgId)}/limits/reset`, undefined, signal);
  }
}

/** Stopping an organization without deleting it. */
class AdminOrgsNamespace {
  constructor(private readonly client: LiteGenClient) {}
  /**
   * Its keys and its people are refused whatever makes or changes something
   * (403 `org_suspended`, with your `reason`). They go on reading and
   * downloading what it has, and its running jobs finish. Resolves to the
   * organization. The one the deployment runs on can't be (409
   * `cannot_suspend_default_org`).
   */
  suspend(orgId: string, why: { reason?: string } = {}, signal?: AbortSignal): Promise<OrgView> {
    return this.client.request("POST", `/v1/admin/orgs/${encodeURIComponent(orgId)}/suspend`, why, signal);
  }
  /** Let it go on. */
  resume(orgId: string, signal?: AbortSignal): Promise<OrgView> {
    return this.client.request("POST", `/v1/admin/orgs/${encodeURIComponent(orgId)}/resume`, undefined, signal);
  }
}

class AdminNamespace {
  readonly models: AdminModelsNamespace;
  readonly providers: AdminProvidersNamespace;
  readonly routes: AdminRoutesNamespace;
  readonly settings: AdminSettingsNamespace;
  readonly orgLimits: AdminOrgLimitsNamespace;
  readonly orgs: AdminOrgsNamespace;
  constructor(private readonly client: LiteGenClient) {
    this.models = new AdminModelsNamespace(client);
    this.providers = new AdminProvidersNamespace(client);
    this.routes = new AdminRoutesNamespace(client);
    this.settings = new AdminSettingsNamespace(client);
    this.orgLimits = new AdminOrgLimitsNamespace(client);
    this.orgs = new AdminOrgsNamespace(client);
  }

  /**
   * End every link litegen signed, gateway-wide (`POST /v1/admin/revoke-links`).
   * A bucket's own presigned links work until they expire.
   */
  revokeLinks(signal?: AbortSignal): Promise<LinksRevoked> {
    return this.client.request("POST", "/v1/admin/revoke-links", undefined, signal);
  }
  /**
   * Send a test alert to the `alert_webhook_url` of the gateway's settings, and
   * hear what its receiver answered. A 400 `no_alert_webhook`: there is none.
   */
  testAlert(signal?: AbortSignal): Promise<TestWebhookResponse> {
    return this.client.request("POST", "/v1/admin/alerts/test", undefined, signal);
  }
}

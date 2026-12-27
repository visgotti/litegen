/**
 * What the REST reference's commands send, by request schema. The OpenAPI
 * document has no examples, and one made up from a schema ("model": "string")
 * can't be run. scripts/api-reference.test.mjs holds each to its schema, asks
 * for one per body, and checks that the models named are in the catalog. In a
 * form, `@name` is a file.
 */
const SOMEONE = '7b0e2f6a-3c1d-4e8b-9a52-1f6d0c4b8e33';

export const REQUEST_EXAMPLES: Record<string, unknown> = {
  // Generations and their quotes
  ImageGenerationRequest: { model: 'openai/gpt-image-2.6-flare', prompt: 'a red fox in the snow' },
  ImageEditForm: { image: '@street.png', prompt: 'make it night', model: 'bfl/flux-2-pro' },
  VideoGenerationRequest: { model: 'runway/gen4.5', prompt: 'a red fox runs through the snow', duration_seconds: 5 },
  Model3dGenerationRequest: { model: 'meshy/meshy-7.5', prompt: 'a small wooden chair' },
  ImageSegmentationRequest: { model: 'fal/sam-3', image: '<the image, as base64>', prompts: [{ type: 'text', text: 'the fox' }] },
  CancelGenerationBody: { status: 'cancelled' },

  // Accounts and sign-in
  SignupRequest: { email: 'you@example.com', password: 'a-long-password', org_name: 'Acme' },
  LoginRequest: { email: 'you@example.com', password: 'a-long-password' },
  PatchAccountRequest: { current_password: 'a-long-password', new_password: 'another-long-password' },
  PasswordResetRequestBody: { email: 'you@example.com' },
  PasswordResetConfirmBody: { token: '<the token in the link>', new_password: 'another-long-password' },
  AcceptInvitationRequest: { password: 'a-long-password' },
  ApproveOAuthRequest: { org_id: SOMEONE, scopes: ['generate', 'read'] },

  // People
  InviteRequest: { email: 'teammate@example.com', role: 'member' },
  AddMemberRequest: { email: 'teammate@example.com', role: 'member' },
  UpdateMemberRequest: { role: 'admin' },
  PatchUserRequest: { is_active: false },
  TransferOwnerRequest: { new_owner_id: SOMEONE },
  OrgTransferOwnerRequest: { new_owner_user_id: SOMEONE },

  // Organizations, apps and keys
  CreateOrgRequest: { name: 'Acme' },
  UpdateOrgRequest: { name: 'Acme Labs' },
  SuspendOrgRequest: { reason: 'The invoice of November is open' },
  CreateAppRequest: { name: 'Mobile app' },
  UpdateAppRequest: { name: 'Mobile app, beta' },
  CreateApiKeyRequest: { name: 'production', scopes: 'generate,read', rpm_limit: 60 },
  UpdateApiKeyRequest: { rpm_limit: 120 },
  SetOrgAllowedModelsRequest: { models: ['openai/gpt-image-2.6-flare', 'runway/gen4.5'] },
  SetAppModelAccessRequest: { mode: 'select', models: ['openai/gpt-image-2.6-flare'] },
  CreateProviderCredentialRequest: { provider: 'openai', credentials: { api_key: '<your OpenAI key>' } },
  PutAppStorageRequest: { bucket_name: 'acme-media', region: 'us-east-1', access_key_id: '<key id>', secret_access_key: '<secret>' },
  PutAppAccessRequest: { mode: 'signed', signed_url_ttl_seconds: 3600 },

  // Limits and end users
  LimitsInput: { max_budget_usd: 50, soft_budget_usd: 40, budget_duration: '1mo', rpm_limit: 60 },
  CreateEndUserRequest: { id: 'customer-42', alias: 'Ada', limits: { max_budget_usd: 5, budget_duration: '1mo' } },
  UpdateEndUserRequest: { blocked: true },

  // The gateway
  GatewaySettings: { cache_enabled: true, cache_ttl_seconds: 3600 },
  RoutesDocument: { routes: [{ model: 'openai/*', deployments: [{ provider: 'openai', max_retries: 2 }] }] },
  PutProviderConfigRequest: { api_key: '<your OpenAI key>' },
  PatchProviderConfigRequest: { enabled: false },
  ImportProviderKeysRequest: { dry_run: true },
  ModelSchema: {
    id: 'openai/my-image-model',
    provider: 'openai',
    media_type: 'image',
    display_name: 'My image model',
    pricing: { base_cost_usd: 0.04 },
    capabilities: { text_to_image: true },
    prompt: { required: true, max_length: 2000 },
  },
  PatchModelStateRequest: { disabled: true },
};

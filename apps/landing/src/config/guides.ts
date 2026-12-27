/**
 * The guides in the repository's docs/, as the reference and the footer list
 * them; the messages have their names, under `guides.items`. No import here:
 * scripts/guides.test.mjs reads the file as it is and holds it to docs/.
 */
export const GUIDES = [
  { key: 'deploying', file: 'docs/deploying.md' },
  { key: 'configuration', file: 'docs/configuration.md' },
  { key: 'providers', file: 'docs/provider-config.md' },
  { key: 'api', file: 'docs/api.md' },
  { key: 'openaiSdk', file: 'docs/openai-sdk.md' },
  { key: 'models3d', file: 'docs/3d.md' },
  { key: 'uploads', file: 'docs/uploads.md' },
  { key: 'lateImages', file: 'docs/async-images.md' },
  { key: 'errors', file: 'docs/errors.md' },
  { key: 'management', file: 'docs/management-api.md' },
  { key: 'accounts', file: 'docs/accounts.md' },
  { key: 'gateway', file: 'docs/gateway-settings.md' },
  { key: 'storage', file: 'docs/storage-access.md' },
  { key: 'mcp', file: 'docs/mcp/README.md' },
  { key: 'hooks', file: 'docs/hooks.md' },
  { key: 'scaling', file: 'docs/scaling.md' },
  { key: 'monitoring', file: 'docs/monitoring.md' },
] as const;

export type GuideKey = (typeof GUIDES)[number]['key'];

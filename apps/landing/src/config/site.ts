/**
 * Static, non-translatable site configuration. Translatable copy lives in
 * `messages/<locale>.json`, the code samples in `samples.ts`; this holds URLs and
 * the structural lists (features, providers) that pair message keys with
 * icons/metadata.
 */
import { PROVIDER_CAPABILITIES } from '@/components/infra-flow/capabilities.generated';
import providerBrands from './providers.json';

export const siteConfig = {
  name: 'LiteGen',
  url: process.env.NEXT_PUBLIC_SITE_URL || 'https://litegen.ai',
  /** Hosted dashboard / app (OAuth sign-in). The "Dashboard" CTAs point here. */
  appUrl: 'https://app.litegen.ai',
  githubUrl: 'https://github.com/visgotti/litegen',
  docsUrl: 'https://github.com/visgotti/litegen/blob/main/docs/README.md',
  licenseUrl: 'https://github.com/visgotti/litegen/blob/main/LICENSE',
  /**
   * The 3D converter's page (apps/3d-converter), where it goes out with this site:
   * deploy.js says so to the build. A site of its own, so its links are plain ones.
   */
  converterUrl: process.env.NEXT_PUBLIC_CONVERTER === 'true' ? `${process.env.NEXT_PUBLIC_BASE_PATH?.trim().replace(/\/$/, '') || ''}/3d-converter/` : null,
  /** A file of the repository, by its path from the root (`docs/errors.md`). */
  fileUrl: (path: string) => `https://github.com/visgotti/litegen/blob/main/${path}`,
} as const;

/** Feature cards: message key (under `features.items`) + lucide icon name. */
export const FEATURES = [
  { key: 'unified', icon: 'Plug' },
  { key: 'routing', icon: 'Route' },
  { key: 'model3d', icon: 'Box' },
  { key: 'cost', icon: 'LineChart' },
  { key: 'budgets', icon: 'Wallet' },
  { key: 'keys', icon: 'KeyRound' },
  { key: 'caching', icon: 'Zap' },
  { key: 'webhooks', icon: 'Webhook' },
  { key: 'mcp', icon: 'Cable' },
  { key: 'observability', icon: 'Activity' },
  { key: 'dashboard', icon: 'LayoutDashboard' },
  { key: 'selfhosted', icon: 'Server' },
] as const;

/**
 * Supported providers: every provider in litegen's catalog, in display order.
 * The brand data (name, logo) lives in `providers.json`; what each one makes
 * comes from the catalog-derived capability snapshot, so a chip's Image /
 * Video / 3D tags can't drift from what ships. `derive-capabilities.test.mjs`
 * fails when the list and the catalog disagree.
 */
export interface ProviderInfo {
  /** The catalog's provider id, e.g. "bfl". */
  id: string;
  name: string;
  /** Logo filename under public/logos/ (full-colour brand mark). */
  logo?: string;
  image: boolean;
  video: boolean;
  model3d: boolean;
}

export const PROVIDERS: readonly ProviderInfo[] = providerBrands.map((p) => {
  const outputs = PROVIDER_CAPABILITIES[p.id]?.outputs ?? { image: false, video: false, model3d: false };
  return { ...p, ...outputs };
});

// What a list of models shows, the same on the Models page, in the Playground
// and under Providers: which of them and in what order, what finds one, and how
// its price reads. Kept free of React so that it is unit-tested.
import type { ModelInfo } from '@litegen/sdk';
import { formatCost } from '../money';

/** The provider of the test models: they cost nothing and reach no vendor. */
export const TESTS = 'mock';

/** `setup`: a generation with it would reach no vendor yet, its provider's key being missing or not enough. */
export type Availability = 'live' | 'mock' | 'setup';

export function availabilityOf(m: ModelInfo): Availability {
  if (!m.is_available) return 'setup';
  return m.provider === TESTS ? 'mock' : 'live';
}

/** The models worth listing: nobody misses a test model where the test provider is off. */
export function offered(models: readonly ModelInfo[]): ModelInfo[] {
  return models.filter(m => m.is_available || m.provider !== TESTS);
}

const RANK: Record<Availability, number> = { live: 0, mock: 1, setup: 2 };

/** Those that work, the test models, then those that can't be used yet; each by id. */
export function inOrder(models: readonly ModelInfo[]): ModelInfo[] {
  return [...models].sort((a, b) => RANK[availabilityOf(a)] - RANK[availabilityOf(b)] || a.id.localeCompare(b.id));
}

/**
 * The model the Playground starts with: a test model whose picture can be seen
 * and costs nothing, else the cheapest that draws from words alone. '' when none
 * can be used: starting on one that can't would be a first try that fails.
 */
export function firstChoice(models: readonly ModelInfo[]): string {
  const usable = inOrder(models.filter(m => m.is_available));
  const price = (m: ModelInfo) => m.pricing?.base_cost_usd ?? Infinity;
  const [cheapest] = usable.filter(m => m.media_type === 'image' && m.status === 'active' && m.capabilities.supports_text_to_image).sort((a, b) => price(a) - price(b));
  return (usable.find(m => m.id === 'mock/visual-image-gen') ?? usable.find(m => m.provider === TESTS) ?? cheapest ?? usable[0])?.id ?? '';
}

/** What people call what a model makes. */
const MAKES: Record<string, string> = { image: 'image', video: 'video', model3d: '3d mesh model3d' };

/**
 * Whether what was typed finds the model: every word of it, in any order, in
 * its id, its name or the kind of thing it makes. Several words may also say
 * what it is for ("image to video"), which its tags hold; one word doesn't look
 * there, or "image" would find every model that turns an image into a clip.
 */
export function fits(m: ModelInfo, typed: string): boolean {
  const words = typed.toLowerCase().split(/\s+/).filter(Boolean);
  const about = [m.id, m.name, MAKES[m.media_type] ?? m.media_type, ...(words.length > 1 ? m.tags ?? [] : [])].join(' ').toLowerCase();
  return words.every(word => about.includes(word));
}

/** The models to pick from that `typed` finds: the usable ones, and apart from them those that can't be used yet. */
export function choices(models: readonly ModelInfo[], typed: string): { usable: ModelInfo[]; others: ModelInfo[] } {
  const found = inOrder(models.filter(m => fits(m, typed)));
  return { usable: found.filter(m => m.is_available), others: found.filter(m => !m.is_available) };
}

/** The models of each provider, in the order the first of each stands in. */
export function byProvider(models: readonly ModelInfo[]): Array<{ provider: string; models: ModelInfo[] }> {
  const groups = new Map<string, ModelInfo[]>();
  for (const m of models) {
    const group = groups.get(m.provider);
    if (group) group.push(m);
    else groups.set(m.provider, [m]);
  }
  return [...groups].map(([provider, of]) => ({ provider, models: of }));
}

/**
 * What a video's price says of its length: what a second costs, where each
 * costs the same, and for how many the price is, where another number costs
 * something else. Neither where the length changes nothing.
 */
type Pricing = NonNullable<ModelInfo['pricing']> & { usd_per_second?: number | null; default_seconds?: number | null };

export interface Price {
  /** What to compare: `$0.246 / s`. */
  rate: string;
  /** What the rate comes to: `$7.38 for 30 s`; '' where the rate says it all. */
  note: string;
}

/** A model's price with every parameter at its default, or null for one that has none. */
export function priceOf({ media_type, pricing }: Pick<ModelInfo, 'media_type' | 'pricing'>): Price | null {
  if (!pricing) return null;
  const { base_cost_usd: whole, usd_per_second: rate, default_seconds: seconds } = pricing as Pricing;
  const forLength = seconds != null ? `${formatCost(whole)} for ${seconds} s` : '';
  if (rate != null) return { rate: `${formatCost(rate)} / s`, note: forLength || 'of its source clip' };
  if (forLength) return { rate: forLength, note: 'varies with the length' };
  return { rate: `${formatCost(whole)} / ${media_type === 'video' ? 'clip' : 'request'}`, note: '' };
}

/** The number to sort prices by: what a second costs where there is such a rate, else the whole. A model without a price comes last. */
export function rateOf({ pricing }: Pick<ModelInfo, 'pricing'>): number {
  return (pricing as Pricing | null | undefined)?.usd_per_second ?? pricing?.base_cost_usd ?? Infinity;
}

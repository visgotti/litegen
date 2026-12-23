import { ProviderMode } from '../../common/enums';
import { ProviderConfig } from '../types';

/** xAI (Grok Imagine): no scraper; every price is curated by hand (manual mode). */
export const config: ProviderConfig = {
  id: 'xai',
  displayName: 'xAI',
  mode: ProviderMode.MANUAL,
  cronSchedule: null,
  pricingUrl: 'https://docs.grok.com/developers/models',
  notes: 'Per-image and per-second prices from each model\'s page, curated by hand.',
};

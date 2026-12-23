import { ProviderMode } from '../../common/enums';
import { ProviderConfig } from '../types';

/** Alibaba Cloud Model Studio: no scraper; every price is curated by hand (manual mode). */
export const config: ProviderConfig = {
  id: 'alibaba',
  displayName: 'Alibaba Cloud Model Studio',
  mode: ProviderMode.MANUAL,
  cronSchedule: null,
  pricingUrl: 'https://www.alibabacloud.com/help/en/model-studio/model-pricing',
  notes: 'Singapore (International scope) prices from its pricing page, curated by hand.',
};

import type { EntityLimits } from '@litegen/sdk';
import { client } from './sdk-client';

/** What this gateway's operator lets the organization in the header use; null while nothing holds it. */
export async function readOrgCap(signal: AbortSignal): Promise<EntityLimits | null> {
  return (await client.limits.listPage({ entityType: 'org_cap', perPage: 1 }, signal)).data[0] ?? null;
}

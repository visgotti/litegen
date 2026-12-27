import type { Generation } from '@litegen/sdk';
import { useLoad } from '../hooks/useLoad';
import { client } from '../sdk-client';

/** How many recent generations the source picker looks through. */
const RECENT = 100;

/**
 * The caller's completed generations of one media type, newest first: what a
 * `source_model` / `source_video` picker offers (an operation reads a
 * generation by id, `GET /v1/generations/{id}`). `wanted` false asks nothing,
 * while the source is a URL or a file.
 */
export function useRecentGenerations(mediaType: 'model3d' | 'video', wanted: boolean) {
  const { data, loading, error, reload } = useLoad(wanted ? 'recent' : null, signal => client.generations.list({ per_page: RECENT }, signal));
  const items: Generation[] = (data?.data ?? []).filter(g => g.media_type === mediaType && g.status === 'completed');
  return { items, loading, error, reload };
}

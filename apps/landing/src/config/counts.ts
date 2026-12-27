/**
 * How much the catalog holds, for the pages' words. It reads the whole catalog:
 * import it where the page is built, never in a 'use client' component, or every
 * visitor downloads two megabytes for two numbers (e2e/site.test.mjs watches the
 * home page's weight).
 */
import { MODELS } from './models.generated';
import { PROVIDERS } from './site';

export const COUNTS = { models: MODELS.length, vendors: PROVIDERS.length } as const;

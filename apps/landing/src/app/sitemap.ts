import type { MetadataRoute } from 'next';
import { routing } from '@/i18n/routing';
import { siteConfig } from '@/config/site';

// Emit a static sitemap.xml at build time (required by `output: 'export'`).
export const dynamic = 'force-static';

/** The site's pages, under each language. */
const PAGES = [
  { path: '', priority: 1 },
  { path: '/reference', priority: 0.9 },
];

/** One entry per page and locale, each advertising its hreflang alternates. */
export default function sitemap(): MetadataRoute.Sitemap {
  const now = new Date();
  const converter = siteConfig.converterUrl ? [{ url: `${siteConfig.url}/3d-converter/`, lastModified: now, priority: 0.7 }] : [];
  const pages = PAGES.flatMap(({ path, priority }) => {
    const at = (locale: string) => `${siteConfig.url}/${locale}${path}`;
    const languages = { ...Object.fromEntries(routing.locales.map((l) => [l, at(l)])), 'x-default': at(routing.defaultLocale) };
    return routing.locales.map((locale) => ({
      url: at(locale),
      lastModified: now,
      changeFrequency: 'weekly' as const,
      priority: locale === routing.defaultLocale ? priority : priority - 0.2,
      alternates: { languages },
    }));
  });
  return [...pages, ...converter];
}

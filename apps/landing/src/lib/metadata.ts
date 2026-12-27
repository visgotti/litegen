import type { Metadata } from 'next';
import { siteConfig } from '@/config/site';
import { routing } from '@/i18n/routing';

/**
 * What a page says of itself to search engines and to the preview of a shared
 * link. A page says all of it: what one leaves out Next takes from the layout,
 * and the reference went about with the home page's title and address.
 */
export function pageMetadata(page: { locale: string; path?: string; title: string; description: string }): Metadata {
  const { locale, path = '', title, description } = page;
  const at = (lang: string) => `${siteConfig.url}/${lang}${path}`;
  const card = { url: `${siteConfig.url}/${locale}/opengraph-image`, width: 1200, height: 630, alt: title };
  return {
    title,
    description,
    alternates: {
      canonical: at(locale),
      languages: { ...Object.fromEntries(routing.locales.map((lang) => [lang, at(lang)])), 'x-default': at(routing.defaultLocale) },
    },
    openGraph: { type: 'website', siteName: siteConfig.name, title, description, url: at(locale), locale, images: [card] },
    twitter: { card: 'summary_large_image', title, description, images: [card] },
  };
}

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { ImageResponse } from 'next/og';
import { getTranslations } from 'next-intl/server';
import { COUNTS } from '@/config/counts';
import { routing } from '@/i18n/routing';

// Social share card, generated at build time (no network/font fetch needed), in
// the page's language. lib/metadata.ts names it, with its size and its words.
export const size = { width: 1200, height: 630 };
export const contentType = 'image/png';

// Prebuild one card per locale (required by `output: 'export'`).
export const dynamic = 'force-static';
export function generateStaticParams() {
  return routing.locales.map((locale) => ({ locale }));
}

/** The large logo, which the pages don't ship. */
const LOGO = `data:image/png;base64,${readFileSync(join(process.cwd(), 'brand', 'litegen-logo-371.png')).toString('base64')}`;

export default async function OpengraphImage({ params }: { params: { locale: string } }) {
  const { locale } = await params;
  const t = await getTranslations({ locale, namespace: 'hero' });
  return new ImageResponse(
    (
      <div
        style={{
          height: '100%',
          width: '100%',
          display: 'flex',
          flexDirection: 'column',
          justifyContent: 'center',
          padding: '80px',
          background: '#0f1117',
          color: '#e1e4e8',
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', gap: 24 }}>
          {/* eslint-disable-next-line @next/next/no-img-element, jsx-a11y/alt-text */}
          <img src={LOGO} width={100} height={80} />
          <div style={{ fontSize: 44, fontWeight: 700 }}>LiteGen</div>
        </div>
        <div style={{ display: 'flex', fontSize: 68, fontWeight: 800, marginTop: 40, maxWidth: 1000, lineHeight: 1.1 }}>{t('title')}</div>
        <div style={{ display: 'flex', fontSize: 30, color: '#9aa4b2', marginTop: 28, maxWidth: 1000 }}>{t('card', COUNTS)}</div>
      </div>
    ),
    { ...size },
  );
}

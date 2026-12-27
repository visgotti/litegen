import Link from 'next/link';
import { routing } from '@/i18n/routing';

function Ways({ to, label }: { to: Record<string, string>; label: string }) {
  return (
    <nav aria-label={label} style={{ display: 'flex', flexWrap: 'wrap', justifyContent: 'center', gap: '8px 24px' }}>
      {Object.entries(to).map(([href, name]) => (
        <Link key={href} href={href} style={{ color: '#25b6ed', fontWeight: 600 }}>
          {name}
        </Link>
      ))}
    </nav>
  );
}

/**
 * The page of an address nobody has (404.html, which the web server sends). It
 * renders outside the `[locale]` layout, so it provides its own <html>/<body>,
 * and one page serves every language, so it says so in each.
 */
export default function NotFound() {
  return (
    <html lang={routing.defaultLocale} style={{ colorScheme: 'dark' }}>
      <body
        style={{
          margin: 0,
          minHeight: '100vh',
          boxSizing: 'border-box',
          display: 'grid',
          placeContent: 'center',
          background: '#0f1117',
          color: '#e1e4e8',
          fontFamily: 'system-ui, sans-serif',
          textAlign: 'center',
          padding: 24,
        }}
      >
        <title>Page not found · LiteGen</title>
        <main>
          <h1 style={{ fontSize: 48, margin: 0 }}>404</h1>
          <p>There is no page at this address.</p>
          <Ways to={{ '/en': 'LiteGen', '/en/reference': 'Models, prices & API reference' }} label="Pages" />
          <div lang="es">
            <p style={{ marginTop: 40 }}>No hay ninguna página en esta dirección.</p>
            <Ways to={{ '/es': 'LiteGen', '/es/reference': 'Modelos, precios y referencia de la API' }} label="Páginas" />
          </div>
        </main>
      </body>
    </html>
  );
}

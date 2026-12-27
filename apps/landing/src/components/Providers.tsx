import { useTranslations } from 'next-intl';
import { ArrowRight } from 'lucide-react';
import { COUNTS } from '@/config/counts';
import { PROVIDERS } from '@/config/site';
import { Link } from '@/i18n/navigation';
import styles from './Providers.module.css';

// Mirror next.config's basePath so logo URLs resolve under a subpath deploy
// (e.g. GitHub Pages) as well as at the domain root (Cloudflare).
const BASE = process.env.NEXT_PUBLIC_BASE_PATH?.trim().replace(/\/$/, '') || '';

export function Providers() {
  const t = useTranslations('providers');

  return (
    <section id="providers" className={styles.section}>
      <div className="container">
        <header className={styles.head}>
          <h2 className={styles.heading}>{t('heading')}</h2>
          <p className={styles.sub}>{t('subheading', { count: PROVIDERS.length })}</p>
        </header>

        <ul className={styles.grid}>
          {PROVIDERS.map((p) => (
            <li key={p.id} className={styles.chip}>
              {p.logo ? (
                <span className={styles.logo} aria-hidden="true">
                  {/* eslint-disable-next-line @next/next/no-img-element */}
                  <img src={`${BASE}/logos/${p.logo}`} alt="" loading="lazy" decoding="async" />
                </span>
              ) : (
                <span className={styles.dot} aria-hidden="true">
                  {p.name.charAt(0)}
                </span>
              )}
              <span className={styles.name}>{p.name}</span>
              <span className={styles.tags}>
                {p.image && <span className={styles.tag}>{t('image')}</span>}
                {p.video && (
                  <span className={`${styles.tag} ${styles.tagVideo}`}>{t('video')}</span>
                )}
                {p.model3d && (
                  <span className={`${styles.tag} ${styles.tag3d}`}>{t('model3d')}</span>
                )}
              </span>
            </li>
          ))}
          <li className={`${styles.chip} ${styles.more}`}>{t('more')}</li>
        </ul>

        <Link className={`btn btn-secondary ${styles.all}`} href="/reference#models">
          {t('allModels', COUNTS)}
          <ArrowRight size={16} aria-hidden="true" />
        </Link>
      </div>
    </section>
  );
}

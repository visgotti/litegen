import { useTranslations } from 'next-intl';
import { Layers } from 'lucide-react';
import { GUIDES } from '@/config/guides';
import { siteConfig } from '@/config/site';
import { Link } from '@/i18n/navigation';
import styles from './Footer.module.css';

/** The foot of every page: its own places, the guides in the repository, and the project. */
export function Footer() {
  const t = useTranslations('footer');
  const guides = useTranslations('guides');
  const out = { target: '_blank', rel: 'noreferrer' };

  return (
    <footer className={styles.footer}>
      <div className={`container ${styles.inner}`}>
        <div className={styles.brandCol}>
          <span className={styles.brand}>
            <span className={styles.mark} aria-hidden="true">
              <Layers size={16} />
            </span>
            LiteGen
          </span>
          <p className={styles.tagline}>{t('tagline')}</p>
        </div>

        <nav className={styles.columns} aria-label={t('label')}>
          <div>
            <h2 className={styles.title}>{t('product')}</h2>
            <ul>
              <li><Link href="/#quickstart">{t('quickstart')}</Link></li>
              <li><Link href="/reference#models">{t('models')}</Link></li>
              <li><Link href="/reference#rest">{t('reference')}</Link></li>
              <li><Link href="/reference#sdks">{t('sdks')}</Link></li>
              {siteConfig.converterUrl && <li><a href={siteConfig.converterUrl}>{t('converter')}</a></li>}
            </ul>
          </div>
          <div className={styles.guides}>
            <h2 className={styles.title}>{guides('heading')}</h2>
            <ul>
              {GUIDES.map(({ key, file }) => (
                <li key={key}><a href={siteConfig.fileUrl(file)} {...out}>{guides(`items.${key}`)}</a></li>
              ))}
            </ul>
          </div>
          <div>
            <h2 className={styles.title}>{t('project')}</h2>
            <ul>
              <li><a href={siteConfig.githubUrl} {...out}>{t('github')}</a></li>
              <li><a href={siteConfig.docsUrl} {...out}>{t('docs')}</a></li>
              <li><a href={siteConfig.licenseUrl} {...out}>{t('license')}</a></li>
            </ul>
          </div>
        </nav>
      </div>
      <div className={`container ${styles.legal}`}>
        <span>© {siteConfig.name}</span>
        <span>{t('rights')}</span>
      </div>
    </footer>
  );
}

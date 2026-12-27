import { useTranslations } from 'next-intl';
import { Github, LayoutDashboard } from 'lucide-react';
import { siteConfig } from '@/config/site';
import { Link } from '@/i18n/navigation';
import { Brand } from './Brand';
import { LangSwitcher } from './LangSwitcher';
import { NavMenu } from './NavMenu';
import styles from './Nav.module.css';

export function Nav() {
  const t = useTranslations('nav');
  const links = (
    <>
      <a href="#how-it-works">{t('howItWorks')}</a>
      <a href="#features">{t('features')}</a>
      <a href="#providers">{t('providers')}</a>
      <a href="#quickstart">{t('quickstart')}</a>
      <Link href="/reference">{t('reference')}</Link>
    </>
  );

  return (
    <header className={styles.header}>
      <div className={`container ${styles.inner}`}>
        <a href="#top" className={styles.brand} aria-label={siteConfig.name}>
          <Brand />
        </a>

        <nav className={styles.links} aria-label={t('label')}>
          {links}
        </nav>

        <div className={styles.actions}>
          <LangSwitcher />
          <a className={`btn btn-primary ${styles.dashboard}`} href={siteConfig.appUrl}>
            <LayoutDashboard size={16} aria-hidden="true" />
            {t('dashboard')}
          </a>
          <a
            className={`btn btn-secondary ${styles.github}`}
            href={siteConfig.githubUrl}
            target="_blank"
            rel="noreferrer"
          >
            <Github size={16} aria-hidden="true" />
            {t('github')}
          </a>
          <NavMenu label={t('label')}>{links}</NavMenu>
        </div>
      </div>
    </header>
  );
}

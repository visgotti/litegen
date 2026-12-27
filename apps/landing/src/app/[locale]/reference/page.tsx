import type { Metadata } from 'next';
import { getTranslations, setRequestLocale } from 'next-intl/server';
import { Github } from 'lucide-react';
import { Link } from '@/i18n/navigation';
import { routing } from '@/i18n/routing';
import { COUNTS } from '@/config/counts';
import { siteConfig } from '@/config/site';
import { pageMetadata } from '@/lib/metadata';
import { Brand } from '@/components/Brand';
import { LangSwitcher } from '@/components/LangSwitcher';
import { SdkUsage } from '@/components/SdkUsage';
import { ModelsReference } from '@/components/ModelsReference';
import { RestGuide } from '@/components/RestGuide';
import { ApiReference } from '@/components/ApiReference';
import { Footer } from '@/components/Footer';
import styles from './reference.module.css';

type Props = { params: Promise<{ locale: string }> };

/** Pre-render the reference for every supported locale. */
export function generateStaticParams() {
  return routing.locales.map((locale) => ({ locale }));
}

export async function generateMetadata({ params }: Props): Promise<Metadata> {
  const { locale } = await params;
  const t = await getTranslations({ locale, namespace: 'meta' });
  return pageMetadata({ locale, path: '/reference', title: t('referenceTitle', COUNTS), description: t('referenceDescription', COUNTS) });
}

/**
 * Single developer-reference page: SDK usage, the per-model capability table,
 * and the full REST API reference — everything on one page. Replaces the old
 * split between the `#sdks` homepage section and the standalone `/api` page.
 */
export default async function ReferencePage({ params }: Props) {
  const { locale } = await params;
  setRequestLocale(locale);
  const t = await getTranslations('reference');

  return (
    <>
      <header className={styles.bar}>
        <div className={`container ${styles.barInner}`}>
          <Link href="/" className={styles.brand} aria-label={siteConfig.name}>
            <Brand />
          </Link>
          <nav className={styles.jump} aria-label={t('title')}>
            <a href="#sdks">{t('sdkSectionTitle')}</a>
            <a href="#models">{t('modelsHeading')}</a>
            <a href="#rest">{t('restHeading')}</a>
          </nav>
          <LangSwitcher />
          <a
            className={`btn btn-secondary ${styles.github}`}
            href={siteConfig.githubUrl}
            target="_blank"
            rel="noreferrer"
          >
            <Github size={16} aria-hidden="true" />
            GitHub
          </a>
        </div>
      </header>
      <main className={styles.page}>
        <div className={`container ${styles.intro}`}>
          <h1 className={styles.heading}>{t('heading')}</h1>
          <p className={styles.sub}>{t('intro', COUNTS)}</p>
        </div>
        <SdkUsage />
        <ModelsReference />
        <section id="rest" className={styles.rest}>
          <div className="container">
            <h2 className={styles.restHeading}>{t('restHeading')}</h2>
            <p className={styles.sub}>{t('restSub')}</p>
          </div>
          <RestGuide />
          <ApiReference />
        </section>
      </main>
      <Footer />
    </>
  );
}

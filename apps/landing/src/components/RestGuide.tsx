import { useTranslations } from 'next-intl';
import { ArrowUpRight } from 'lucide-react';
import { GUIDES, type GuideKey } from '@/config/guides';
import { siteConfig } from '@/config/site';
import { ApiText } from './ApiText';
import styles from './RestGuide.module.css';

/** What every error looks like (docs/errors.md). */
const ERROR = `{"error": {
  "message": "model 'openai/gpt-image-9' not found",
  "type": "validation_error",
  "code": "model_not_found",
  "param": "model"
}}`;

/** What all operations share, before the list of them: each in a few lines, with the guide that has the rest. */
export function RestGuide() {
  const t = useTranslations('reference.basics');
  const guides = useTranslations('guides');
  const link = (key: GuideKey) => (
    <a className={styles.link} href={siteConfig.fileUrl(GUIDES.find((g) => g.key === key)!.file)} target="_blank" rel="noreferrer">
      {guides(`items.${key}`)} <ArrowUpRight size={14} aria-hidden="true" />
    </a>
  );

  return (
    <div className="container">
      <div className={styles.grid}>
        <section className={styles.card}>
          <h3 className={styles.title}>{t('address.title')}</h3>
          <ApiText className={styles.text} text={t('address.text')} />
          {link('deploying')}
        </section>
        <section className={styles.card}>
          <h3 className={styles.title}>{t('key.title')}</h3>
          <ApiText className={styles.text} text={t('key.text')} />
          {link('management')}
        </section>
        <section className={styles.card}>
          <h3 className={styles.title}>{t('jobs.title')}</h3>
          {/* `{id}` as it stands in a path: in a message it would be a placeholder. */}
          <ApiText className={styles.text} text={t('jobs.text', { id: '{id}' })} />
          {link('api')}
        </section>
        <section className={`${styles.card} ${styles.wide}`}>
          <div>
            <h3 className={styles.title}>{t('errors.title')}</h3>
            <ApiText className={styles.text} text={t('errors.text')} />
            {link('errors')}
          </div>
          <pre className={styles.code} tabIndex={0}>
            <code>{ERROR}</code>
          </pre>
        </section>
        <section className={styles.card}>
          <h3 className={styles.title}>{t('repeats.title')}</h3>
          <ApiText className={styles.text} text={t('repeats.text')} />
          {link('api')}
        </section>
      </div>

      <nav className={styles.guides} aria-labelledby="guides">
        <h3 id="guides" className={styles.title}>{guides('heading')}</h3>
        <ul>
          {GUIDES.map(({ key }) => (
            <li key={key}>{link(key)}</li>
          ))}
        </ul>
      </nav>
    </div>
  );
}

import { useTranslations } from 'next-intl';
import { QUICKSTART_CALL, QUICKSTART_RUN, SAMPLE_IMAGE_MODEL } from '@/config/samples';
import { Link } from '@/i18n/navigation';
import { CodeBlock } from './CodeBlock';
import styles from './Quickstart.module.css';

/** From nothing to a picture: start a gateway with Docker, then call it. */
export function Quickstart() {
  const t = useTranslations('quickstart');
  const labels = { copyLabel: t('copy'), copiedLabel: t('copied'), lang: 'bash' };

  return (
    <section id="quickstart" className={styles.section}>
      <div className="container">
        <header className={styles.head}>
          <h2 className={styles.heading}>{t('heading')}</h2>
          <p className={styles.sub}>{t('subheading')}</p>
        </header>

        <ol className={styles.steps}>
          <li className={styles.step}>
            <h3 className={styles.title}>{t('runTitle')}</h3>
            <CodeBlock code={QUICKSTART_RUN} {...labels} />
            <p className={styles.note}>{t('runNote')}</p>
          </li>
          <li className={styles.step}>
            <h3 className={styles.title}>{t('callTitle')}</h3>
            <CodeBlock code={QUICKSTART_CALL} {...labels} />
            <p className={styles.note}>
              {t.rich('callNote', {
                model: () => <code>{SAMPLE_IMAGE_MODEL}</code>,
                link: (words) => <Link href="/reference#models">{words}</Link>,
              })}
            </p>
          </li>
        </ol>
      </div>
    </section>
  );
}

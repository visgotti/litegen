'use client';

/**
 * SDK usage section — a small TypeScript/Python toggle showing how to install a
 * first-party SDK and generate an image, a video or a 3D model. The code
 * snippets live in `config/samples.ts` (untranslated); only the surrounding
 * labels are localized.
 */
import { useState } from 'react';
import { useTranslations } from 'next-intl';
import { CodeBlock } from './CodeBlock';
import { SDK_PY_CODE, SDK_PY_INSTALL, SDK_TS_CODE, SDK_TS_INSTALL } from '@/config/samples';
import styles from './SdkUsage.module.css';

const LANGS = ['ts', 'py'] as const;
type Lang = (typeof LANGS)[number];

export function SdkUsage() {
  const t = useTranslations('sdks');
  const [lang, setLang] = useState<Lang>('ts');

  const install = lang === 'ts' ? SDK_TS_INSTALL : SDK_PY_INSTALL;
  const code = lang === 'ts' ? SDK_TS_CODE : SDK_PY_CODE;
  const copy = t('copy');
  const copied = t('copied');

  // One tab is in the Tab key's way; the arrows go from it to the other, as in any row of tabs.
  const other = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (!['ArrowLeft', 'ArrowRight'].includes(e.key)) return;
    e.preventDefault();
    const next = lang === 'ts' ? 'py' : 'ts';
    setLang(next);
    document.getElementById(`sdk-${next}`)?.focus();
  };

  return (
    <section id="sdks" className={styles.section}>
      <div className="container">
        <header className={styles.head}>
          <h2 className={styles.heading}>{t('heading')}</h2>
          <p className={styles.sub}>{t('subheading')}</p>
        </header>

        <div className={styles.tabs} role="tablist" aria-label={t('tablistLabel')} onKeyDown={other}>
          {LANGS.map((l) => (
            <button
              key={l}
              type="button"
              role="tab"
              id={`sdk-${l}`}
              aria-selected={lang === l}
              aria-controls="sdk-panel"
              tabIndex={lang === l ? 0 : -1}
              className={`${styles.tab} ${lang === l ? styles.active : ''}`}
              onClick={() => setLang(l)}
            >
              {t(l === 'ts' ? 'typescript' : 'python')}
            </button>
          ))}
        </div>

        <div id="sdk-panel" role="tabpanel" aria-labelledby={`sdk-${lang}`}>
          <p className={styles.step}>{t('installLabel')}</p>
          <CodeBlock code={install} copyLabel={copy} copiedLabel={copied} lang="bash" />
          <p className={styles.note}>{t(lang === 'ts' ? 'installNoteTs' : 'installNotePy')}</p>

          <p className={styles.step}>{t('useLabel')}</p>
          <CodeBlock
            code={code}
            copyLabel={copy}
            copiedLabel={copied}
            lang={lang === 'ts' ? 'typescript' : 'python'}
          />
        </div>
      </div>
    </section>
  );
}

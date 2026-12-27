'use client';

import { Check, Link2 } from 'lucide-react';
import { useTranslations } from 'next-intl';
import { useCopy } from './useCopy';
import styles from './RowLink.module.css';

/** Copies the address that opens this row (`useOpenRows`). */
export function RowLink({ id }: { id: string }) {
  const t = useTranslations('reference');
  const [copied, copy] = useCopy();
  return (
    <button type="button" className={styles.link} onClick={() => copy(`${window.location.href.split('#')[0]}#${id}`)}>
      {copied ? <Check size={14} aria-hidden="true" /> : <Link2 size={14} aria-hidden="true" />}
      <span aria-live="polite">{t(copied ? 'linkCopied' : 'copyLink')}</span>
    </button>
  );
}

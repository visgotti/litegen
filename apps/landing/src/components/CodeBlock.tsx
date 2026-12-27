'use client';

import { useMemo } from 'react';
import { Check, Copy } from 'lucide-react';
import hljs from 'highlight.js/lib/core';
import typescript from 'highlight.js/lib/languages/typescript';
import python from 'highlight.js/lib/languages/python';
import bash from 'highlight.js/lib/languages/bash';
import { useCopy } from './useCopy';
import styles from './CodeBlock.module.css';

// Register only the languages our snippets use, to keep the bundle small.
hljs.registerLanguage('typescript', typescript);
hljs.registerLanguage('python', python);
hljs.registerLanguage('bash', bash);

type Props = {
  code: string;
  copyLabel: string;
  copiedLabel: string;
  /** Highlight language, e.g. "typescript" | "python" | "bash". */
  lang?: string;
};

export function CodeBlock({ code, copyLabel, copiedLabel, lang }: Props) {
  const [copied, copy] = useCopy();

  // Highlight deterministically so SSR and client hydration produce identical
  // markup. Falls back to plain (escaped) text for unknown/missing languages.
  const html = useMemo(() => {
    if (lang && hljs.getLanguage(lang)) {
      return hljs.highlight(code, { language: lang, ignoreIllegals: true }).value;
    }
    return null;
  }, [code, lang]);

  return (
    <div className={styles.wrap}>
      <button type="button" className={styles.copy} onClick={() => copy(code)}>
        {copied ? <Check size={15} aria-hidden="true" /> : <Copy size={15} aria-hidden="true" />}
        <span aria-live="polite">{copied ? copiedLabel : copyLabel}</span>
      </button>
      {/* A line can be longer than the block: the arrow keys scroll what has the focus. */}
      <pre className={styles.pre} tabIndex={0}>
        {html !== null ? (
          <code className="hljs" dangerouslySetInnerHTML={{ __html: html }} />
        ) : (
          <code className="hljs">{code}</code>
        )}
      </pre>
    </div>
  );
}

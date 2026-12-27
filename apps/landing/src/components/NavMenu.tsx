'use client';

import { useEffect, useRef } from 'react';
import { Menu } from 'lucide-react';
import styles from './Nav.module.css';

/**
 * The bar's links behind one button, where the bar has no room for them. It is a
 * <details>, so it opens without script too; script closes it again, once a link
 * is followed, on a press outside it and on Escape.
 */
export function NavMenu({ label, children }: { label: string; children: React.ReactNode }) {
  const menu = useRef<HTMLDetailsElement>(null);

  useEffect(() => {
    const outside = (e: PointerEvent) => {
      if (menu.current && !menu.current.contains(e.target as Node)) menu.current.open = false;
    };
    document.addEventListener('pointerdown', outside);
    return () => document.removeEventListener('pointerdown', outside);
  }, []);

  return (
    <details
      ref={menu}
      className={styles.menu}
      onClick={(e) => {
        if (menu.current && (e.target as HTMLElement).closest('a')) menu.current.open = false;
      }}
      onKeyDown={(e) => {
        if (e.key !== 'Escape' || !menu.current?.open) return;
        menu.current.open = false;
        menu.current.querySelector('summary')?.focus();
      }}
    >
      <summary className={styles.menuButton} aria-label={label}>
        <Menu size={20} aria-hidden="true" />
      </summary>
      <nav className={styles.sheet} aria-label={label}>
        {children}
      </nav>
    </details>
  );
}

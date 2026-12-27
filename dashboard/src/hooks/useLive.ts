import { useState } from 'react';

const EVERY_MS = 5000;

export interface Live {
  on: boolean;
  set: (on: boolean) => void;
  /** For the page's `useLoad`: read again, so many milliseconds after each answer. */
  again?: () => number;
}

/** Whether a page reads what it shows again every few seconds. Chosen for each page, and kept. */
export function useLive(page: string): Live {
  const key = `litegen_live_${page}`;
  const [on, setOn] = useState(() => localStorage.getItem(key) === 'true');
  const set = (now: boolean) => {
    setOn(now);
    localStorage.setItem(key, String(now));
  };
  return { on, set, again: on ? () => EVERY_MS : undefined };
}

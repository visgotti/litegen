export interface Toast {
  id: number;
  message: string;
  level: 'info' | 'error';
  ttlMs: number;
}

let counter = 0;
let listeners: Array<(t: Toast) => void> = [];

export function subscribe(fn: (t: Toast) => void): () => void {
  listeners.push(fn);
  return () => {
    listeners = listeners.filter(l => l !== fn);
  };
}

/** Say that something went through. A failure is said where it happened instead (`ErrorBanner`), and stays there. */
export function showToast(message: string, level: Toast['level'] = 'info'): void {
  const toast: Toast = { id: counter++, message, level, ttlMs: level === 'error' ? 8000 : 4000 };
  listeners.forEach(fn => fn(toast));
}

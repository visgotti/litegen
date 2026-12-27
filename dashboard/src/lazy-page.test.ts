import { describe, expect, it } from 'vitest';
import { mayLoadAnew } from './lazy-page';

const store = () => {
  const kept = new Map<string, string>();
  return { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => { kept.set(k, v); } };
};

describe('mayLoadAnew', () => {
  it('loads the dashboard anew for a file that is gone, and not twice in a row', () => {
    const kept = store();
    expect(mayLoadAnew(kept, 1_000_000)).toBe(true);
    expect(mayLoadAnew(kept, 1_001_000), 'it failed again at once: another reason').toBe(false);
  });

  it('does so again for a deploy later on', () => {
    const kept = store();
    mayLoadAnew(kept, 1_000_000);
    expect(mayLoadAnew(kept, 1_000_000 + 3_600_000)).toBe(true);
  });
});

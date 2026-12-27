import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { afterWaiting } from './again';

/** What of a page tells whether anybody sees it. */
class Page extends EventTarget {
  hidden = false;
  turn(hidden: boolean) {
    this.hidden = hidden;
    this.dispatchEvent(new Event('visibilitychange'));
  }
}

describe('reading a list again', () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => { vi.useRealTimers(); });

  it('happens once its time has come', () => {
    const read = vi.fn();
    afterWaiting(5000, read, new Page());
    vi.advanceTimersByTime(4999);
    expect(read).not.toHaveBeenCalled();
    vi.advanceTimersByTime(60_000);
    expect(read).toHaveBeenCalledTimes(1);
  });

  it('waits while nobody sees the page, and happens as soon as somebody does', () => {
    const [read, page] = [vi.fn(), new Page()];
    page.turn(true);
    afterWaiting(5000, read, page);
    vi.advanceTimersByTime(3_600_000);
    expect(read).not.toHaveBeenCalled();
    page.turn(false);
    page.turn(true);
    page.turn(false);
    expect(read).toHaveBeenCalledTimes(1);
  });

  it('does not come early for a page that was away for a moment', () => {
    const [read, page] = [vi.fn(), new Page()];
    afterWaiting(5000, read, page);
    page.turn(true);
    vi.advanceTimersByTime(1000);
    page.turn(false);
    expect(read).not.toHaveBeenCalled();
    vi.advanceTimersByTime(4000);
    expect(read).toHaveBeenCalledTimes(1);
  });

  it('can be called off, also when it is overdue', () => {
    const [read, page] = [vi.fn(), new Page()];
    page.turn(true);
    const off = afterWaiting(5000, read, page);
    vi.advanceTimersByTime(6000);
    off();
    page.turn(false);
    expect(read).not.toHaveBeenCalled();
  });
});

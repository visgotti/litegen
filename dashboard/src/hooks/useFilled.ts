import { useState } from 'react';
import { SAVED_MEANWHILE, overNewest, same } from '../components/over-newest';

/** A form filled with what is stored, and saved only over that. */
export function useFilled<F extends object>(first: () => F) {
  const [filled, setFilled] = useState(first);
  const [form, setForm] = useState(filled);
  /** Show what is stored `now` in place of `before`: what was typed since then stays. */
  const show = (now: F, before: F) => {
    setFilled(now);
    setForm(typed => overNewest(now, before, typed));
  };
  return {
    form,
    setForm,
    /** What is stored now: what was changed here and isn't saved stays. */
    refill: (now: F) => show(now, filled),
    /** The same with nothing left of what was typed. */
    reset: (now: F) => { setFilled(now); setForm(now); },
    /**
     * Send the form as it is shown, unless `read` finds something else stored
     * than it was filled with: that is shown, and nothing is sent. (What the form
     * says already is no news: the answer to its last save may have been lost.)
     * `send` gives what is stored after it.
     */
    save: async (read: () => Promise<F>, send: (form: F) => Promise<F>) => {
      const now = await read();
      if (!same(now, filled) && !same(now, form)) {
        show(now, filled);
        throw new Error(SAVED_MEANWHILE);
      }
      show(await send(form), form);
    },
  };
}

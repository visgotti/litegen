// A double click is one press. Its second half falls on whatever the first one has brought under the pointer: the panel
// that a row opened, the question that a button asked, Cancel where Generate stood. Nobody pressed that, and it may cost
// money or delete something. So it does nothing, here, before any page hears of it. A browser counts the presses that
// follow one another in one place (`MouseEvent.detail`), and has 0 there for the keyboard's.

/** What a press can be on. */
const CONTROL = 'a, button, summary, .openable, [role="option"], label, input, select, textarea, video';
/** Where every press counts, however quick. What one presses again and again says so: the next page, one more row. A field, a box to tick and a player are the browser's own. */
const REPEATS = '[data-repeats], label, input, select, textarea, video';

/** How soon after a press another in the same place is its second half, in milliseconds. A computer can be set to wait longer for one, and
 *  counts on until then: a press that comes later is one of its own. */
const SOON = 1000;

/** What a press on `target` is on. A box to tick and its name are one. */
function pressed(target: Element): Element {
  const at = target.closest(CONTROL) ?? target;
  return at.matches('input, select, textarea') ? at.closest('label') ?? at : at;
}

/** From here on the pages hear of a double click once. */
export function onePress(): void {
  let first: Element | null = null;
  let last = -Infinity;
  window.addEventListener('click', e => {
    if (!(e.target instanceof Element)) return;
    const at = pressed(e.target);
    const second = e.detail > 1 && e.timeStamp - last < SOON;
    if (e.detail > 0) last = e.timeStamp;
    if (e.detail > 0 && !second) first = at;
    if (!second || (at === first && at.matches(REPEATS))) return;
    e.preventDefault();
    e.stopPropagation();
  }, true);
}

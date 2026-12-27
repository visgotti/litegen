// Numbers, as a person types and reads them. A field is text until it is sent:
// blank means "not set" (null), and what is no number is said, never sent as
// null, which would clear the setting instead. Kept free of React so it is
// unit-tested.

/** The values a field may hold; without a `max`, anything from `min` up. */
export interface NumberRange { min: number; max?: number }

const within = (range: NumberRange | undefined) => (
  !range ? '' : range.max === undefined ? ` of at least ${range.min}` : ` from ${range.min} to ${range.max}`);

const outside = (n: number, range: NumberRange | undefined) => (
  range !== undefined && (n < range.min || (range.max !== undefined && n > range.max)));

/** The number typed, null for a blank field, or (a string) why it won't do. `what` can name its unit: "a number of seconds". */
export function numberIn(typed: string, name: string, range?: NumberRange, what = 'a number'): number | null | string {
  const v = typed.trim();
  if (v === '') return null;
  const n = Number(v);
  return !Number.isFinite(n) || outside(n, range) ? `${name} must be ${what}${within(range)}.` : n;
}

/** The same for a field that takes whole numbers only. */
export function wholeIn(typed: string, name: string, range?: NumberRange, what = 'a whole number'): number | null | string {
  const n = numberIn(typed, name, range, what);
  return typeof n === 'number' && !Number.isInteger(n) ? `${name} must be ${what}${within(range)}.` : n;
}

/** How much of the whole a part is: `4.9%`, and neither nothing nor all of it while it is a little off. A dash where there is no whole. */
export function shareText(part: number, whole: number): string {
  if (whole <= 0) return '—';
  const percent = (part / whole) * 100;
  if (part > 0 && percent < 0.1) return '<0.1%';
  if (part < whole && percent > 99.9) return '>99.9%';
  return `${percent.toFixed(1).replace(/\.0$/, '')}%`;
}

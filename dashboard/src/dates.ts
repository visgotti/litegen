// Dates and times, as a person types and reads them: this browser's local ones,
// where the API takes and gives instants. Kept free of React so it is
// unit-tested.

const instant = (local: string): string | undefined => {
  const at = new Date(local);
  return Number.isNaN(at.getTime()) ? undefined : at.toISOString();
};

// A filter's `From` and `To` are a day, or a day and a time: `2026-12-01`,
// `2026-12-01T09:05`. A day is all of it, as the tables beside the filters show
// times. Blank, or no date, is undefined.

/** The instant it begins. */
export const rangeStart = (when: string) => (when ? instant(when.includes('T') ? when : `${when}T00:00`) : undefined);

/** The last instant of it: of the day, or of the minute. */
export const rangeEnd = (when: string) => (when ? instant(when.includes('T') ? `${when}:59.999` : `${when}T23:59:59.999`) : undefined);

/** `2026-12-01T10:00`, as a `datetime-local` field holds it → that instant. */
export const localInstant = (dateTime: string) => (dateTime ? instant(dateTime) : undefined);

/** An instant as a `datetime-local` field holds it, to the minute. */
export function toLocalField(iso: string | null | undefined): string {
  if (!iso) return '';
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return '';
  const two = (n: number) => String(n).padStart(2, '0');
  return `${at.getFullYear()}-${two(at.getMonth() + 1)}-${two(at.getDate())}T${two(at.getHours())}:${two(at.getMinutes())}`;
}

/** How long something took, in the unit one reads it in: `420 ms`, `4.2 s`, `49 s`, `2 min 11 s`, `1 h 6 min`. */
export function tookText(ms: number): string {
  if (Math.round(ms) < 1000) return `${Math.round(ms)} ms`;
  const seconds = ms / 1000;
  if (Math.round(seconds * 10) < 100) return `${seconds.toFixed(1)} s`;
  const two = (whole: number, unit: string, part: string) => {
    const [big, small] = [Math.floor(whole / 60), whole % 60];
    return small === 0 ? `${big} ${unit}` : `${big} ${unit} ${small} ${part}`;
  };
  const whole = Math.round(seconds);
  if (whole < 60) return `${whole} s`;
  return whole < 3600 ? two(whole, 'min', 's') : two(Math.round(whole / 60), 'h', 'min');
}

const yearOf = (at: Date, now: Date) => (at.getFullYear() === now.getFullYear() ? undefined : 'numeric');

/** When something was, as a row of a list says it: `Dec 26, 9:05:03 AM`, with the year when it was another one. */
export function whenText(iso: string, now = new Date(), locale?: string): string {
  const at = new Date(iso);
  return at.toLocaleString(locale, { year: yearOf(at, now), month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit', second: '2-digit' });
}

/** An hour that is counted as a whole: `Dec 26, 9:00 AM`. */
export function hourText(iso: string, now = new Date(), locale?: string): string {
  const at = new Date(iso);
  return at.toLocaleString(locale, { year: yearOf(at, now), month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
}

/** The same by its day: `Dec 26`, `Dec 26, 2025`. */
export function dayText(iso: string, now = new Date(), locale?: string): string {
  const at = new Date(iso);
  return at.toLocaleDateString(locale, { year: yearOf(at, now), month: 'short', day: 'numeric' });
}

/** A day of the calendar, as the API has it (`2026-12-26`), said the same way: it has no time that a time zone could shift. */
export function calendarDay(day: string, now = new Date(), locale?: string): string {
  const at = new Date(`${day}T00:00Z`);
  return at.toLocaleDateString(locale, { year: at.getUTCFullYear() === now.getFullYear() ? undefined : 'numeric', month: 'short', day: 'numeric', timeZone: 'UTC' });
}

const DAY = 24 * 60;

/** A stretch of time by its largest unit: `12 min`, `5 h`, `3 days`. */
function stretch(minutes: number): string {
  if (minutes < 60) return `${minutes} min`;
  if (minutes < DAY) return `${Math.floor(minutes / 60)} h`;
  const days = Math.floor(minutes / DAY);
  return `${days} day${days === 1 ? '' : 's'}`;
}

/** How long ago it was, for what matters by how recent it is: `5 min ago`, `3 days ago`; its day after a month. */
export function agoText(iso: string, now = new Date(), locale?: string): string {
  const minutes = Math.floor((now.getTime() - new Date(iso).getTime()) / 60_000);
  if (minutes < 1) return 'just now';
  return minutes < 31 * DAY ? `${stretch(minutes)} ago` : dayText(iso, now, locale);
}

/** How long it is until then: `in 5 h`, `in 30 days`; `now` once it is over. */
export function inText(iso: string, now = new Date()): string {
  const minutes = Math.ceil((new Date(iso).getTime() - now.getTime()) / 60_000);
  return minutes < 1 ? 'now' : `in ${stretch(minutes)}`;
}

/** A length of time somebody set, in the largest unit that says it exactly: `90 s`, `10 min`, `1 h`, `7 days`. */
export function lengthText(seconds: number): string {
  if (seconds % 86_400 === 0) return stretch(seconds / 60);
  if (seconds % 3600 === 0) return `${seconds / 3600} h`;
  return seconds % 60 === 0 ? `${seconds / 60} min` : `${seconds} s`;
}

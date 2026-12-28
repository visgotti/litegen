import { agoText, dayText, inText, whenText } from '../dates';

const SAYS = { time: whenText, day: dayText, ago: agoText, in: inText };

/**
 * When something was or will be, short enough for a row: all of it, with the time zone, is in its title. `as` says
 * what matters about it: the moment, its day, how long ago it is, or how long until then.
 */
export default function When({ at, as = 'time' }: { at: string; as?: keyof typeof SAYS }) {
  return <time dateTime={at} className="nowrap" title={new Date(at).toLocaleString(undefined, { dateStyle: 'full', timeStyle: 'long' })}>{SAYS[as](at)}</time>;
}

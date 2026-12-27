import { agoText, whenText } from '../dates';

/** When something was, short enough for a row: all of it, with the time zone, is in its title. `ago` says how long ago that is. */
export default function When({ at, ago }: { at: string; ago?: boolean }) {
  return <time dateTime={at} className="nowrap" title={new Date(at).toLocaleString(undefined, { dateStyle: 'full', timeStyle: 'long' })}>{ago ? agoText(at) : whenText(at)}</time>;
}

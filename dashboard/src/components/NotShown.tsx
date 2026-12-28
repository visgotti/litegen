import { errorText, statusOf } from '../errors';

/** In the place of a picture or a clip that could not be had: that there is one, and why it isn't shown. `brief`: in a row, where a word has room. */
export default function NotShown({ why, brief, testid }: { why: unknown; brief?: boolean; testid?: string }) {
  const said = errorText(why);
  return <span className="muted small" title={brief ? said : undefined} data-testid={testid}>{!brief ? `Not shown: ${said}` : statusOf(why) === 403 ? 'private' : 'not to be had'}</span>;
}

// What the page tells a person whose files can't be converted. The converter's
// own messages are written for a program that calls it. Where the model itself
// is at fault they say what is wrong with it, and stand; where the file is of
// another kind altogether they say "pass `from`", which is no help here.
import type { FormatInfo } from '@litegen/3d-converter';
import type { ClientError } from './converter/client';

export function refusal(error: Pick<ClientError, 'code' | 'message'>, fileNames: string[], formats: FormatInfo[]): string {
  if (error.code !== 'format_unrecognized') return error.message;
  const [name] = fileNames;
  const what = fileNames.length === 1 && name ? `${name.split('/').pop()} isn't a format` : 'None of these files is in a format';
  const takes = formats.length > 0 ? ` It takes ${new Intl.ListFormat('en').format(formats.map((f) => f.format))}.` : '';
  return `${what} the converter reads.${takes} Export the model as glb from the program it was made with, then drop that here.`;
}

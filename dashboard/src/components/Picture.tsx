import { useFileSource } from '../file-src';
import NotShown from './NotShown';

/** A picture somebody made: from the answer that carried it, or from its file, which is fetched first where only a signed-in reader may have it. `small`: in a row. */
export default function Picture({ url, b64, mime, alt, testid, className, small }: {
  url?: string | null;
  b64?: string | null;
  /** What `b64` holds. */
  mime?: string | null;
  alt: string;
  testid?: string;
  className?: string;
  small?: boolean;
}) {
  const { src, refused, renew } = useFileSource(b64 ? undefined : url);
  if (refused) return <NotShown why={refused} brief={small} testid={testid} />;
  return <img className={className} data-testid={testid} src={b64 ? `data:${mime ?? 'image/png'};base64,${b64}` : src} alt={alt} onError={renew} />;
}

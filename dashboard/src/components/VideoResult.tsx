import { useState } from 'react';
import { useFileSource } from '../file-src';
import FileLink from './FileLink';
import NotShown from './NotShown';
import { videoResultIsImage } from './generation-output';

/**
 * A video result. Some are an image, an animated GIF, which only an `<img>`
 * plays. Its URL's extension or the type it is served with says so; a signed
 * link says neither, so what doesn't play as a video is tried as an image.
 * What is neither has really failed to load (an expired link, a 404): that is
 * said, with a link to the file, instead of left as a broken player. Keyed by
 * its file at the call site, so a new result starts over.
 */
export default function VideoResult({ url, testId, autoPlay }: { url: string; testId?: string; autoPlay?: boolean }) {
  const [tried, setTried] = useState<'nothing' | 'video' | 'both'>('nothing');
  // A private app's file route is fetched with the dashboard's credentials.
  const { src, mime, refused, renew } = useFileSource(url);
  // A link that no longer loads is tried again with a newer one, if there is one.
  const failed = (next: 'video' | 'both') => setTried(renew() ? 'nothing' : next);
  if (refused) return <NotShown why={refused} testid={testId ?? 'generation-output-video'} />;
  if (tried === 'both') {
    return (
      <div data-testid="generation-output-video-error" className="notice notice-bad">
        <strong>Video failed to load.</strong> <FileLink url={url} name="video.mp4">Download it instead</FileLink>
      </div>
    );
  }
  if (tried === 'video' || videoResultIsImage(url, mime)) {
    return <img className="media" data-testid={testId ?? 'generation-output-image'} src={src} alt="Generated output" onError={() => failed('both')} />;
  }
  return (
    <video className="media" data-testid={testId ?? 'generation-output-video'} controls src={src} autoPlay={autoPlay} loop={autoPlay} muted={autoPlay} playsInline
      onError={() => failed(mime ? 'both' : 'video')} />
  );
}

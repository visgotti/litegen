import { describe, expect, it } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { Thumbnails } from './inspector/parts';
import type { LinkToFile } from './link';
import Fallback from './viewer/Fallback';

// The links to a model's files, by default and as a caller draws them whose
// files a plain link can't open (the dashboard's private file route).

const Fetched = ({ href, fileName, testId, children }: LinkToFile) => <button data-testid={testId} data-from={href} data-as={fileName}>{children}</button>;
const thumb = { url: 'https://x/a/1', label: 'texture', alt: 'texture (PNG)', fileName: 'texture.png' };

describe('a thumbnail', () => {
  it('opens the full image in a new tab', () => {
    const html = renderToStaticMarkup(<Thumbnails items={[thumb]} testId="m" />);
    expect(html).toContain('<a href="https://x/a/1" target="_blank" rel="noopener noreferrer" data-testid="m-thumb-0">');
    expect(html, 'opened, not saved').not.toContain('download');
  });

  it('is the caller’s to fetch when the caller draws the link', () => {
    const html = renderToStaticMarkup(<Thumbnails items={[thumb]} testId="m" link={Fetched} />);
    expect(html).toContain('<button data-testid="m-thumb-0" data-from="https://x/a/1" data-as="texture.png">');
    expect(html).not.toContain('<a ');
  });
});

describe('the fallback of a model that can’t be shown', () => {
  const failed = { reason: 'parse' as const, message: 'not a mesh', href: 'https://x/a/0', fileName: 'model.glb', testId: 'v' };

  it('offers the file, saved under its name', () => {
    const html = renderToStaticMarkup(<Fallback {...failed} />);
    expect(html).toContain('<a href="https://x/a/0" download="model.glb" target="_blank" rel="noopener noreferrer" data-testid="v-fallback-link">Download model.glb</a>');
  });

  it('leaves it to the caller’s link, and offers none without a file', () => {
    expect(renderToStaticMarkup(<Fallback {...failed} link={Fetched} />)).toContain('<button data-testid="v-fallback-link" data-from="https://x/a/0" data-as="model.glb">Download model.glb</button>');
    expect(renderToStaticMarkup(<Fallback {...failed} href={null} />)).not.toContain('Download');
  });
});

// The links to a model's files. A caller whose files a plain link can't open
// (the dashboard's private file route wants credentials) passes a component
// of its own, which fetches the file first.
import type { ComponentType, ReactNode } from 'react';

export interface LinkToFile {
  href: string;
  /** What the file is saved as. */
  fileName: string;
  /** Opened in a tab, where that can be done, rather than saved. */
  opens?: boolean;
  testId?: string;
  children: ReactNode;
}

export type FileLinkComponent = ComponentType<LinkToFile>;

/** A plain link. In a new tab: a remote file is usually another origin's,
 *  where browsers ignore `download`, and must not navigate the page away. */
export function PlainLink({ href, fileName, opens, testId, children }: LinkToFile) {
  return (
    <a href={href} download={opens ? undefined : fileName} target="_blank" rel="noopener noreferrer" data-testid={testId}>
      {children}
    </a>
  );
}

import type { ReactNode } from 'react';
import { usePageName } from './page-name';

/** What every page begins with: its name, what one does with all of it (`children`), and a sentence on what it is. */
export default function PageHead({ about, testid, children }: {
  about?: ReactNode;
  /** The sentence's. */
  testid?: string;
  children?: ReactNode;
}) {
  return (
    <>
      <div className="page-head">
        <h2 className="page-title">{usePageName()}</h2>
        {children && <div className="row-actions">{children}</div>}
      </div>
      {about && <p className="page-about" data-testid={testid}>{about}</p>}
    </>
  );
}

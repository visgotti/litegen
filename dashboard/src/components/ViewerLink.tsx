import type { LinkToFile } from '@litegen/3d-viewer';
import FileLink from './FileLink';

/** The links the shared 3D viewer shows, which a private application's files need fetching for. */
export default function ViewerLink({ href, fileName, opens, testId, children }: LinkToFile) {
  return <FileLink url={href} name={fileName} opens={opens} testid={testId}>{children}</FileLink>;
}

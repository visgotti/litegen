import type { Model3dAsset } from '@litegen/sdk';
import FileLink from './FileLink';
import { packageDownloads, packageLabel } from './model3d-assets';

/** Download links for a 3D result's zip packages (`output_packages: true`),
 *  in request order. Renders nothing when there are none. */
export default function PackageDownloads({ assets, testId }: { assets: Model3dAsset[]; testId: string }) {
  const packages = packageDownloads(assets);
  if (packages.length === 0) return null;
  return (
    <ul className="package-downloads" data-testid={testId}>
      {packages.map(p => (
        <li key={p.format}>
          <FileLink url={p.url} name={`model.${p.format.toLowerCase()}.zip`} testid={`${testId}-${p.format.toLowerCase()}`}>{packageLabel(p)}</FileLink>
        </li>
      ))}
    </ul>
  );
}

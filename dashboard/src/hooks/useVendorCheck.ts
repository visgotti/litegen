import { useState } from 'react';
import type { StoredKeyCheck } from '@litegen/sdk';
import type { VendorCheck } from '../components/vendor-check';
import { useAction } from './useAction';

/** Shows a stored key to its vendor when asked to, by `check`, and keeps what the vendor says until it is asked again. */
export function useVendorCheck(check: () => Promise<StoredKeyCheck>) {
  const [said, setSaid] = useState<VendorCheck>();
  const { busy, error, run } = useAction();
  return {
    said,
    asking: busy,
    error,
    ask: () => run(async () => {
      setSaid(undefined);
      setSaid((await check()).vendor);
    }),
    /** It was about a key that is gone. */
    forget: () => setSaid(undefined),
  };
}

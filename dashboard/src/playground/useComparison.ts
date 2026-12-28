import { useState } from 'react';
import { useFanOut } from './useFanOut';
import { useUnifiedParams } from './useUnifiedParams';
import { useOwnUploads } from './useUploads';

/**
 * All that a comparison is: its models, its form with the files that are on their way, and what was made or is being
 * made. The page holds it, so that it goes on, and is as it was, once somebody comes back from Single mode.
 */
export function useComparison() {
  const [selected, setSelected] = useState<string[]>([]);
  return { selected, setSelected, form: useUnifiedParams(selected), made: useFanOut(), uploads: useOwnUploads() };
}

export type Comparison = ReturnType<typeof useComparison>;

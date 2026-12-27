import { useCallback } from 'react';
import { useTenant } from '../context/tenant';
import { holds } from './permissions';

/** Whether whoever is signed in is offered what takes `perm`, where they act now. The server enforces every permission. */
export function useCan(): (perm: string) => boolean {
  const { who } = useTenant();
  return useCallback(perm => holds(who, perm), [who]);
}

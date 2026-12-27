import { createContext, useContext } from 'react';
import type { Application, MeOrg, MeUser } from '@litegen/sdk';
import type { Who } from '../components/permissions';
import type { SignInConfig } from '../pages/auth-config';

export const ACTIVE_ORG_KEY = 'litegen_active_org';
export const ACTIVE_APP_KEY = 'litegen_active_app';

export interface TenantContextValue {
  /**
   * `checking` until the first answer; `unreachable` when there was none to be
   * had (`unreachableWhy`), which is not the same as signed `out`. `left` once
   * they signed out themselves: whoever comes next isn't sent to their page.
   */
  signIn: 'checking' | 'in' | 'out' | 'left' | 'unreachable';
  unreachableWhy: string;
  who: Who | null;
  /** The signed-in person; null for an API key. */
  user: MeUser | null;
  /** The organizations they belong to, with their role and what it may do in each. */
  orgs: MeOrg[];
  activeOrg: string | null;
  activeApp: string | null;
  /** The active organization's applications, and why they could not be read. */
  apps: Application[];
  appsError: string;
  /** From a switch until the new organization's applications are known: no page is shown meanwhile. */
  switching: boolean;
  /** How this gateway signs people in (`SIGN_IN_FALLBACK` until it says, and when it can't). */
  config: SignInConfig;
  /** Whether it was asked: it said, or it couldn't. */
  configAsked: boolean;
  /** Many organizations on one gateway; null until the gateway says. */
  hosted: boolean | null;
  switchOrg: (orgId: string) => Promise<void>;
  switchApp: (appId: string) => void;
  /** Read who is signed in, their organizations and applications again. */
  refresh: () => Promise<void>;
  /** An account just signed in on this browser: act as it. */
  signedIn: () => Promise<void>;
  /** Act as an API key, once the server has taken it; its refusal is thrown. */
  signInWithKey: (key: string) => Promise<void>;
  /** Forget everything of theirs and end the session. Resolves to why that failed, or ''. */
  signOut: () => Promise<string>;
}

export const TenantContext = createContext<TenantContextValue | null>(null);

export function useTenant(): TenantContextValue {
  const ctx = useContext(TenantContext);
  if (!ctx) throw new Error('useTenant must be used within a TenantProvider');
  return ctx;
}

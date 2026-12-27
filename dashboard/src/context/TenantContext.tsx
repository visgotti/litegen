import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import type { Application, AuthConfigResponse, MeOrg, MeUser } from '@litegen/sdk';
import type { Who } from '../components/permissions';
import { errorText, statusOf } from '../errors';
import { SIGN_IN_FALLBACK } from '../pages/auth-config';
import { notKept } from '../pages/sign-in-words';
import { dropPlaygroundHistory, dropUnownedHistory } from '../playground-history';
import { SIGN_IN_ENDED, clearApiKey, client, csrf, endSession, getApiKey, sessionClient, setApiKey, whoIsKey } from '../sdk-client';
import { ACTIVE_APP_KEY, ACTIVE_ORG_KEY, TenantContext, type TenantContextValue } from './tenant';

interface State {
  signIn: TenantContextValue['signIn'];
  unreachableWhy: string;
  /** The API key's identity; null for a person. */
  key: Who | null;
  user: MeUser | null;
  orgs: MeOrg[];
  activeOrg: string | null;
  activeApp: string | null;
  apps: Application[];
  appsError: string;
  switching: boolean;
}

const SIGNED_OUT: State = {
  signIn: 'out', unreachableWhy: '', key: null, user: null, orgs: [], activeOrg: null, activeApp: null, apps: [], appsError: '', switching: false,
};

function store(name: string, value: string | null) {
  if (value) localStorage.setItem(name, value);
  else localStorage.removeItem(name);
}

/** Act in `org` and `app` from the next request on, here and after a reload. */
function actIn(org: string | null, app: string | null) {
  store(ACTIVE_ORG_KEY, org);
  store(ACTIVE_APP_KEY, app);
  client.setActiveTenant(org ?? undefined, app ?? undefined);
}

/**
 * An organization's applications, and the one to act in: `wanted` while it is
 * one of them, else the first. Asked with no tenant named: the active
 * application may just have been deleted.
 */
async function appsOf(org: string, wanted: string | null): Promise<Pick<State, 'apps' | 'activeApp' | 'appsError'>> {
  try {
    const apps = await sessionClient.orgs.apps.list(org);
    return { apps, activeApp: (apps.find(a => a.id === wanted) ?? apps[0])?.id ?? null, appsError: '' };
  } catch (e) {
    return { apps: [], activeApp: null, appsError: errorText(e) };
  }
}

/**
 * Whom this browser is signed in as, and where they act: the key's holder, or
 * without one the session's. Throws the server's refusal.
 */
async function askWho(apiKey: string): Promise<State> {
  // A key acts where the server put it: it names no organization.
  if (apiKey) return { ...SIGNED_OUT, signIn: 'in', key: await whoIsKey(apiKey) };
  const me = await sessionClient.auth.me();
  const { orgs } = me;
  const isMine = (id: string | null) => id !== null && orgs.some(o => o.id === id);
  const activeOrg = [localStorage.getItem(ACTIVE_ORG_KEY), me.active_org].find(isMine) ?? orgs[0]?.id ?? null;
  const apps = activeOrg ? await appsOf(activeOrg, localStorage.getItem(ACTIVE_APP_KEY)) : {};
  return { ...SIGNED_OUT, signIn: 'in', user: me.user, orgs, activeOrg, ...apps };
}

export function TenantProvider({ children }: { children: ReactNode }) {
  const [state, setState] = useState<State>({ ...SIGNED_OUT, signIn: 'checking' });
  // Null when the gateway was asked and couldn't say.
  const [config, setConfig] = useState<AuthConfigResponse | null | undefined>();
  // The newest refresh, switch or sign-out. An older one still waiting for
  // its answer is dropped, so the header and the requests can't disagree.
  const newest = useRef(0);

  // Answers whether nobody is signed in after all.
  const ask = useCallback(async (): Promise<boolean> => {
    const mine = ++newest.current;
    for (;;) {
      const apiKey = getApiKey();
      const answer = await askWho(apiKey).then(state => ({ state }), (why: unknown) => ({ why }));
      if (mine !== newest.current) return false;
      // Another tab signed in, or out, meanwhile: ask about the sign-in there is now.
      if (getApiKey() !== apiKey) continue;
      if ('state' in answer) {
        actIn(answer.state.activeOrg, answer.state.activeApp);
        setState(answer.state);
      } else if (statusOf(answer.why) === 401) {
        clearApiKey();
        setState(SIGNED_OUT);
        return true;
      } else {
        // No answer, or a server in trouble, says nothing about the sign-in:
        // whoever was in stays in, and a first visit is told to try again. A
        // switch under way ends here, since its own answer is dropped for this one.
        const why = errorText(answer.why);
        setState(now => (now.signIn !== 'in' ? { ...SIGNED_OUT, signIn: 'unreachable', unreachableWhy: why }
          : now.switching ? { ...now, switching: false, appsError: why } : now));
      }
      return false;
    }
  }, []);
  const refresh = useCallback(async (): Promise<void> => { await ask(); }, [ask]);
  // Where it can't be read the pages go by what it said before, or fall back and say what they are refused.
  const readConfig = useCallback(async (): Promise<void> => {
    const says = await client.auth.config().catch(() => null);
    setConfig(before => says ?? before ?? null);
  }, []);

  useEffect(() => {
    dropUnownedHistory();
    void refresh();
    void readConfig();
    // One refused request doesn't settle it: it may have been sent before the
    // sign-in this browser has now. Ask who is signed in, once for all of them.
    let asking = false;
    const ended = async () => {
      if (asking) return;
      asking = true;
      csrf.forget();
      await refresh();
      asking = false;
    };
    window.addEventListener(SIGN_IN_ENDED, ended);
    return () => window.removeEventListener(SIGN_IN_ENDED, ended);
  }, [refresh, readConfig]);

  const switchOrg = useCallback(async (org: string): Promise<void> => {
    const mine = ++newest.current;
    actIn(org, null);
    setState(s => ({ ...s, activeOrg: org, activeApp: null, apps: [], appsError: '', switching: true }));
    const apps = await appsOf(org, null);
    if (mine !== newest.current) return;
    actIn(org, apps.activeApp);
    setState(s => ({ ...s, ...apps, switching: false }));
  }, []);

  const { activeOrg } = state;
  const switchApp = useCallback((app: string): void => {
    actIn(activeOrg, app);
    setState(s => ({ ...s, activeApp: app }));
  }, [activeOrg]);

  const signedIn = useCallback(async (): Promise<void> => {
    clearApiKey();
    csrf.forget();
    if (await ask()) throw new Error(notKept(window.location));
    // Theirs may be the first account, and then nobody signs up here any more.
    void readConfig();
  }, [ask, readConfig]);

  const signInWithKey = useCallback(async (key: string): Promise<void> => {
    await whoIsKey(key);
    // One sign-in at a time: a session left behind would come back at sign-out.
    if (state.user) await endSession().catch(() => { /* signing out tries again */ });
    setApiKey(key);
    await refresh();
  }, [refresh, state.user]);

  const signOut = useCallback(async (): Promise<string> => {
    // First, so that what follows goes out on the session, not on the key.
    clearApiKey();
    dropPlaygroundHistory();
    try {
      await endSession();
    } catch (e) {
      return errorText(e);
    }
    newest.current += 1;
    actIn(null, null);
    setState({ ...SIGNED_OUT, signIn: 'left' });
    return '';
  }, []);

  // Once more when their pages are gone: a run may have ended while the server was being told.
  const left = state.signIn === 'left';
  useEffect(() => { if (left) dropPlaygroundHistory(); }, [left]);

  const value = useMemo<TenantContextValue>(() => {
    const { key, ...rest } = state;
    const org = state.orgs.find(o => o.id === state.activeOrg) ?? null;
    return {
      ...rest,
      who: state.signIn === 'in' ? key ?? { kind: 'person', org } : null,
      config: config ?? SIGN_IN_FALLBACK,
      configAsked: config !== undefined,
      hosted: config ? config.mode === 'hosted' : null,
      switchOrg,
      switchApp,
      refresh,
      signedIn,
      signInWithKey,
      signOut,
    };
  }, [state, config, switchOrg, switchApp, refresh, signedIn, signInWithKey, signOut]);

  return <TenantContext.Provider value={value}>{children}</TenantContext.Provider>;
}

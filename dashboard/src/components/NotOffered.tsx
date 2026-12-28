import type { ReactNode } from 'react';
import { Link } from 'react-router-dom';
import { useTenant } from '../context/tenant';
import PageHead from './PageHead';
import type { PageNeeds } from './permissions';

type Missing = 'org' | 'account' | 'perm' | 'mode' | 'page';

const TESTID: Record<Missing, string> = { perm: 'forbidden-403', org: 'needs-org', account: 'needs-account', mode: 'no-such-page', page: 'no-such-page' };

/** In place of a page this sign-in can't use, reached by its address: what is missing, and what to do. */
export default function NotOffered({ missing, perm, why }: { missing: Missing; perm?: PageNeeds['perm']; why?: ReactNode }) {
  const { who } = useTenant();
  // What a role lacks says nothing to somebody who came with a key: a key has scopes.
  const ofAKey = who?.kind === 'key' && !who.operator && (
    <>This page takes more than your API key may do: its scopes are <code>{who.scopes.join(', ') || 'none'}</code>. Sign in with your account, or with another key.</>
  );
  const says: Record<Missing, ReactNode> = {
    perm: ofAKey || (why ?? <>You need <code>{[perm].flat()[0]}</code> to open this page. Ask an owner or admin of your organization.</>),
    org: <>This page shows one organization, and the gateway’s master key acts in none. Sign out, and sign in with an account to open one.</>,
    account: <>This page is a person’s, and an API key has no account. Sign out, and sign in with an account to open it.</>,
    mode: <>A hosted gateway has no such page: each organization’s people are under Members.</>,
    page: <>Nothing is at this address. <Link to="/">Back to the start</Link></>,
  };
  return (
    <>
      <PageHead />
      <p className="notice" data-testid={TESTID[missing]}>{says[missing]}</p>
    </>
  );
}

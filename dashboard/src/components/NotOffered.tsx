import type { ReactNode } from 'react';
import { Link } from 'react-router-dom';
import { useTenant } from '../context/tenant';
import type { PageNeeds } from './permissions';

/** In place of a page this sign-in can't use, reached by its address: what is missing, and what to do. */
export default function NotOffered({ missing, perm, why }: { missing: 'org' | 'account' | 'perm' | 'mode' | 'page'; perm?: PageNeeds['perm']; why?: ReactNode }) {
  const { who } = useTenant();
  if (missing === 'perm') {
    // What a role lacks says nothing to somebody who came with a key: a key has scopes.
    const ofAKey = who?.kind === 'key' && !who.operator && (
      <>This page takes more than your API key may do: its scopes are <code>{who.scopes.join(', ') || 'none'}</code>. Sign in with your account, or with another key.</>
    );
    return (
      <div className="alert alert-error" data-testid="forbidden-403">
        {ofAKey || (why ?? <>You need <code>{[perm].flat()[0]}</code> to open this page. Ask an owner or admin of your organization.</>)}
      </div>
    );
  }
  if (missing === 'org') {
    return (
      <div className="card" data-testid="needs-org">
        <h2 className="page-title">This page shows an organization</h2>
        <p className="mg-hint">The gateway&apos;s admin key acts in no organization. Sign out and sign in with an account to open one.</p>
      </div>
    );
  }
  if (missing === 'account') {
    return (
      <div className="card" data-testid="needs-account">
        <h2 className="page-title">This page is for people</h2>
        <p className="mg-hint">An API key has no account and names no organization. Sign out and sign in with an account to open it.</p>
      </div>
    );
  }
  return (
    <div className="card" data-testid="no-such-page">
      <h2 className="page-title">There is no page here</h2>
      <p className="mg-hint"><Link to="/">Back to the start</Link></p>
    </div>
  );
}

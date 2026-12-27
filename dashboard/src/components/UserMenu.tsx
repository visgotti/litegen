import { useEffect, useRef, useState } from 'react';
import { Link } from 'react-router-dom';
import { useTenant } from '../context/tenant';
import ErrorBanner from './ErrorBanner';
import OrgSwitcher, { ActsIn } from './OrgSwitcher';
import RoleBadge from './RoleBadge';
import { keepsAccount } from './permissions';

/** Who is signed in, where they act, and the way out. */
export default function UserMenu() {
  const { who, user, hosted, signOut } = useTenant();
  const [open, setOpen] = useState(false);
  const [leaving, setLeaving] = useState(false);
  const [error, setError] = useState('');
  const menu = useRef<HTMLDivElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!open) return;
    const outside = (e: MouseEvent) => { if (!menu.current?.contains(e.target as Node)) setOpen(false); };
    const escape = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      setOpen(false);
      toggle.current?.focus();
    };
    document.addEventListener('mousedown', outside);
    document.addEventListener('keydown', escape);
    return () => {
      document.removeEventListener('mousedown', outside);
      document.removeEventListener('keydown', escape);
    };
  }, [open]);

  const leave = async () => {
    setOpen(false);
    setLeaving(true);
    setError('');
    const why = await signOut();
    setLeaving(false);
    if (why) setError(`You are still signed in on this browser. ${why}`);
  };

  return (
    <header className="user-bar">
      <div className="user-bar-row">
        {who?.kind === 'person' && user && (
          <>
            {/* Closed when the keyboard goes on past it. */}
            <div className="user-menu" ref={menu} onBlur={e => { if (!e.currentTarget.contains(e.relatedTarget)) setOpen(false); }}>
              <button ref={toggle} type="button" className="user-menu-toggle" data-testid="user-menu-toggle" aria-expanded={open}
                disabled={leaving} onClick={() => setOpen(o => !o)}>
                <span data-testid="user-menu-email">{user.email}</span>
                {/* The role held where they act: the account's own grants nothing by itself. */}
                {who.org && <span data-testid="user-menu-role"><RoleBadge role={who.org.role} /></span>}
                <svg width="12" height="12" viewBox="0 0 12 12" fill="currentColor" aria-hidden="true"><path d="M6 8L1 3h10z" /></svg>
              </button>
              {open && (
                // A press of the mouse here leaves the focus where it is: in Safari it would take it away, and close this before the click.
                <div className="user-menu-items" onMouseDown={e => e.preventDefault()}>
                  {keepsAccount(who, hosted) && <Link to="/account" data-testid="user-menu-account" onClick={() => setOpen(false)}>Account</Link>}
                  <button type="button" className="leave" data-testid="user-menu-signout" onClick={() => void leave()}>Sign out</button>
                </div>
              )}
            </div>
            <OrgSwitcher />
          </>
        )}
        {who?.kind === 'key' && (
          <>
            <span className="key-chip" data-testid="auth-status">
              Signed in with {who.name === null ? "the gateway's admin key" : `the ${who.operator ? 'admin' : 'API'} key “${who.name}”`}
            </span>
            {who.org?.name && <span className="switchers"><ActsIn what="Organization" name={who.org.name} />{who.app?.name && <ActsIn what="Application" name={who.app.name} />}</span>}
            <button type="button" className="btn btn-secondary btn-small" data-testid="key-signout" disabled={leaving} onClick={() => void leave()}>Sign out</button>
          </>
        )}
      </div>
      <ErrorBanner error={error} testid="signout-error" />
    </header>
  );
}

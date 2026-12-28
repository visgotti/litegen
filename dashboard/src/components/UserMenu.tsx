import { useEffect, useRef, useState } from 'react';
import { Link } from 'react-router-dom';
import { ChevronDown, CircleUserRound } from 'lucide-react';
import { useTenant } from '../context/tenant';
import ErrorBanner from './ErrorBanner';
import OrgSwitcher, { HeadFact } from './OrgSwitcher';
import RoleBadge from './RoleBadge';
import { keepsAccount } from './permissions';

/** The head of every page: where one acts at its beginning, and at its end who is signed in, and the way out. */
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
        <div className="head-facts">
          {who?.kind === 'person' && <OrgSwitcher />}
          {who?.kind === 'key' && who.org?.name && <HeadFact what="Organization" name={who.org.name} />}
          {who?.kind === 'key' && who.app?.name && <HeadFact what="Application" name={who.app.name} />}
          {/* Whoever runs a hosted gateway acts in none of its organizations. */}
          {who?.kind === 'key' && !who.org && <HeadFact what="Gateway" name={window.location.host} />}
        </div>
        {who?.kind === 'person' && user && (
          // Closed when the keyboard goes on past it.
          <div className="user-menu" ref={menu} onBlur={e => { if (!e.currentTarget.contains(e.relatedTarget)) setOpen(false); }}>
            <button ref={toggle} type="button" className="btn user-menu-toggle" data-testid="user-menu-toggle" aria-expanded={open} aria-label={`${user.email}: your account`}
              disabled={leaving} onClick={() => setOpen(o => !o)}>
              <CircleUserRound size={18} className="on-phone" aria-hidden="true" />
              <span className="not-on-phone" data-testid="user-menu-email">{user.email}</span>
              {/* The role held where they act: the account's own grants nothing by itself. */}
              {who.org && <span className="not-on-phone" data-testid="user-menu-role"><RoleBadge role={who.org.role} /></span>}
              <ChevronDown size={14} aria-hidden="true" />
            </button>
            {open && (
              // A press of the mouse here leaves the focus where it is: in Safari it would take it away, and close this before the click.
              <div className="user-menu-items" onMouseDown={e => e.preventDefault()}>
                <p className="on-phone">{user.email}</p>
                {keepsAccount(who, hosted) && <Link to="/account" data-testid="user-menu-account" onClick={() => setOpen(false)}>Account</Link>}
                <button type="button" className="leave" data-testid="user-menu-signout" onClick={() => void leave()}>Sign out</button>
              </div>
            )}
          </div>
        )}
        {who?.kind === 'key' && (
          <div className="user-menu">
            <HeadFact what="Signed in with" name={who.name === null ? "the gateway’s master key" : `the ${who.operator ? 'admin' : 'API'} key “${who.name}”`} testid="auth-status" />
            <button type="button" className="btn" data-testid="key-signout" disabled={leaving} onClick={() => void leave()}>Sign out</button>
          </div>
        )}
      </div>
      <ErrorBanner error={error} testid="signout-error" />
    </header>
  );
}

import { useRef, useState } from 'react';
import { NavLink } from 'react-router-dom';
import { Menu, X, type LucideIcon } from 'lucide-react';

export interface MenuEntry {
  path: string;
  label: string;
  icon?: LucideIcon;
  testid?: string;
}

/** The menu: beside the page on a wide screen, behind a button above it on a narrow one. */
export default function Sidebar({ pages }: { pages: MenuEntry[] }) {
  const [open, setOpen] = useState(false);
  const toggle = useRef<HTMLButtonElement>(null);
  const Icon = open ? X : Menu;

  return (
    <nav className={open ? 'sidebar open' : 'sidebar'} aria-label="Pages"
      onKeyDown={e => { if (open && e.key === 'Escape') { setOpen(false); toggle.current?.focus(); } }}>
      <div className="sidebar-inner">
        <div className="sidebar-header">
          <h1><img className="brand-mark" src="/litegen-logo.png" alt="" /> LiteGen</h1>
          <span className="subtitle">Proxy Dashboard</span>
          {pages.length > 0 && (
            <button ref={toggle} type="button" className="btn btn-secondary menu-toggle" data-testid="menu-toggle" aria-expanded={open} aria-controls="pages"
              onClick={() => setOpen(o => !o)}>
              <Icon size={18} aria-hidden="true" /> Menu
            </button>
          )}
        </div>
        {pages.length > 0 && (
          <ul className="nav-list" id="pages">
            {pages.map(({ path, icon: PageIcon, label, testid }) => (
              <li key={path}>
                <NavLink to={path} end={path === '/'} data-testid={testid} className={({ isActive }) => (isActive ? 'active' : '')} onClick={() => setOpen(false)}>
                  {PageIcon && <PageIcon size={18} aria-hidden="true" />}
                  <span>{label}</span>
                </NavLink>
              </li>
            ))}
          </ul>
        )}
      </div>
    </nav>
  );
}

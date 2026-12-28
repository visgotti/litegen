import { Fragment, useRef, useState } from 'react';
import { NavLink } from 'react-router-dom';
import { Menu, X, type LucideIcon } from 'lucide-react';

export interface MenuEntry {
  path: string;
  label: string;
  icon?: LucideIcon;
  /** The head it stands under; the first of all stands under none. */
  under?: string;
  testid?: string;
}

/** The menu: beside the page on a wide screen, behind a button above it on a narrow one. */
export default function Sidebar({ pages }: { pages: MenuEntry[] }) {
  const [open, setOpen] = useState(false);
  const toggle = useRef<HTMLButtonElement>(null);
  const Icon = open ? X : Menu;
  // Only what is offered has a head.
  const heads = [...new Set(pages.map(p => p.under))];

  return (
    <nav className={open ? 'sidebar open' : 'sidebar'} aria-label="Pages"
      onKeyDown={e => { if (open && e.key === 'Escape') { setOpen(false); toggle.current?.focus(); } }}>
      <div className="sidebar-inner">
        <div className="sidebar-header">
          <h1><img className="brand-mark" src="/litegen-logo.png" alt="" /> LiteGen</h1>
          {pages.length > 0 && (
            <button ref={toggle} type="button" className="btn menu-toggle" data-testid="menu-toggle" aria-expanded={open} aria-controls="pages"
              onClick={() => setOpen(o => !o)}>
              <Icon size={18} aria-hidden="true" /> Menu
            </button>
          )}
        </div>
        {pages.length > 0 && (
          <div className="nav-list" id="pages">
            {heads.map(head => (
              <Fragment key={head ?? ''}>
                {head && <p id={`pages-${head}`} className="nav-head">{head}</p>}
                <ul aria-labelledby={head && `pages-${head}`}>
                  {pages.filter(p => p.under === head).map(({ path, icon: PageIcon, label, testid }) => (
                    <li key={path}>
                      <NavLink to={path} end={path === '/'} data-testid={testid} className={({ isActive }) => (isActive ? 'active' : '')} onClick={() => setOpen(false)}>
                        {PageIcon && <PageIcon size={16} aria-hidden="true" />}
                        {label}
                      </NavLink>
                    </li>
                  ))}
                </ul>
              </Fragment>
            ))}
          </div>
        )}
      </div>
    </nav>
  );
}

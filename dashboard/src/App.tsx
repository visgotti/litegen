import { Suspense, type ReactNode } from 'react';
import { BrowserRouter, Navigate, Outlet, Route, Routes, matchPath, useLocation } from 'react-router-dom';
import {
  Activity, BarChart3, Building2, Film, HeartPulse, Key, Layers, PieChart, Plug, PlugZap, ShieldAlert, SlidersHorizontal, Sparkles,
  UserCog, UserRound, Users as UsersIcon, Wallet, type LucideIcon,
} from 'lucide-react';
import NoOrganization from './pages/NoOrganization';
import ConfirmProvider from './components/ConfirmProvider';
import ErrorBanner from './components/ErrorBanner';
import NotOffered from './components/NotOffered';
import PageBoundary from './components/PageBoundary';
import RequireAuth from './components/RequireAuth';
import Sidebar, { type MenuEntry } from './components/Sidebar';
import ToastContainer from './components/Toast';
import UserMenu from './components/UserMenu';
import When from './components/When';
import { PageName } from './components/page-name';
import { keepsAccount, missingFor, startOf, type PageNeeds } from './components/permissions';
import { TenantProvider } from './context/TenantContext';
import { useTenant } from './context/tenant';
import { usePageStart } from './hooks/usePageStart';
import { useTitle } from './hooks/useTitle';
import { lazyPage } from './lazy-page';
import './App.css';

// Each page's code comes when somebody first opens it: a sign-in needs none of the charts.
const Overview = lazyPage(() => import('./pages/Overview'));
const Logs = lazyPage(() => import('./pages/Logs'));
const Models = lazyPage(() => import('./pages/Models'));
const Health = lazyPage(() => import('./pages/Health'));
const Keys = lazyPage(() => import('./pages/Keys'));
const Playground = lazyPage(() => import('./pages/Playground'));
const Generations = lazyPage(() => import('./pages/Generations'));
const Audit = lazyPage(() => import('./pages/Audit'));
const Login = lazyPage(() => import('./pages/Login'));
const Signup = lazyPage(() => import('./pages/Signup'));
const AcceptInvite = lazyPage(() => import('./pages/AcceptInvite'));
const ForgotPassword = lazyPage(() => import('./pages/ForgotPassword'));
const ResetPassword = lazyPage(() => import('./pages/ResetPassword'));
const OAuthConsent = lazyPage(() => import('./pages/OAuthConsent'));
const Connect = lazyPage(() => import('./pages/Connect'));
const Account = lazyPage(() => import('./pages/Account'));
const Users = lazyPage(() => import('./pages/Users'));
const Organization = lazyPage(() => import('./pages/Organization'));
const Providers = lazyPage(() => import('./pages/Providers'));
const Members = lazyPage(() => import('./pages/Members'));
const Budgets = lazyPage(() => import('./pages/Budgets'));
const Spend = lazyPage(() => import('./pages/Spend'));
const EndUsers = lazyPage(() => import('./pages/EndUsers'));
const Gateway = lazyPage(() => import('./pages/Gateway'));

interface Page extends PageNeeds {
  path: string;
  element: ReactNode;
  /** What it is called: in the menu, at its head, and in the browser's tab. */
  label: string;
  /** Beside its entry in the menu; a page without one has none there, and is reached another way. */
  icon?: LucideIcon;
  /** The head its entry stands under: what one comes for. */
  under?: 'Create' | 'Monitor' | 'Manage' | 'Operate';
  testid?: string;
  /** What to say to someone it is not for, when "you need this permission" says too little. */
  why?: ReactNode;
}

/** Every page, in the menu's order, with what it needs of whoever opens it. */
const PAGES: Page[] = [
  { path: '/', label: 'Overview', icon: BarChart3, element: <Overview />, needs: 'org', perm: 'org:read' },
  {
    path: '/playground', label: 'Playground', under: 'Create', icon: Sparkles, element: <Playground />, needs: 'org', perm: 'generation:create',
    why: 'Your role reads generations: making one, or asking what one would cost, takes a member’s role. The ones you may read are under Generations.',
  },
  { path: '/generations', label: 'Generations', under: 'Create', icon: Film, element: <Generations />, needs: 'org', perm: ['generation:read:own', 'generation:read:any'] },
  {
    path: '/models', label: 'Models', under: 'Create', icon: Layers, element: <Models />, models: true,
    why: 'Which models there are takes an API key with the generate or read scope, or an account.',
  },
  { path: '/connect', label: 'Connect', under: 'Create', icon: PlugZap, testid: 'nav-connect', element: <Connect />, needs: 'org' },
  // Logs and Spend need no organization: whoever runs a hosted gateway acts in none, and sees what every one of them uses.
  { path: '/logs', label: 'Logs', under: 'Monitor', icon: Activity, element: <Logs />, perm: 'org:read' },
  { path: '/spend', label: 'Spend', under: 'Monitor', icon: PieChart, testid: 'nav-spend', element: <Spend />, perm: 'org:read' },
  // Not `/health`: that address is the API's own, where litegen serves both.
  { path: '/status', label: 'Health', under: 'Monitor', icon: HeartPulse, element: <Health /> },
  { path: '/audit', label: 'Audit', under: 'Monitor', icon: ShieldAlert, element: <Audit />, perm: 'audit:read' },
  { path: '/keys', label: 'API keys', under: 'Manage', icon: Key, element: <Keys />, needs: 'org', perm: ['key:read:own', 'key:read:any'] },
  { path: '/providers', label: 'Providers', under: 'Manage', icon: Plug, testid: 'nav-providers', element: <Providers />, needs: 'account', perm: 'provider_cred:write' },
  { path: '/budgets', label: 'Budgets', under: 'Manage', icon: Wallet, testid: 'nav-budgets', element: <Budgets />, needs: 'org', perm: 'org:read' },
  { path: '/end-users', label: 'End users', under: 'Manage', icon: UserRound, testid: 'nav-end-users', element: <EndUsers />, needs: 'org', perm: 'org:read' },
  { path: '/members', label: 'Members', under: 'Manage', icon: UsersIcon, testid: 'nav-members', element: <Members />, needs: 'account' },
  { path: '/organization', label: 'Organization', under: 'Manage', icon: Building2, testid: 'nav-organization', element: <Organization />, needs: 'account' },
  { path: '/gateway', label: 'Gateway', under: 'Operate', icon: SlidersHorizontal, testid: 'nav-gateway', element: <Gateway />, perm: 'system:config' },
  // The deployment's own accounts. A hosted gateway has none of its own: each
  // organization's people are under Members.
  {
    path: '/users', label: 'Users', under: 'Operate', icon: UserCog, element: <Users />, perm: 'user:read:any', mode: 'single_tenant',
    why: 'The accounts of this gateway are managed by its Owner and Admins, signed in with their own account and acting in the gateway’s own organization, or with the master key.',
  },
  { path: '/account', label: 'Account', element: <Account />, needs: 'account' },
];

/** What stands in the page's place until its code is there, and if it never comes. */
function Loaded({ children }: { children: ReactNode }) {
  // Another address is another page: one that failed doesn't stand in its way.
  const { pathname } = useLocation();
  // The page before stays until the next one's code is there: only the first of all shows that it loads.
  return (
    <Suspense fallback={<div className="loading">Loading…</div>}>
      <PageBoundary key={pathname}>{children}</PageBoundary>
    </Suspense>
  );
}

/** What stands around every page: a way past the menu for the keyboard, the menu, and the page's head. `title` is what the page is called. */
function Frame({ pages, title, children }: { pages: MenuEntry[]; title: string; children: ReactNode }) {
  const main = usePageStart<HTMLElement>();
  const { who } = useTenant();
  const suspended = who?.kind === 'person' ? who.org?.suspended : null;
  useTitle(title);
  return (
    <div className="app">
      <a className="skip-link" href="#page" onClick={e => { e.preventDefault(); main.current?.focus(); }}>Skip to the page</a>
      <Sidebar pages={pages} />
      <div className="content">
        <UserMenu />
        <main ref={main} id="page" tabIndex={-1} aria-label={title || undefined}>
          {suspended && (
            <p className="notice notice-bad" data-testid="org-suspended">
              This organization is suspended since <When at={suspended.at} />{suspended.reason ? `: ${suspended.reason.replace(/[.\s]+$/, '')}` : ''}. What
              it has can be read, and nothing made or changed until whoever runs this gateway lets it go on.
            </p>
          )}
          <PageName value={title}>{children}</PageName>
        </main>
      </div>
    </div>
  );
}

/** The signed-in application: the page, of those offered to whoever is signed in. */
function AppShell() {
  const { who, hosted, activeOrg, activeApp, appsError, switching, refresh } = useTenant();
  const { pathname } = useLocation();

  // Someone in no organization (removed from their only one, or it was
  // deleted) can act nowhere: the page says what they can still do.
  if (who?.kind === 'person' && !who.org) {
    return (
      <Frame pages={[]} title={matchPath('/account', pathname) ? 'Account' : 'You are in no organization'}>
        <Loaded>
          <Routes>
            {keepsAccount(who, hosted) && <Route path="/account" element={<Account />} />}
            <Route path="*" element={<NoOrganization />} />
          </Routes>
        </Loaded>
      </Frame>
    );
  }

  const offered = PAGES.filter(p => missingFor(p, who, hosted) === null);
  return (
    <Frame pages={offered.filter(p => p.icon)} title={PAGES.find(p => matchPath(p.path, pathname))?.label ?? 'No such page'}>
      <ErrorBanner error={appsError && `This organization’s applications could not be read. ${appsError}`} testid="apps-load-error" onRetry={() => void refresh()} />
      {switching ? <div className="loading">Loading…</div> : (
        // One mount per organization and application: a switch starts every
        // page afresh, so nothing on it can belong to the one left behind.
        <Loaded key={`${activeOrg}:${activeApp}`}>
          <Routes>
            {PAGES.map(page => {
              const missing = missingFor(page, who, hosted);
              const element = missing === null ? page.element
                // Whoever has no Overview starts elsewhere.
                : page.path === '/' ? <Navigate to={startOf(offered.map(p => p.path))} replace />
                  : <NotOffered missing={missing} perm={page.perm} why={page.why} />;
              return <Route key={page.path} path={page.path} element={element} />;
            })}
            <Route path="/health" element={<Navigate to="/status" replace />} />
            <Route path="*" element={<NotOffered missing="page" />} />
          </Routes>
        </Loaded>
      )}
    </Frame>
  );
}

function App() {
  return (
    <BrowserRouter>
      <TenantProvider>
        <ToastContainer />
        <Routes>
          <Route element={<Loaded><Outlet /></Loaded>}>
            {/* The pages of someone not signed in yet: no menu around them. */}
            <Route path="/login" element={<Login />} />
            <Route path="/signup" element={<Signup />} />
            <Route path="/invite/:token" element={<AcceptInvite />} />
            <Route path="/forgot-password" element={<ForgotPassword />} />
            <Route path="/reset-password/:token" element={<ResetPassword />} />
            {/* An MCP client's OAuth sign-in: a session is needed, the menu is not. */}
            <Route path="/oauth/consent" element={<RequireAuth><OAuthConsent /></RequireAuth>} />
          </Route>
          <Route path="*" element={<RequireAuth><ConfirmProvider><AppShell /></ConfirmProvider></RequireAuth>} />
        </Routes>
      </TenantProvider>
    </BrowserRouter>
  );
}

export default App;

import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { DirectionProvider } from '@base-ui/react/direction-provider';
import { Toaster } from 'sonner';
import { get, onAuthError, post, type User } from './api';
import { I18nProvider, useI18n } from './i18n';
import { Avatar, DropMenu, Icon } from './ui';
import { ChangePassword, Login } from './pages/Login';
import { Dashboard } from './pages/Dashboard';
import { Users } from './pages/Users';
import { Groups } from './pages/Groups';
import { Models } from './pages/Models';
import { Connections } from './pages/Connections';
import { AdminKeys } from './pages/Keys';
import { Requests, Audit } from './pages/Logs';
import { Settings } from './pages/Settings';
import { MyUsage, MyKeys, Connect } from './pages/Me';

/** The page id from the URL hash, so reloads and links land on the same page. */
function useRoute(): string {
  const read = () => window.location.hash.replace(/^#\/?/, '').split('?')[0] || '';
  const [route, setRoute] = useState(read);
  useEffect(() => {
    const on = () => setRoute(read());
    window.addEventListener('hashchange', on);
    return () => window.removeEventListener('hashchange', on);
  }, []);
  return route;
}

export function useTheme(): [string, () => void] {
  const [theme, setTheme] = useState(() => localStorage.getItem('aip.theme') || 'dark');
  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    localStorage.setItem('aip.theme', theme);
  }, [theme]);
  return [theme, () => setTheme(theme === 'dark' ? 'light' : 'dark')];
}

export function LangThemeButtons() {
  const { lang, setLang, t } = useI18n();
  const [theme, toggle] = useTheme();
  return (
    <>
      <button className="btn ghost sm" onClick={() => setLang(lang === 'en' ? 'he' : 'en')} title={t('Language')}>
        <Icon name="globe" size={15} /> {lang === 'en' ? 'עברית' : 'English'}
      </button>
      <button className="btn ghost icon sm" onClick={toggle} title={t('Theme')} aria-label={t('Theme')}>
        <Icon name={theme === 'dark' ? 'sun' : 'moon'} size={15} />
      </button>
    </>
  );
}

type Page = { id: string; label: string; icon: string; admin?: boolean; render: () => ReactNode };

function Shell({ user, onSignOut }: { user: User; onSignOut: () => void }) {
  const { t } = useI18n();
  const route = useRoute();
  const [pwOpen, setPwOpen] = useState(false);
  const isAdmin = user.role === 'admin';

  const admin: Page[] = [
    { id: 'dashboard', label: t('Dashboard'), icon: 'dashboard', admin: true, render: () => <Dashboard /> },
    { id: 'users', label: t('Users'), icon: 'users', admin: true, render: () => <Users me={user} /> },
    { id: 'groups', label: t('Groups'), icon: 'groups', admin: true, render: () => <Groups /> },
    { id: 'models', label: t('Models'), icon: 'models', admin: true, render: () => <Models /> },
    { id: 'connections', label: t('Connections'), icon: 'connections', admin: true, render: () => <Connections /> },
    { id: 'keys', label: t('API keys'), icon: 'keys', admin: true, render: () => <AdminKeys /> },
    { id: 'requests', label: t('Requests'), icon: 'requests', admin: true, render: () => <Requests /> },
    { id: 'audit', label: t('Audit log'), icon: 'audit', admin: true, render: () => <Audit /> },
    { id: 'settings', label: t('Settings'), icon: 'settings', admin: true, render: () => <Settings /> },
  ];
  const mine: Page[] = [
    { id: 'me', label: t('My usage'), icon: 'usage', render: () => <MyUsage /> },
    { id: 'me/keys', label: t('My keys'), icon: 'keys', render: () => <MyKeys /> },
    { id: 'connect', label: t('How to connect'), icon: 'plug', render: () => <Connect /> },
  ];
  const all = isAdmin ? [...admin, ...mine] : mine;
  const page = all.find((p) => p.id === route) ?? all[0];

  useEffect(() => {
    document.title = `${page.label} · ${t('AI Portal')}`;
  }, [page, t]);

  const nav = (p: Page) => (
    <a key={p.id} href={`#/${p.id}`} className={`nav-item${p.id === page.id ? ' active' : ''}`} aria-current={p.id === page.id ? 'page' : undefined}>
      <Icon name={p.icon} /> {p.label}
    </a>
  );

  return (
    <div className="shell">
      <aside className="side">
        <div className="brand"><span className="brand-mark">AI</span>{t('AI Portal')}</div>
        {isAdmin && <div className="nav-label">{t('Administration')}</div>}
        {isAdmin && admin.map(nav)}
        <div className="nav-label">{t('My account')}</div>
        {mine.map(nav)}
        <div className="side-foot">
          <div className="row" style={{ padding: '0 6px' }}><LangThemeButtons /></div>
          <DropMenu
            triggerClass="nav-item"
            label={user.username}
            trigger={
              <span className="who">
                <Avatar name={user.display_name || user.username} />
                <span style={{ minWidth: 0 }}>
                  <div className="name">{user.display_name || user.username}</div>
                  <div className="sub">{user.username}</div>
                </span>
              </span>
            }
            items={[
              ...(user.source === 'local' ? [{ label: t('Change password'), onClick: () => setPwOpen(true) }] : []),
              { label: t('Sign out'), onClick: onSignOut },
            ]}
          />
        </div>
      </aside>
      <main className="main">
        <PageKey id={page.id}>{page.render()}</PageKey>
      </main>
      {pwOpen && <ChangePassword modal onDone={() => setPwOpen(false)} onCancel={() => setPwOpen(false)} />}
    </div>
  );
}

function PageKey({ id, children }: { id: string; children: ReactNode }) {
  return <div key={id} style={{ display: 'contents' }}>{children}</div>;
}

/** Page header: title, optional count, and actions on the end side. */
export function TopBar({ title, count, children }: { title: string; count?: number; children?: ReactNode }) {
  return (
    <div className="topbar">
      <h1>{title}{count !== undefined && <span className="count">{count}</span>}</h1>
      <div className="spacer" />
      {children}
    </div>
  );
}

function Root() {
  const { lang } = useI18n();
  const [user, setUser] = useState<User | null | undefined>(undefined);
  useTheme();

  const load = useCallback(() => {
    get<User>('/auth/session').then(setUser).catch(() => setUser(null));
  }, []);
  useEffect(load, [load]);
  useEffect(
    () =>
      onAuthError((e) => {
        if (e.status === 401) setUser(null);
        else setUser((u) => (u ? { ...u, must_change_password: true } : u));
      }),
    [],
  );

  const signOut = async () => {
    await post('/auth/logout').catch(() => {});
    setUser(null);
  };

  let body: ReactNode;
  if (user === undefined) body = null;
  else if (user === null) body = <Login onSignedIn={setUser} />;
  else if (user.must_change_password) body = <ChangePassword onDone={(u) => setUser(u)} onCancel={signOut} />;
  else body = <Shell user={user} onSignOut={signOut} />;

  return (
    <DirectionProvider direction={lang === 'he' ? 'rtl' : 'ltr'}>
      {body}
      <Toaster position={lang === 'he' ? 'bottom-left' : 'bottom-right'} theme={(document.documentElement.dataset.theme as 'dark' | 'light') ?? 'dark'} dir={lang === 'he' ? 'rtl' : 'ltr'} richColors closeButton />
    </DirectionProvider>
  );
}

export default function App() {
  return (
    <I18nProvider>
      <Root />
    </I18nProvider>
  );
}

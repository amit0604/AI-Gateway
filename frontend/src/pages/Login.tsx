import { useEffect, useState } from 'react';
import { get, post, type User } from '../api';
import { useI18n } from '../i18n';
import { Field, Modal } from '../ui';
import { LangThemeButtons } from '../App';

interface AuthConfig {
  ldap: { enabled: boolean; label: string };
  oidc: { enabled: boolean; label: string };
}

export function Login({ onSignedIn }: { onSignedIn: (u: User) => void }) {
  const { t } = useI18n();
  const [cfg, setCfg] = useState<AuthConfig | null>(null);
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [error, setError] = useState(() => new URLSearchParams(window.location.search).get('sso_error') ?? '');
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    get<AuthConfig>('/auth/config').then(setCfg).catch(() => {});
    if (window.location.search) window.history.replaceState(null, '', window.location.pathname + window.location.hash);
  }, []);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError('');
    try {
      onSignedIn(await post<User>('/auth/login', { username, password }));
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="login-wrap">
      <div className="corner"><LangThemeButtons /></div>
      <div className="login">
        <div className="brand"><span className="brand-mark">AI</span>{t('AI Portal')}</div>
        <div className="card stack">
          {cfg?.oidc.enabled && (
            <>
              <a className="btn primary" style={{ height: 40 }} href="/api/auth/oidc/login">
                {t('Sign in with {name}', { name: cfg.oidc.label })}
              </a>
              <div className="divider">{t('or')}</div>
            </>
          )}
          <form className="stack" onSubmit={submit}>
            <Field label={t('Username')}>
              <input className="input" autoComplete="username" autoFocus value={username} onChange={(e) => setUsername(e.target.value)} />
            </Field>
            <Field label={t('Password')}>
              <input className="input" type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} />
            </Field>
            {error && <div className="error-text" role="alert">{error}</div>}
            <button className={`btn ${cfg?.oidc.enabled ? '' : 'primary'}`} style={{ height: 40 }} disabled={busy || !username || !password}>
              {t('Sign in')}
            </button>
            {cfg?.ldap.enabled && (
              <div className="hint" style={{ textAlign: 'center' }}>{t('Local accounts and {name}', { name: cfg.ldap.label })}</div>
            )}
          </form>
        </div>
      </div>
    </div>
  );
}

/** Full page at first login (forced), or a dialog from the user menu. */
export function ChangePassword({ onDone, onCancel, modal }: { onDone: (u: User) => void; onCancel: () => void; modal?: boolean }) {
  const { t } = useI18n();
  const [current, setCurrent] = useState('');
  const [next, setNext] = useState('');
  const [again, setAgain] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);

  const submit = async (e?: React.FormEvent) => {
    e?.preventDefault();
    if (next !== again) return setError(t('The passwords do not match'));
    setBusy(true);
    setError('');
    try {
      const u = await post<User>('/auth/password', { current, new: next });
      onDone(u);
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const fields = (
    <form className="stack" onSubmit={submit}>
      <Field label={t('Current password')}>
        <input className="input" type="password" autoComplete="current-password" autoFocus value={current} onChange={(e) => setCurrent(e.target.value)} />
      </Field>
      <Field label={t('New password')} hint={t('At least 10 characters, with three of: lowercase, uppercase, digits, symbols.')}>
        <input className="input" type="password" autoComplete="new-password" value={next} onChange={(e) => setNext(e.target.value)} />
      </Field>
      <Field label={t('Repeat new password')}>
        <input className="input" type="password" autoComplete="new-password" value={again} onChange={(e) => setAgain(e.target.value)} />
      </Field>
      {error && <div className="error-text" role="alert">{error}</div>}
      <div className="row" style={{ justifyContent: 'flex-end' }}>
        <button type="button" className="btn" onClick={onCancel}>{modal ? t('Cancel') : t('Sign out')}</button>
        <button className="btn primary" disabled={busy || !current || !next || !again}>{t('Change password')}</button>
      </div>
    </form>
  );

  if (modal) {
    return (
      <Modal open onClose={onCancel} title={t('Change password')}>
        {fields}
      </Modal>
    );
  }
  return (
    <div className="login-wrap">
      <div className="corner"><LangThemeButtons /></div>
      <div className="login">
        <div className="brand"><span className="brand-mark">AI</span>{t('AI Portal')}</div>
        <div className="card stack">
          <div>
            <h2 style={{ margin: '0 0 4px', fontSize: 17 }}>{t('Choose a new password')}</h2>
            <div className="muted">{t('The default password must be changed before you continue.')}</div>
          </div>
          {fields}
        </div>
      </div>
    </div>
  );
}

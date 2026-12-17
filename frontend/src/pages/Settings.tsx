import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { get, post, put, type Policy } from '../api';
import { useI18n } from '../i18n';
import { TopBar } from '../App';
import { CopyButton, Field, ToggleField } from '../ui';
import { PolicyFields, emptyPolicy } from './shared';

interface General {
  portal_url: string;
  session_days: number;
  retention_days: number;
  webui_attribution: boolean;
  queue_timeout_secs: number;
}

interface Ldap {
  enabled: boolean;
  label: string;
  host: string;
  port: number;
  use_tls: boolean;
  app_dn: string;
  app_password: string;
  has_app_password?: boolean;
  search_base: string;
  attr_username: string;
  attr_mail: string;
  attr_display_name: string;
  search_filter: string;
  admin_group: string;
  group_prefix: string;
}

interface Oidc {
  enabled: boolean;
  label: string;
  issuer_url: string;
  client_id: string;
  client_secret: string;
  has_client_secret?: boolean;
  scopes: string;
  username_claim: string;
  admin_role: string;
  group_prefix: string;
  tls_insecure: boolean;
}

interface All {
  general: General;
  ldap: Ldap;
  oidc: Oidc;
  oidc_redirect_uri: string;
  timezone: string;
}

type Tab = 'general' | 'ldap' | 'oidc' | 'quota';

export function Settings() {
  const { t } = useI18n();
  const [tab, setTab] = useState<Tab>('general');
  const [all, setAll] = useState<All | null>(null);
  const load = () => get<All>('/admin/settings').then(setAll);
  useEffect(() => { load(); }, []);

  const tabs: [Tab, string][] = [
    ['general', t('General')],
    ['ldap', 'LDAP / Active Directory'],
    ['oidc', 'SSO (Keycloak)'],
    ['quota', t('Default quota')],
  ];
  return (
    <>
      <TopBar title={t('Settings')} />
      <div className="content" style={{ maxWidth: 900 }}>
        <div className="tabs" role="tablist">
          {tabs.map(([id, label]) => (
            <button key={id} role="tab" aria-selected={tab === id} onClick={() => setTab(id)}>{label}</button>
          ))}
        </div>
        {all && tab === 'general' && <GeneralTab value={all.general} onSaved={load} />}
        {all && tab === 'ldap' && <LdapTab value={all.ldap} onSaved={load} />}
        {all && tab === 'oidc' && <OidcTab value={all.oidc} redirect={all.oidc_redirect_uri} portalSet={!!all.general.portal_url} onSaved={load} />}
        {tab === 'quota' && <QuotaTab />}
      </div>
    </>
  );
}

function useSave(path: string, onSaved: () => void) {
  const { t } = useI18n();
  return async (body: unknown) => {
    try {
      await put(path, body);
      toast.success(t('Saved'));
      onSaved();
    } catch (e) {
      toast.error((e as Error).message);
    }
  };
}

function GeneralTab({ value, onSaved }: { value: General; onSaved: () => void }) {
  const { t } = useI18n();
  const [f, setF] = useState(value);
  const save = useSave('/admin/settings/general', onSaved);
  return (
    <div className="card stack">
      <div className="form-grid">
        <Field label={t('Portal address')} hint={t('The address users open, e.g. https://ai.example.local. Used for SSO and the connection instructions.')} full>
          <input className="input ltr" value={f.portal_url} placeholder="https://ai.example.local" onChange={(e) => setF({ ...f, portal_url: e.target.value })} />
        </Field>
        <Field label={t('Session length (days)')}>
          <input className="input ltr" type="number" min={1} max={90} value={f.session_days} onChange={(e) => setF({ ...f, session_days: Number(e.target.value) })} />
        </Field>
        <Field label={t('Keep request log (days)')} hint={t('0 = forever')}>
          <input className="input ltr" type="number" min={0} value={f.retention_days} onChange={(e) => setF({ ...f, retention_days: Number(e.target.value) })} />
        </Field>
        <Field label={t('Queue wait (seconds)')} hint={t('Extra requests wait in a queue.')}>
          <input className="input ltr" type="number" min={5} max={600} value={f.queue_timeout_secs} onChange={(e) => setF({ ...f, queue_timeout_secs: Number(e.target.value) })} />
        </Field>
        <ToggleField
          label={t('Count Open WebUI usage per user')}
          hint={t('Uses the X-OpenWebUI-User-Email header on requests made with a service key.')}
          checked={f.webui_attribution}
          onChange={(v) => setF({ ...f, webui_attribution: v })}
        />
      </div>
      <div className="row" style={{ justifyContent: 'flex-end' }}><button className="btn primary" onClick={() => save(f)}>{t('Save')}</button></div>
    </div>
  );
}

function LdapTab({ value, onSaved }: { value: Ldap; onSaved: () => void }) {
  const { t } = useI18n();
  const [f, setF] = useState(value);
  const [test, setTest] = useState<{ ok: boolean; text: string } | null>(null);
  const save = useSave('/admin/settings/ldap', onSaved);
  const set = (k: keyof Ldap) => (e: React.ChangeEvent<HTMLInputElement>) => setF({ ...f, [k]: e.target.value });
  const runTest = async () => {
    setTest(null);
    type R = { ok: boolean; entries?: number; error?: string };
    const r = await post<R>('/admin/settings/ldap/test', f).catch((e): R => ({ ok: false, error: e.message }));
    setTest(r.ok ? { ok: true, text: t('Connected: {n} entries under the search base', { n: r.entries ?? 0 }) } : { ok: false, text: r.error ?? '' });
  };
  return (
    <div className="card stack">
      <ToggleField label={t('Enable LDAP sign-in')} checked={f.enabled} onChange={(v) => setF({ ...f, enabled: v })} />
      <div className="form-grid">
        <Field label={t('Label')}><input className="input" value={f.label} onChange={set('label')} /></Field>
        <div />
        <Field label={t('Host')}><input className="input ltr" value={f.host} placeholder="dc01.example.local" onChange={set('host')} /></Field>
        <Field label={t('Port')}><input className="input ltr" type="number" value={f.port} onChange={(e) => setF({ ...f, port: Number(e.target.value) })} /></Field>
        <Field label={t('Application DN')} full><input className="input ltr" value={f.app_dn} placeholder="CN=svc_ai,OU=Service Accounts,DC=example,DC=local" onChange={set('app_dn')} /></Field>
        <Field label={t('Application DN password')} hint={value.has_app_password ? t('Leave empty to keep the stored key') : undefined} full>
          <input className="input ltr" type="password" autoComplete="off" value={f.app_password} onChange={set('app_password')} />
        </Field>
        <Field label={t('Search base')} full><input className="input ltr" value={f.search_base} placeholder="OU=Users,DC=example,DC=local" onChange={set('search_base')} /></Field>
        <Field label={t('Username attribute')}><input className="input ltr" value={f.attr_username} onChange={set('attr_username')} /></Field>
        <Field label={t('Mail attribute')}><input className="input ltr" value={f.attr_mail} onChange={set('attr_mail')} /></Field>
        <Field label={t('Display name attribute')}><input className="input ltr" value={f.attr_display_name} onChange={set('attr_display_name')} /></Field>
        <Field label={t('Extra search filter')}><input className="input ltr" value={f.search_filter} placeholder="(objectClass=user)  or  (|(sAMAccountName={username})(mail={username}))" onChange={set('search_filter')} /></Field>
        <Field label={t('Admin group (CN)')} hint={t('Members become portal admins.')}><input className="input ltr" value={f.admin_group} onChange={set('admin_group')} /></Field>
        <Field label={t('Sync only groups starting with')} hint={t('Empty = all groups')}><input className="input ltr" value={f.group_prefix} placeholder="AI_" onChange={set('group_prefix')} /></Field>
        <ToggleField label={t('Use LDAPS (TLS)')} checked={f.use_tls} onChange={(v) => setF({ ...f, use_tls: v, port: v && f.port === 389 ? 636 : !v && f.port === 636 ? 389 : f.port })} />
      </div>
      {test && <div className={test.ok ? 'ok-text' : 'error-text'}>{test.text}</div>}
      <div className="row" style={{ justifyContent: 'flex-end' }}>
        <button className="btn" onClick={runTest}>{t('Test connection')}</button>
        <button className="btn primary" onClick={() => save(f)}>{t('Save')}</button>
      </div>
    </div>
  );
}

function OidcTab({ value, redirect, portalSet, onSaved }: { value: Oidc; redirect: string; portalSet: boolean; onSaved: () => void }) {
  const { t } = useI18n();
  const [f, setF] = useState(value);
  const [test, setTest] = useState<{ ok: boolean; text: string } | null>(null);
  const save = useSave('/admin/settings/oidc', onSaved);
  const set = (k: keyof Oidc) => (e: React.ChangeEvent<HTMLInputElement>) => setF({ ...f, [k]: e.target.value });
  const runTest = async () => {
    setTest(null);
    type R = { ok: boolean; discovery?: { issuer: string }; error?: string };
    const r = await post<R>('/admin/settings/oidc/test', f).catch((e): R => ({ ok: false, error: e.message }));
    setTest(r.ok ? { ok: true, text: t('Found issuer {iss}', { iss: r.discovery?.issuer ?? '' }) } : { ok: false, text: r.error ?? '' });
  };
  return (
    <div className="card stack">
      <ToggleField label={t('Enable SSO')} checked={f.enabled} onChange={(v) => setF({ ...f, enabled: v })} />
      <div className="field">
        <label>{t('Redirect URI to register in Keycloak')}</label>
        {portalSet ? (
          <div className="secret"><code className="ltr" style={{ flex: 1 }}>{redirect}</code><CopyButton text={redirect} /></div>
        ) : (
          <div className="error-text">{t('Set the portal address in Settings to see full URLs.')}</div>
        )}
      </div>
      <div className="form-grid">
        <Field label={t('Label')}><input className="input" value={f.label} onChange={set('label')} /></Field>
        <div />
        <Field label={t('Issuer URL')} full><input className="input ltr" value={f.issuer_url} placeholder="https://keycloak.example.local/realms/myrealm" onChange={set('issuer_url')} /></Field>
        <Field label={t('Client ID')}><input className="input ltr" value={f.client_id} onChange={set('client_id')} /></Field>
        <Field label={t('Client secret')} hint={value.has_client_secret ? t('Leave empty to keep the stored key') : undefined}>
          <input className="input ltr" type="password" autoComplete="off" value={f.client_secret} onChange={set('client_secret')} />
        </Field>
        <Field label={t('Scopes')}><input className="input ltr" value={f.scopes} onChange={set('scopes')} /></Field>
        <Field label={t('Username claim')}><input className="input ltr" value={f.username_claim} onChange={set('username_claim')} /></Field>
        <Field label={t('Admin role or group')} hint={t('Members become portal admins.')}><input className="input ltr" value={f.admin_role} onChange={set('admin_role')} /></Field>
        <Field label={t('Sync only groups starting with')} hint={t('Empty = all groups')}><input className="input ltr" value={f.group_prefix} onChange={set('group_prefix')} /></Field>
        <ToggleField label={t('Skip TLS certificate check')} hint={t('Only until the organization CA is trusted.')} checked={f.tls_insecure} onChange={(v) => setF({ ...f, tls_insecure: v })} />
      </div>
      {test && <div className={test.ok ? 'ok-text' : 'error-text'}>{test.text}</div>}
      <div className="row" style={{ justifyContent: 'flex-end' }}>
        <button className="btn" onClick={runTest}>{t('Test connection')}</button>
        <button className="btn primary" onClick={() => save(f)}>{t('Save')}</button>
      </div>
    </div>
  );
}

function QuotaTab() {
  const { t } = useI18n();
  const [p, setP] = useState<Policy>(emptyPolicy);
  useEffect(() => { get<Policy>('/admin/quota/default').then(setP); }, []);
  const save = useSave('/admin/quota/default', () => {});
  return (
    <div className="card stack">
      <div className="hint">{t('Applies to users with no group or personal quota.')}</div>
      <PolicyFields value={p} onChange={setP} />
      <div className="row" style={{ justifyContent: 'flex-end' }}><button className="btn primary" onClick={() => save(p)}>{t('Save')}</button></div>
    </div>
  );
}

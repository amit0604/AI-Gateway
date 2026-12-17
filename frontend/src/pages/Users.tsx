import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { del, patch, post, put, type KeyView, type Policy, type Quota, type RequestRow, type User } from '../api';
import { useI18n } from '../i18n';
import { useLoad } from '../hooks';
import { TopBar } from '../App';
import { ago, compact, date, dateTime } from '../format';
import { Avatar, Confirm, Empty, Field, Icon, Modal, RoleBadge, Toggle } from '../ui';
import { PolicyFields, QuotaBars, RequestTable, UsageChart, emptyPolicy } from './shared';

interface UserRow {
  id: string;
  username: string;
  display_name: string;
  email: string | null;
  role: 'admin' | 'user';
  source: string;
  active: boolean;
  created_at: string;
  last_login_at: string | null;
  last_active_at: string | null;
  groups: string[];
  requests_30d: number;
  tokens_30d: number;
  active_keys: number;
}

interface Detail {
  user: UserRow;
  groups: { id: string; name: string; source: string }[];
  keys: KeyView[];
  quota_override: Policy | null;
  quota: Quota;
  usage: { daily: { day: string; model: string; requests: number; tokens: number }[]; recent: RequestRow[] };
}

export function Users({ me }: { me: User }) {
  const { t, lang } = useI18n();
  const [q, setQ] = useState('');
  const [debounced, setDebounced] = useState('');
  const [openId, setOpenId] = useState<string | null>(() => new URLSearchParams(window.location.hash.split('?')[1]).get('u'));
  const [adding, setAdding] = useState(false);
  useEffect(() => {
    const id = setTimeout(() => setDebounced(q), 250);
    return () => clearTimeout(id);
  }, [q]);
  const { data, reload } = useLoad<UserRow[]>(`/admin/users${debounced ? `?q=${encodeURIComponent(debounced)}` : ''}`);

  const isOnline = (u: UserRow) => u.last_active_at && Date.now() - new Date(u.last_active_at).getTime() < 5 * 60000;

  return (
    <>
      <TopBar title={t('Users')} count={data?.length}>
        <div className="search" style={{ width: 260 }}>
          <Icon name="search" size={16} />
          <input className="input" placeholder={t('Search')} value={q} onChange={(e) => setQ(e.target.value)} />
        </div>
        <button className="btn" onClick={() => setAdding(true)}><Icon name="plus" size={15} /> {t('Add local user')}</button>
      </TopBar>
      <div className="content">
        <div className="card">
          <div className="table-wrap">
            <table className="t">
              <thead>
                <tr>
                  <th>{t('Role')}</th>
                  <th>{t('Name')}</th>
                  <th>{t('Email')}</th>
                  <th>{t('Groups')}</th>
                  <th className="num">{t('Tokens (30d)')}</th>
                  <th>{t('Last active')}</th>
                  <th>{t('Created')}</th>
                </tr>
              </thead>
              <tbody>
                {data?.map((u) => (
                  <tr key={u.id} className="click" onClick={() => setOpenId(u.id)} style={{ opacity: u.active ? 1 : 0.5 }}>
                    <td><RoleBadge role={u.role} /></td>
                    <td>
                      <div className="who">
                        <Avatar name={u.display_name || u.username} />
                        <span className="name">{u.display_name || u.username}</span>
                        {isOnline(u) && <span className="dot on" title="online" />}
                        {!u.active && <span className="badge bad">{t('Disabled')}</span>}
                      </div>
                    </td>
                    <td className="muted ltr" style={{ textAlign: 'start' }}>{u.email ?? u.username}</td>
                    <td className="faint" style={{ maxWidth: 220, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{u.groups.join(', ') || '—'}</td>
                    <td className="num">{compact(u.tokens_30d, lang)}</td>
                    <td className="muted">{ago(u.last_active_at, lang, t('Never'))}</td>
                    <td className="muted">{date(u.created_at, lang)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
            {data?.length === 0 && <Empty>—</Empty>}
          </div>
        </div>
      </div>
      {openId && <UserDialog id={openId} me={me} onClose={() => { setOpenId(null); history.replaceState(null, '', '#/users'); reload(); }} />}
      {adding && <AddUser onClose={() => { setAdding(false); reload(); }} />}
    </>
  );
}

function AddUser({ onClose }: { onClose: () => void }) {
  const { t } = useI18n();
  const [f, setF] = useState({ username: '', display_name: '', email: '', role: 'user', password: '' });
  const [err, setErr] = useState('');
  const save = async () => {
    try {
      await post('/admin/users', f);
      toast.success(t('Saved'));
      onClose();
    } catch (e) {
      setErr((e as Error).message);
    }
  };
  return (
    <Modal
      open
      onClose={onClose}
      title={t('Add local user')}
      description={t('The user must change it at next sign-in.')}
      footer={<><button className="btn" onClick={onClose}>{t('Cancel')}</button><button className="btn primary" onClick={save}>{t('Create')}</button></>}
    >
      <div className="form-grid">
        <Field label={t('Username')}><input className="input ltr" value={f.username} onChange={(e) => setF({ ...f, username: e.target.value })} /></Field>
        <Field label={t('Name')}><input className="input" value={f.display_name} onChange={(e) => setF({ ...f, display_name: e.target.value })} /></Field>
        <Field label={t('Email')}><input className="input ltr" value={f.email} onChange={(e) => setF({ ...f, email: e.target.value })} /></Field>
        <Field label={t('Role')}>
          <select className="select" value={f.role} onChange={(e) => setF({ ...f, role: e.target.value })}>
            <option value="user">{t('user')}</option>
            <option value="admin">{t('admin')}</option>
          </select>
        </Field>
        <Field label={t('Temporary password')} hint={t('At least 10 characters, with three of: lowercase, uppercase, digits, symbols.')} full>
          <input className="input" type="password" autoComplete="new-password" value={f.password} onChange={(e) => setF({ ...f, password: e.target.value })} />
        </Field>
      </div>
      {err && <div className="error-text" style={{ marginTop: 12 }}>{err}</div>}
    </Modal>
  );
}

function UserDialog({ id, me, onClose }: { id: string; me: User; onClose: () => void }) {
  const { t, lang } = useI18n();
  const { data, reload } = useLoad<Detail>(`/admin/users/${id}`);
  const groups = useLoad<{ id: string; name: string; source: string }[]>('/admin/groups');
  const [quota, setQuota] = useState<Policy | null>(null);
  const [pw, setPw] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  useEffect(() => {
    if (data) setQuota(data.quota_override);
  }, [data]);

  if (!data) return null;
  const u = data.user;
  const self = u.id === me.id;
  const localGroups = (groups.data ?? []).filter((g) => g.source === 'local');
  const memberOf = new Set(data.groups.map((g) => g.id));
  const dirGroups = data.groups.filter((g) => g.source !== 'local');

  const act = async (fn: () => Promise<unknown>) => {
    try {
      await fn();
      toast.success(t('Saved'));
      reload();
    } catch (e) {
      toast.error((e as Error).message);
    }
  };

  return (
    <Modal
      open
      wide
      onClose={onClose}
      title={
        <span className="who">
          <Avatar name={u.display_name || u.username} />
          <span>{u.display_name || u.username} <span className="faint" style={{ fontWeight: 400, fontSize: 13 }}>{u.username}</span></span>
        </span>
      }
      footer={<button className="btn" onClick={onClose}>{t('Close')}</button>}
    >
      <div className="grid cols-2" style={{ gap: 16 }}>
        <div className="stack">
          <div className="card stack" style={{ background: 'var(--surface-2)' }}>
            <div className="row wrap" style={{ gap: 6 }}>
              <RoleBadge role={u.role} />
              <span className="badge">{t(u.source)}</span>
              {u.email && <span className="faint ltr">{u.email}</span>}
            </div>
            <div className="grid cols-2" style={{ gap: 6, fontSize: 13 }}>
              <span className="muted">{t('Created')}</span><span>{date(u.created_at, lang)}</span>
              <span className="muted">{t('Last login')}</span><span>{dateTime(u.last_login_at, lang)}</span>
              <span className="muted">{t('Last active')}</span><span>{ago(u.last_active_at, lang, t('Never'))}</span>
            </div>
            <div className="row between">
              <span>{t('Account active')}</span>
              <Toggle checked={u.active} disabled={self} onChange={(v) => act(() => patch(`/admin/users/${id}`, { active: v }))} />
            </div>
            <div className="row between">
              <span>{t('Make admin')}</span>
              <Toggle checked={u.role === 'admin'} disabled={self} onChange={(v) => act(() => patch(`/admin/users/${id}`, { role: v ? 'admin' : 'user' }))} />
            </div>
            <div className="row wrap">
              {u.source === 'local' && <button className="btn sm" onClick={() => setPw('')}><Icon name="lock" size={14} /> {t('Reset password')}</button>}
              {!self && <button className="btn sm danger" onClick={() => setConfirmDelete(true)}><Icon name="trash" size={14} /> {t('Delete user')}</button>}
            </div>
          </div>

          <div className="card stack" style={{ background: 'var(--surface-2)' }}>
            <h3 style={{ margin: 0, fontSize: 14 }}>{t('Effective quota')}</h3>
            <QuotaBars quota={data.quota} />
            <h3 style={{ margin: '8px 0 0', fontSize: 14 }}>{t('Quota override')}</h3>
            <PolicyFields value={quota ?? emptyPolicy} onChange={setQuota} />
            <div className="row">
              <button className="btn sm primary" onClick={() => act(() => put(`/admin/users/${id}/quota`, quota ?? emptyPolicy))}>{t('Save')}</button>
              {data.quota_override && <button className="btn sm" onClick={() => act(() => del(`/admin/users/${id}/quota`))}>{t('Remove override')}</button>}
            </div>
          </div>
        </div>

        <div className="stack">
          <div className="card" style={{ background: 'var(--surface-2)' }}>
            <div className="card-head"><h3>{t('Tokens')} · 30d</h3></div>
            <UsageChart daily={data.usage.daily} days={30} />
          </div>
          <div className="card stack" style={{ background: 'var(--surface-2)' }}>
            <h3 style={{ margin: 0, fontSize: 14 }}>{t('Groups')}</h3>
            {dirGroups.length > 0 && (
              <div>
                <div className="hint">{t('Directory groups')} · {t('Synced at sign-in')}</div>
                <div className="row wrap" style={{ gap: 6, marginTop: 6 }}>{dirGroups.map((g) => <span key={g.id} className="badge">{g.name}</span>)}</div>
              </div>
            )}
            <div className="hint">{t('Local groups')}</div>
            {localGroups.length === 0 ? <span className="faint">—</span> : (
              <div className="row wrap" style={{ gap: 6 }}>
                {localGroups.map((g) => (
                  <label key={g.id} className="row" style={{ gap: 6, cursor: 'pointer' }}>
                    <input
                      type="checkbox"
                      checked={memberOf.has(g.id)}
                      onChange={(e) => {
                        const ids = localGroups.filter((x) => (x.id === g.id ? e.target.checked : memberOf.has(x.id))).map((x) => x.id);
                        act(() => put(`/admin/users/${id}/groups`, { group_ids: ids }));
                      }}
                    />
                    {g.name}
                  </label>
                ))}
              </div>
            )}
          </div>
          <div className="card stack" style={{ background: 'var(--surface-2)' }}>
            <h3 style={{ margin: 0, fontSize: 14 }}>{t('API keys')}</h3>
            {data.keys.length === 0 ? <span className="faint">{t('None')}</span> : data.keys.map((k) => (
              <div key={k.id} className="row between" style={{ opacity: k.revoked_at ? 0.5 : 1 }}>
                <span>
                  <strong>{k.name}</strong> <code className="faint">{k.prefix}…</code> {k.kind === 'service' && <span className="badge">{t('service')}</span>}
                  <div className="hint">{t('Last used')}: {ago(k.last_used_at, lang, t('Never'))}</div>
                </span>
                {k.revoked_at ? <span className="badge">{t('Revoked')}</span> : (
                  <button className="btn sm danger" onClick={() => act(() => del(`/admin/keys/${k.id}`))}>{t('Revoke')}</button>
                )}
              </div>
            ))}
          </div>
        </div>
      </div>
      <div className="card" style={{ marginTop: 16, background: 'var(--surface-2)' }}>
        <div className="card-head"><h3>{t('Recent requests')}</h3></div>
        <RequestTable rows={data.usage.recent} />
      </div>

      {pw !== null && (
        <Modal
          open
          onClose={() => setPw(null)}
          title={t('Reset password')}
          description={t('The user must change it at next sign-in.')}
          footer={
            <>
              <button className="btn" onClick={() => setPw(null)}>{t('Cancel')}</button>
              <button className="btn primary" onClick={() => act(() => post(`/admin/users/${id}/password`, { password: pw })).then(() => setPw(null))}>{t('Save')}</button>
            </>
          }
        >
          <Field label={t('Temporary password')} hint={t('At least 10 characters, with three of: lowercase, uppercase, digits, symbols.')}>
            <input className="input" type="password" autoComplete="new-password" value={pw} onChange={(e) => setPw(e.target.value)} />
          </Field>
        </Modal>
      )}
      <Confirm
        open={confirmDelete}
        title={`${t('Delete user')}: ${u.username}`}
        body={t('Usage, keys and quota of this user are deleted. The request log keeps the rows without a name.')}
        action={t('Delete')}
        onClose={() => setConfirmDelete(false)}
        onConfirm={async () => {
          await del(`/admin/users/${id}`);
          toast.success(t('Deleted'));
          onClose();
        }}
      />
    </Modal>
  );
}

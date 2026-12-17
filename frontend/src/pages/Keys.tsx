import { useState } from 'react';
import { toast } from 'sonner';
import { del, post } from '../api';
import { useI18n } from '../i18n';
import { useLoad } from '../hooks';
import { TopBar } from '../App';
import { ago, date } from '../format';
import { CopyButton, Empty, Field, Icon, LimitInput, Modal } from '../ui';

interface AdminKey {
  id: string;
  name: string;
  prefix: string;
  kind: 'personal' | 'service';
  user_id: string;
  username: string;
  display_name: string;
  created_at: string;
  last_used_at: string | null;
  expires_at: string | null;
  revoked_at: string | null;
  requests_30d: number;
}

export function keyState(k: { revoked_at: string | null; expires_at: string | null }) {
  if (k.revoked_at) return 'Revoked';
  if (k.expires_at && new Date(k.expires_at) < new Date()) return 'Expired';
  return 'Active';
}

/** Shows a new secret once. */
export function SecretDialog({ secret, onClose }: { secret: string; onClose: () => void }) {
  const { t } = useI18n();
  return (
    <Modal open onClose={onClose} title={t('Copy your key now')} description={t('It is shown only once. Store it like a password.')}
      footer={<button className="btn primary" onClick={onClose}>{t('Close')}</button>}>
      <div className="secret"><code className="ltr" style={{ flex: 1 }}>{secret}</code><CopyButton text={secret} /></div>
    </Modal>
  );
}

export function NewKeyDialog(props: { admin?: boolean; onClose: (secret?: string) => void }) {
  const { t } = useI18n();
  const users = useLoad<{ id: string; username: string; display_name: string }[]>(props.admin ? '/admin/users' : null);
  const [name, setName] = useState('');
  const [kind, setKind] = useState<'personal' | 'service'>(props.admin ? 'service' : 'personal');
  const [owner, setOwner] = useState('');
  const [days, setDays] = useState<number | null>(null);
  const create = async () => {
    try {
      const body = { name, kind, expires_days: days, user_id: owner || undefined };
      const r = await post<{ secret: string }>(props.admin ? '/admin/keys' : '/me/keys', body);
      props.onClose(r.secret);
    } catch (e) {
      toast.error((e as Error).message);
    }
  };
  return (
    <Modal open onClose={() => props.onClose()} title={props.admin ? t('Create service key') : t('Create key')}
      description={props.admin && kind === 'service' ? t('A service key lets Open WebUI call the gateway for all its users. With "Forward user info" on in Open WebUI, usage is counted per user.') : undefined}
      footer={<><button className="btn" onClick={() => props.onClose()}>{t('Cancel')}</button><button className="btn primary" disabled={!name.trim()} onClick={create}>{t('Create')}</button></>}>
      <div className="form-grid">
        <Field label={t('Name')} full><input className="input" autoFocus value={name} placeholder={props.admin ? 'open-webui' : 'opencode'} onChange={(e) => setName(e.target.value)} /></Field>
        {props.admin && (
          <>
            <Field label={t('Kind')}>
              <select className="select" value={kind} onChange={(e) => setKind(e.target.value as 'personal' | 'service')}>
                <option value="service">{t('service')}</option>
                <option value="personal">{t('personal')}</option>
              </select>
            </Field>
            <Field label={t('Owner')}>
              <select className="select" value={owner} onChange={(e) => setOwner(e.target.value)}>
                <option value="">— {t('My account')} —</option>
                {users.data?.map((u) => <option key={u.id} value={u.id}>{u.display_name || u.username} ({u.username})</option>)}
              </select>
            </Field>
          </>
        )}
        <Field label={t('Expires in (days)')} hint={t('Empty = never')}>
          <LimitInput value={days} onChange={setDays} />
        </Field>
      </div>
    </Modal>
  );
}

export function AdminKeys() {
  const { t, lang } = useI18n();
  const { data, reload } = useLoad<AdminKey[]>('/admin/keys');
  const [creating, setCreating] = useState(false);
  const [secret, setSecret] = useState<string | null>(null);

  return (
    <>
      <TopBar title={t('API keys')} count={data?.filter((k) => keyState(k) === 'Active').length}>
        <button className="btn primary" onClick={() => setCreating(true)}><Icon name="plus" size={15} /> {t('Create service key')}</button>
      </TopBar>
      <div className="content">
        <div className="card">
          {data?.length === 0 ? <Empty>—</Empty> : (
            <div className="table-wrap">
              <table className="t">
                <thead>
                  <tr>
                    <th>{t('Name')}</th>
                    <th>{t('Owner')}</th>
                    <th>{t('Kind')}</th>
                    <th>{t('Prefix')}</th>
                    <th className="num">{t('Requests (30d)')}</th>
                    <th>{t('Last used')}</th>
                    <th>{t('Expires')}</th>
                    <th>{t('Status')}</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {data?.map((k) => {
                    const st = keyState(k);
                    return (
                      <tr key={k.id} style={{ opacity: st === 'Active' ? 1 : 0.5 }}>
                        <td><strong>{k.name}</strong></td>
                        <td>{k.display_name || k.username}</td>
                        <td><span className="badge">{t(k.kind)}</span></td>
                        <td><code className="faint ltr">{k.prefix}…</code></td>
                        <td className="num">{k.requests_30d}</td>
                        <td className="muted">{ago(k.last_used_at, lang, t('Never'))}</td>
                        <td className="muted">{k.expires_at ? date(k.expires_at, lang) : t('Never')}</td>
                        <td><span className={`badge ${st === 'Active' ? 'good' : ''}`}>{t(st)}</span></td>
                        <td className="actions">
                          {st === 'Active' && (
                            <button className="btn sm danger" onClick={async () => {
                              await del(`/admin/keys/${k.id}`).catch((e) => toast.error(e.message));
                              reload();
                            }}>{t('Revoke')}</button>
                          )}
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </div>
      </div>
      {creating && <NewKeyDialog admin onClose={(s) => { setCreating(false); reload(); if (s) setSecret(s); }} />}
      {secret && <SecretDialog secret={secret} onClose={() => setSecret(null)} />}
    </>
  );
}

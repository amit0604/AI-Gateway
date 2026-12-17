import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { del, get, patch, post, put, type Policy } from '../api';
import { useI18n } from '../i18n';
import { useLoad } from '../hooks';
import { TopBar } from '../App';
import { compact } from '../format';
import { Confirm, DropMenu, Empty, Field, Icon, Modal } from '../ui';
import { PolicyFields, emptyPolicy } from './shared';

interface GroupRow {
  id: string;
  name: string;
  description: string;
  source: 'local' | 'ldap' | 'oidc';
  members: number;
  models: number;
  tokens_per_day: number | null;
  tokens_per_month: number | null;
  requests_per_minute: number | null;
  has_quota: boolean;
}

export function Groups() {
  const { t, lang } = useI18n();
  const { data, reload } = useLoad<GroupRow[]>('/admin/groups');
  const [creating, setCreating] = useState(false);
  const [members, setMembers] = useState<GroupRow | null>(null);
  const [quota, setQuota] = useState<GroupRow | null>(null);
  const [edit, setEdit] = useState<GroupRow | null>(null);
  const [remove, setRemove] = useState<GroupRow | null>(null);

  const limit = (v: number | null) => (v === null ? '∞' : compact(v, lang));

  return (
    <>
      <TopBar title={t('Groups')} count={data?.length}>
        <button className="btn" onClick={() => setCreating(true)}><Icon name="plus" size={15} /> {t('New group')}</button>
      </TopBar>
      <div className="content stack">
        <div className="hint">{t('A user in several groups gets the most generous limit of each kind.')}</div>
        <div className="card">
          {data?.length === 0 ? <Empty>—</Empty> : (
            <div className="table-wrap">
              <table className="t">
                <thead>
                  <tr>
                    <th>{t('Name')}</th>
                    <th>{t('Source')}</th>
                    <th className="num">{t('Members')}</th>
                    <th className="num">{t('Models')}</th>
                    <th>{t('Quota')}</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {data?.map((g) => (
                    <tr key={g.id}>
                      <td><strong>{g.name}</strong>{g.description && <div className="faint" style={{ fontSize: 12.5 }}>{g.description}</div>}</td>
                      <td><span className="badge">{t(g.source)}</span></td>
                      <td className="num">{g.members}</td>
                      <td className="num">{g.models}</td>
                      <td className="faint ltr" style={{ textAlign: 'start' }}>
                        {g.has_quota ? `${limit(g.tokens_per_day)}/d · ${limit(g.tokens_per_month)}/mo · ${limit(g.requests_per_minute)} rpm` : '—'}
                      </td>
                      <td className="actions">
                        <DropMenu
                          trigger={<Icon name="more" size={16} />}
                          items={[
                            { label: t('Edit members'), onClick: () => setMembers(g) },
                            { label: t('Group quota'), onClick: () => setQuota(g) },
                            { label: t('Edit'), onClick: () => setEdit(g) },
                            { label: t('Delete'), onClick: () => setRemove(g), danger: true },
                          ]}
                        />
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </div>
      </div>
      {(creating || edit) && <GroupForm group={edit} onClose={() => { setCreating(false); setEdit(null); reload(); }} />}
      {members && <MembersDialog group={members} onClose={() => { setMembers(null); reload(); }} />}
      {quota && <QuotaDialog group={quota} onClose={() => { setQuota(null); reload(); }} />}
      <Confirm
        open={!!remove}
        title={`${t('Delete')}: ${remove?.name ?? ''}`}
        action={t('Delete')}
        onClose={() => setRemove(null)}
        onConfirm={async () => {
          await del(`/admin/groups/${remove!.id}`);
          toast.success(t('Deleted'));
          reload();
        }}
      />
    </>
  );
}

function GroupForm({ group, onClose }: { group: GroupRow | null; onClose: () => void }) {
  const { t } = useI18n();
  const [name, setName] = useState(group?.name ?? '');
  const [description, setDescription] = useState(group?.description ?? '');
  const save = async () => {
    try {
      if (group) await patch(`/admin/groups/${group.id}`, { description });
      else await post('/admin/groups', { name, description });
      toast.success(t('Saved'));
      onClose();
    } catch (e) {
      toast.error((e as Error).message);
    }
  };
  return (
    <Modal open onClose={onClose} title={group ? group.name : t('New group')}
      footer={<><button className="btn" onClick={onClose}>{t('Cancel')}</button><button className="btn primary" onClick={save}>{t('Save')}</button></>}>
      <div className="stack">
        {!group && <Field label={t('Name')}><input className="input" autoFocus value={name} onChange={(e) => setName(e.target.value)} /></Field>}
        <Field label={t('Description')}><input className="input" value={description} onChange={(e) => setDescription(e.target.value)} /></Field>
      </div>
    </Modal>
  );
}

function MembersDialog({ group, onClose }: { group: GroupRow; onClose: () => void }) {
  const { t } = useI18n();
  const users = useLoad<{ id: string; username: string; display_name: string }[]>('/admin/users');
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [q, setQ] = useState('');
  useEffect(() => {
    get<{ id: string }[]>(`/admin/groups/${group.id}/members`).then((m) => setSelected(new Set(m.map((x) => x.id))));
  }, [group.id]);
  const readOnly = group.source !== 'local';
  const list = (users.data ?? []).filter((u) => !q || `${u.username} ${u.display_name}`.toLowerCase().includes(q.toLowerCase()));
  const save = async () => {
    try {
      await put(`/admin/groups/${group.id}/members`, { user_ids: [...selected] });
      toast.success(t('Saved'));
      onClose();
    } catch (e) {
      toast.error((e as Error).message);
    }
  };
  return (
    <Modal open onClose={onClose} title={`${t('Members')}: ${group.name}`}
      description={readOnly ? t('Members of directory groups come from AD or Keycloak.') : undefined}
      footer={<><button className="btn" onClick={onClose}>{t('Cancel')}</button>{!readOnly && <button className="btn primary" onClick={save}>{t('Save')}</button>}</>}>
      <div className="stack">
        <div className="search"><Icon name="search" size={16} /><input className="input" placeholder={t('Search')} value={q} onChange={(e) => setQ(e.target.value)} /></div>
        <div className="checklist">
          {list.map((u) => (
            <label key={u.id}>
              <input
                type="checkbox"
                disabled={readOnly}
                checked={selected.has(u.id)}
                onChange={(e) => {
                  const s = new Set(selected);
                  if (e.target.checked) s.add(u.id);
                  else s.delete(u.id);
                  setSelected(s);
                }}
              />
              <span>{u.display_name || u.username} <span className="faint">{u.username}</span></span>
            </label>
          ))}
        </div>
        <div className="hint">{selected.size} {t('Members').toLowerCase()}</div>
      </div>
    </Modal>
  );
}

function QuotaDialog({ group, onClose }: { group: GroupRow; onClose: () => void }) {
  const { t } = useI18n();
  const [p, setP] = useState<Policy>(
    group.has_quota
      ? { tokens_per_day: group.tokens_per_day, tokens_per_month: group.tokens_per_month, requests_per_minute: group.requests_per_minute }
      : emptyPolicy,
  );
  const run = async (fn: () => Promise<unknown>) => {
    try {
      await fn();
      toast.success(t('Saved'));
      onClose();
    } catch (e) {
      toast.error((e as Error).message);
    }
  };
  return (
    <Modal open onClose={onClose} title={`${t('Group quota')}: ${group.name}`} description={t('A user in several groups gets the most generous limit of each kind.')}
      footer={
        <>
          {group.has_quota && <button className="btn danger" onClick={() => run(() => del(`/admin/groups/${group.id}/quota`))}>{t('Remove quota')}</button>}
          <button className="btn" onClick={onClose}>{t('Cancel')}</button>
          <button className="btn primary" onClick={() => run(() => put(`/admin/groups/${group.id}/quota`, p))}>{t('Save')}</button>
        </>
      }>
      <PolicyFields value={p} onChange={setP} />
    </Modal>
  );
}

import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { del, get, post, put } from '../api';
import { useI18n } from '../i18n';
import { useLoad } from '../hooks';
import { TopBar } from '../App';
import { compact } from '../format';
import { Confirm, Empty, Field, Icon, LimitInput, Modal, Toggle } from '../ui';

export interface ModelRow {
  id: string;
  name: string;
  upstream_id: string;
  upstream_name: string;
  upstream_model: string;
  description: string;
  enabled: boolean;
  visibility: 'all' | 'groups';
  max_concurrency: number | null;
  sort_order: number;
  group_ids: string[];
  requests_30d: number;
  tokens_30d: number;
  users_30d: number;
}

interface Conn {
  id: string;
  name: string;
  kind: string;
  base_url: string;
  enabled: boolean;
}

interface Discovered {
  id: string;
  published_as?: string[];
  max_model_len?: number | null;
  size?: number | null;
}

export function Models() {
  const { t, lang } = useI18n();
  const { data, reload } = useLoad<ModelRow[]>('/admin/models');
  const conns = useLoad<Conn[]>('/admin/connections');
  const [edit, setEdit] = useState<ModelRow | 'new' | null>(null);
  const [importing, setImporting] = useState(false);
  const [remove, setRemove] = useState<ModelRow | null>(null);

  const toggle = async (m: ModelRow, enabled: boolean) => {
    try {
      await put(`/admin/models/${m.id}/enabled`, { enabled });
      reload();
    } catch (e) {
      toast.error((e as Error).message);
    }
  };

  return (
    <>
      <TopBar title={t('Models')} count={data?.length}>
        <button className="btn" onClick={() => setImporting(true)} disabled={!conns.data?.length}><Icon name="download" size={15} /> {t('Import from server')}</button>
        <button className="btn primary" onClick={() => setEdit('new')} disabled={!conns.data?.length}><Icon name="plus" size={15} /> {t('Add model')}</button>
      </TopBar>
      <div className="content">
        <div className="card">
          {data?.length === 0 ? (
            <Empty>
              <div className="stack" style={{ alignItems: 'center' }}>
                {t('No models yet. Add a connection, then import its models.')}
                <a className="btn" href="#/connections">{t('Connections')}</a>
              </div>
            </Empty>
          ) : (
            <div className="list">
              {data?.map((m) => (
                <div className="list-row" key={m.id} style={{ opacity: m.enabled ? 1 : 0.55 }}>
                  <span className="model-icon">{m.name.slice(0, 2).toUpperCase()}</span>
                  <div className="grow">
                    <div className="title">
                      <span className="ltr">{m.name}</span>
                      <span className={`badge ${m.visibility === 'all' ? 'good' : 'warn'}`}>{m.visibility === 'all' ? t('Public') : t('Restricted')}</span>
                      {m.max_concurrency && <span className="badge">{t('up to {n} at once', { n: m.max_concurrency })}</span>}
                    </div>
                    <div className="sub">
                      {m.description ? `${m.description} · ` : ''}
                      <span className="ltr">{m.upstream_model}</span> @ {m.upstream_name}
                    </div>
                  </div>
                  <div className="faint num" style={{ fontSize: 12.5, textAlign: 'end', minWidth: 150 }}>
                    <div><span className="ltr">{compact(m.tokens_30d, lang)}</span> {t('Tokens').toLowerCase()} · 30d</div>
                    <div><span className="ltr">{m.users_30d}</span> {t('Users').toLowerCase()}</div>
                  </div>
                  <button className="btn ghost icon sm" title={t('Edit')} aria-label={t('Edit')} onClick={() => setEdit(m)}><Icon name="edit" size={15} /></button>
                  <button className="btn ghost icon sm" title={t('Delete')} aria-label={t('Delete')} onClick={() => setRemove(m)}><Icon name="trash" size={15} /></button>
                  <Toggle checked={m.enabled} onChange={(v) => toggle(m, v)} label={m.name} />
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
      {edit && <ModelForm model={edit === 'new' ? null : edit} conns={conns.data ?? []} onClose={() => { setEdit(null); reload(); }} />}
      {importing && <ImportDialog conns={conns.data ?? []} onClose={() => { setImporting(false); reload(); }} />}
      <Confirm
        open={!!remove}
        title={`${t('Delete')}: ${remove?.name ?? ''}`}
        action={t('Delete')}
        onClose={() => setRemove(null)}
        onConfirm={async () => {
          await del(`/admin/models/${remove!.id}`);
          toast.success(t('Deleted'));
          reload();
        }}
      />
    </>
  );
}

function ModelForm({ model, conns, onClose }: { model: ModelRow | null; conns: Conn[]; onClose: () => void }) {
  const { t } = useI18n();
  const groups = useLoad<{ id: string; name: string }[]>('/admin/groups');
  const [f, setF] = useState({
    name: model?.name ?? '',
    upstream_id: model?.upstream_id ?? conns[0]?.id ?? '',
    upstream_model: model?.upstream_model ?? '',
    description: model?.description ?? '',
    enabled: model?.enabled ?? true,
    visibility: model?.visibility ?? 'all',
    max_concurrency: model?.max_concurrency ?? null,
    sort_order: model?.sort_order ?? 0,
    group_ids: model?.group_ids ?? [],
  });
  const [remote, setRemote] = useState<Discovered[] | null>(null);
  const [remoteErr, setRemoteErr] = useState('');

  useEffect(() => {
    if (!f.upstream_id) return;
    setRemote(null);
    setRemoteErr('');
    get<{ models: Discovered[] }>(`/admin/connections/${f.upstream_id}/models`)
      .then((r) => setRemote(r.models))
      .catch((e) => setRemoteErr(e.message));
  }, [f.upstream_id]);

  const save = async () => {
    try {
      if (model) await put(`/admin/models/${model.id}`, f);
      else await post('/admin/models', f);
      toast.success(t('Saved'));
      onClose();
    } catch (e) {
      toast.error((e as Error).message);
    }
  };

  return (
    <Modal open onClose={onClose} title={model ? model.name : t('Add model')}
      footer={<><button className="btn" onClick={onClose}>{t('Cancel')}</button><button className="btn primary" onClick={save}>{t('Save')}</button></>}>
      <div className="form-grid">
        <Field label={t('Public name')} hint={t('The name clients ask for, e.g. fast or deep.')}>
          <input className="input ltr" value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} />
        </Field>
        <Field label={t('Connection')}>
          <select className="select" value={f.upstream_id} onChange={(e) => setF({ ...f, upstream_id: e.target.value, upstream_model: '' })}>
            {conns.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}
          </select>
        </Field>
        <Field label={t('Model on the server')} hint={remoteErr ? <span className="error-text">{remoteErr}</span> : undefined} full>
          {remote && remote.length > 0 ? (
            <select className="select ltr" value={f.upstream_model} onChange={(e) => setF({ ...f, upstream_model: e.target.value, name: f.name || e.target.value })}>
              <option value="">—</option>
              {f.upstream_model && !remote.some((r) => r.id === f.upstream_model) && <option value={f.upstream_model}>{f.upstream_model}</option>}
              {remote.map((r) => <option key={r.id} value={r.id}>{r.id}</option>)}
            </select>
          ) : (
            <input className="input ltr" value={f.upstream_model} onChange={(e) => setF({ ...f, upstream_model: e.target.value })} />
          )}
        </Field>
        <Field label={t('Description')} full>
          <input className="input" value={f.description} onChange={(e) => setF({ ...f, description: e.target.value })} />
        </Field>
        <Field label={t('Max concurrent requests')} hint={t('Extra requests wait in a queue.')}>
          <LimitInput value={f.max_concurrency} onChange={(v) => setF({ ...f, max_concurrency: v })} placeholder={t('No limit')} />
        </Field>
        <Field label={t('Order')}>
          <input className="input ltr" type="number" value={f.sort_order} onChange={(e) => setF({ ...f, sort_order: Number(e.target.value) || 0 })} />
        </Field>
        <Field label={t('Who can use it')} full>
          <div className="seg" role="group">
            <button type="button" aria-pressed={f.visibility === 'all'} onClick={() => setF({ ...f, visibility: 'all' })}>{t('Everyone')}</button>
            <button type="button" aria-pressed={f.visibility === 'groups'} onClick={() => setF({ ...f, visibility: 'groups' })}>{t('Selected groups')}</button>
          </div>
        </Field>
        {f.visibility === 'groups' && (
          <div className="full checklist" style={{ maxHeight: 200 }}>
            {(groups.data ?? []).map((g) => (
              <label key={g.id}>
                <input
                  type="checkbox"
                  checked={f.group_ids.includes(g.id)}
                  onChange={(e) => setF({ ...f, group_ids: e.target.checked ? [...f.group_ids, g.id] : f.group_ids.filter((x) => x !== g.id) })}
                />
                {g.name}
              </label>
            ))}
            {groups.data?.length === 0 && <span className="faint" style={{ padding: 8 }}>{t('None')}</span>}
          </div>
        )}
        <div className="full row between">
          <span className="field-label">{t('Enabled')}</span>
          <Toggle checked={f.enabled} onChange={(v) => setF({ ...f, enabled: v })} />
        </div>
      </div>
    </Modal>
  );
}

export function ImportDialog({ conns, onClose, initial }: { conns: Conn[]; onClose: () => void; initial?: string }) {
  const { t } = useI18n();
  const [conn, setConn] = useState(initial ?? conns[0]?.id ?? '');
  const [list, setList] = useState<Discovered[] | null>(null);
  const [err, setErr] = useState('');
  const [sel, setSel] = useState<Set<string>>(new Set());

  useEffect(() => {
    if (!conn) return;
    setList(null);
    setErr('');
    setSel(new Set());
    get<{ models: Discovered[] }>(`/admin/connections/${conn}/models`)
      .then((r) => setList(r.models))
      .catch((e) => setErr(e.message));
  }, [conn]);

  const publish = async () => {
    try {
      const r = await post<{ created: string[] }>('/admin/models/import', { upstream_id: conn, models: [...sel] });
      toast.success(t('Published {n} models', { n: r.created.length }));
      onClose();
    } catch (e) {
      toast.error((e as Error).message);
    }
  };

  return (
    <Modal open onClose={onClose} title={t('Import from server')} description={t('Load models from the server')}
      footer={<><button className="btn" onClick={onClose}>{t('Cancel')}</button><button className="btn primary" disabled={sel.size === 0} onClick={publish}>{t('Publish selected')}</button></>}>
      <div className="stack">
        <Field label={t('Connection')}>
          <select className="select" value={conn} onChange={(e) => setConn(e.target.value)}>
            {conns.map((c) => <option key={c.id} value={c.id}>{c.name} — {c.base_url}</option>)}
          </select>
        </Field>
        {err && <div className="error-text">{err}</div>}
        {list && (
          <div className="checklist">
            {list.map((m) => {
              const published = (m.published_as ?? []).length > 0;
              return (
                <label key={m.id}>
                  <input
                    type="checkbox"
                    checked={sel.has(m.id)}
                    onChange={(e) => {
                      const s = new Set(sel);
                      if (e.target.checked) s.add(m.id);
                      else s.delete(m.id);
                      setSel(s);
                    }}
                  />
                  <span className="grow ltr" style={{ flex: 1 }}>{m.id}</span>
                  {published ? (
                    <span className="badge good">{t('Published as')} {m.published_as!.join(', ')}</span>
                  ) : (
                    <span className="badge">{t('Not published')}</span>
                  )}
                </label>
              );
            })}
            {list.length === 0 && <span className="faint" style={{ padding: 8 }}>{t('None')}</span>}
          </div>
        )}
      </div>
    </Modal>
  );
}

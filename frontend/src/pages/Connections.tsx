import { useState } from 'react';
import { toast } from 'sonner';
import { del, get, patch, post } from '../api';
import { useI18n } from '../i18n';
import { useLoad } from '../hooks';
import { TopBar } from '../App';
import { Confirm, Empty, Field, Icon, Modal, Toggle } from '../ui';
import { ImportDialog } from './Models';

interface Conn {
  id: string;
  name: string;
  kind: 'openai' | 'ollama';
  base_url: string;
  has_key: boolean;
  enabled: boolean;
  models: number;
}

export function Connections() {
  const { t } = useI18n();
  const { data, reload } = useLoad<Conn[]>('/admin/connections');
  const [edit, setEdit] = useState<Conn | 'new' | null>(null);
  const [importFrom, setImportFrom] = useState<string | null>(null);
  const [remove, setRemove] = useState<Conn | null>(null);
  const [status, setStatus] = useState<Record<string, string>>({});

  const test = async (c: Conn) => {
    setStatus((s) => ({ ...s, [c.id]: '…' }));
    try {
      const r = await get<{ latency_ms: number; models: unknown[] }>(`/admin/connections/${c.id}/models`);
      setStatus((s) => ({ ...s, [c.id]: `ok:${t('Connected in {ms} ms, {n} models', { ms: r.latency_ms, n: r.models.length })}` }));
    } catch (e) {
      setStatus((s) => ({ ...s, [c.id]: `err:${(e as Error).message}` }));
    }
  };

  return (
    <>
      <TopBar title={t('Connections')} count={data?.length}>
        <button className="btn primary" onClick={() => setEdit('new')}><Icon name="plus" size={15} /> {t('Add connection')}</button>
      </TopBar>
      <div className="content">
        <div className="card">
          {data?.length === 0 ? <Empty>—</Empty> : (
            <div className="list">
              {data?.map((c) => {
                const st = status[c.id];
                return (
                  <div className="list-row" key={c.id} style={{ opacity: c.enabled ? 1 : 0.55 }}>
                    <div className="grow">
                      <div className="title">
                        {c.name}
                        <span className="badge">{c.kind === 'ollama' ? 'Ollama' : 'OpenAI'}</span>
                        {c.has_key && <span className="badge"><Icon name="lock" size={11} /> key</span>}
                      </div>
                      <div className="sub ltr" style={{ textAlign: 'start' }}>{c.base_url}</div>
                      {st && st !== '…' && (
                        <div className={st.startsWith('ok:') ? 'ok-text' : 'error-text'} style={{ fontSize: 12.5 }}>{st.slice(st.indexOf(':') + 1)}</div>
                      )}
                    </div>
                    <span className="faint" style={{ fontSize: 12.5 }}><span className="ltr">{c.models}</span> {t('models published')}</span>
                    <button className="btn sm" onClick={() => test(c)} disabled={st === '…'}><Icon name="refresh" size={14} /> {t('Test')}</button>
                    <button className="btn sm" onClick={() => setImportFrom(c.id)}><Icon name="download" size={14} /> {t('Import from server')}</button>
                    <button className="btn ghost icon sm" title={t('Settings')} aria-label={t('Settings')} onClick={() => setEdit(c)}><Icon name="gear" size={15} /></button>
                    <button className="btn ghost icon sm" title={t('Delete')} aria-label={t('Delete')} onClick={() => setRemove(c)}><Icon name="trash" size={15} /></button>
                    <Toggle
                      checked={c.enabled}
                      label={c.name}
                      onChange={async (v) => {
                        await patch(`/admin/connections/${c.id}`, { enabled: v }).catch((e) => toast.error(e.message));
                        reload();
                      }}
                    />
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>
      {edit && <ConnForm conn={edit === 'new' ? null : edit} onClose={(id) => { setEdit(null); reload(); if (id) setImportFrom(id); }} />}
      {importFrom && data && <ImportDialog conns={data} initial={importFrom} onClose={() => { setImportFrom(null); reload(); }} />}
      <Confirm
        open={!!remove}
        title={`${t('Delete')}: ${remove?.name ?? ''}`}
        action={t('Delete')}
        onClose={() => setRemove(null)}
        onConfirm={async () => {
          await del(`/admin/connections/${remove!.id}`);
          toast.success(t('Deleted'));
          reload();
        }}
      />
    </>
  );
}

function ConnForm({ conn, onClose }: { conn: Conn | null; onClose: (newId?: string) => void }) {
  const { t } = useI18n();
  const [f, setF] = useState({ name: conn?.name ?? '', kind: conn?.kind ?? 'openai', base_url: conn?.base_url ?? '', api_key: '' });
  const [clearKey, setClearKey] = useState(false);
  const [probe, setProbe] = useState<{ ok: boolean; text: string } | null>(null);

  const runProbe = async () => {
    setProbe(null);
    try {
      const r = await post<{ latency_ms: number; models: unknown[] }>('/admin/connections/probe', { kind: f.kind, base_url: f.base_url, api_key: f.api_key });
      setProbe({ ok: true, text: t('Connected in {ms} ms, {n} models', { ms: r.latency_ms, n: r.models.length }) });
    } catch (e) {
      setProbe({ ok: false, text: (e as Error).message });
    }
  };

  const save = async () => {
    try {
      const body: Record<string, unknown> = { name: f.name, kind: f.kind, base_url: f.base_url };
      if (f.api_key) body.api_key = f.api_key;
      else if (clearKey) body.api_key = '';
      if (conn) {
        await patch(`/admin/connections/${conn.id}`, body);
        toast.success(t('Saved'));
        onClose();
      } else {
        const r = await post<{ id: string }>('/admin/connections', body);
        toast.success(t('Saved'));
        onClose(r.id);
      }
    } catch (e) {
      toast.error((e as Error).message);
    }
  };

  return (
    <Modal open onClose={() => onClose()} title={conn ? conn.name : t('Add connection')}
      footer={
        <>
          <button className="btn" onClick={runProbe} disabled={!f.base_url}>{t('Test connection')}</button>
          <span style={{ flex: 1 }} />
          <button className="btn" onClick={() => onClose()}>{t('Cancel')}</button>
          <button className="btn primary" onClick={save}>{t('Save')}</button>
        </>
      }>
      <div className="form-grid">
        <Field label={t('Name')}><input className="input" value={f.name} placeholder="OLLA" onChange={(e) => setF({ ...f, name: e.target.value })} /></Field>
        <Field label={t('Type')}>
          <select className="select" value={f.kind} onChange={(e) => setF({ ...f, kind: e.target.value as Conn['kind'] })}>
            <option value="openai">{t('OpenAI-compatible (OLLA, vLLM)')}</option>
            <option value="ollama">{t('Ollama')}</option>
          </select>
        </Field>
        <Field label={t('Address')} hint={f.kind === 'openai' ? t('Up to /v1, e.g. http://olla:40114/olla/proxy/v1') : t('Server root, e.g. http://ollama:11434')} full>
          <input className="input ltr" value={f.base_url} onChange={(e) => setF({ ...f, base_url: e.target.value })} />
        </Field>
        <Field label={t('API key')} hint={conn?.has_key ? t('Leave empty to keep the stored key') : t('None')} full>
          <input className="input ltr" type="password" autoComplete="off" value={f.api_key} onChange={(e) => setF({ ...f, api_key: e.target.value })} />
        </Field>
        {conn?.has_key && (
          <label className="full row" style={{ gap: 8 }}>
            <input type="checkbox" checked={clearKey} onChange={(e) => setClearKey(e.target.checked)} /> {t('Remove the stored key')}
          </label>
        )}
        {probe && <div className={`full ${probe.ok ? 'ok-text' : 'error-text'}`}>{probe.text}</div>}
      </div>
    </Modal>
  );
}

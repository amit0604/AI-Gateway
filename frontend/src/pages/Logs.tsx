import { useEffect, useState } from 'react';
import { get, type RequestRow } from '../api';
import { useI18n } from '../i18n';
import { useLoad } from '../hooks';
import { TopBar } from '../App';
import { dateTime } from '../format';
import { Empty, Icon } from '../ui';
import { RequestTable } from './shared';

export function Requests() {
  const { t } = useI18n();
  const models = useLoad<{ name: string }[]>('/admin/models');
  const [model, setModel] = useState('');
  const [client, setClient] = useState('');
  const [errorsOnly, setErrorsOnly] = useState(false);
  const [rows, setRows] = useState<RequestRow[]>([]);
  const [more, setMore] = useState(true);

  const query = (before?: number) => {
    const p = new URLSearchParams({ limit: '100' });
    if (model) p.set('model', model);
    if (client) p.set('client', client);
    if (errorsOnly) p.set('errors_only', 'true');
    if (before) p.set('before_id', String(before));
    return `/admin/requests?${p}`;
  };
  const load = async (append: boolean) => {
    const r = await get<RequestRow[]>(query(append ? rows[rows.length - 1]?.id : undefined));
    setRows(append ? [...rows, ...r] : r);
    setMore(r.length === 100);
  };
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => { load(false); }, [model, client, errorsOnly]);

  return (
    <>
      <TopBar title={t('Requests')}>
        <select className="select" style={{ width: 180 }} value={model} onChange={(e) => setModel(e.target.value)}>
          <option value="">{t('All models')}</option>
          {models.data?.map((m) => <option key={m.name} value={m.name}>{m.name}</option>)}
        </select>
        <select className="select" style={{ width: 160 }} value={client} onChange={(e) => setClient(e.target.value)}>
          <option value="">{t('All clients')}</option>
          <option value="open-webui">Open WebUI</option>
          <option value="opencode">OpenCode</option>
          <option value="script">Script</option>
          <option value="api">API</option>
        </select>
        <label className="row" style={{ gap: 6, whiteSpace: 'nowrap' }}>
          <input type="checkbox" checked={errorsOnly} onChange={(e) => setErrorsOnly(e.target.checked)} /> {t('Errors only')}
        </label>
        <button className="btn icon" onClick={() => load(false)} title={t('Refresh')} aria-label={t('Refresh')}><Icon name="refresh" size={15} /></button>
      </TopBar>
      <div className="content stack">
        <div className="hint">{t('Only metadata and token counts are stored. Prompts and answers are never saved.')}</div>
        <div className="card">
          <RequestTable rows={rows} showUser />
          {more && rows.length > 0 && <div className="row" style={{ justifyContent: 'center', marginTop: 12 }}><button className="btn" onClick={() => load(true)}>{t('Load more')}</button></div>}
        </div>
      </div>
    </>
  );
}

interface AuditRow {
  id: number;
  ts: string;
  actor_name: string;
  action: string;
  target: string;
  details: Record<string, unknown>;
}

export function Audit() {
  const { t, lang } = useI18n();
  const [q, setQ] = useState('');
  const [rows, setRows] = useState<AuditRow[]>([]);
  const [more, setMore] = useState(true);
  const load = async (append: boolean) => {
    const p = new URLSearchParams({ limit: '100' });
    if (q) p.set('q', q);
    if (append && rows.length) p.set('before_id', String(rows[rows.length - 1].id));
    const r = await get<AuditRow[]>(`/admin/audit?${p}`);
    setRows(append ? [...rows, ...r] : r);
    setMore(r.length === 100);
  };
  useEffect(() => {
    const id = setTimeout(() => load(false), 250);
    return () => clearTimeout(id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [q]);

  return (
    <>
      <TopBar title={t('Audit log')}>
        <div className="search" style={{ width: 260 }}>
          <Icon name="search" size={16} />
          <input className="input" placeholder={t('Search')} value={q} onChange={(e) => setQ(e.target.value)} />
        </div>
      </TopBar>
      <div className="content">
        <div className="card">
          {rows.length === 0 ? <Empty>—</Empty> : (
            <div className="table-wrap">
              <table className="t">
                <thead><tr><th>{t('Time')}</th><th>{t('Actor')}</th><th>{t('Action')}</th><th>{t('Target')}</th><th>{t('Details')}</th></tr></thead>
                <tbody>
                  {rows.map((r) => (
                    <tr key={r.id}>
                      <td className="faint" style={{ whiteSpace: 'nowrap' }}>{dateTime(r.ts, lang)}</td>
                      <td>{r.actor_name || '—'}</td>
                      <td><code>{r.action}</code></td>
                      <td className="ltr" style={{ textAlign: 'start', maxWidth: 260, overflow: 'hidden', textOverflow: 'ellipsis' }}>{r.target}</td>
                      <td><code className="faint ltr" style={{ fontSize: 11.5, wordBreak: 'break-all' }}>{Object.keys(r.details ?? {}).length ? JSON.stringify(r.details) : ''}</code></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          {more && rows.length > 0 && <div className="row" style={{ justifyContent: 'center', marginTop: 12 }}><button className="btn" onClick={() => load(true)}>{t('Load more')}</button></div>}
        </div>
      </div>
    </>
  );
}

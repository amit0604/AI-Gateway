// Pieces used on several pages: quota bars and editor, per-user usage, request table.
import { Fragment, useMemo, useState } from 'react';
import { useI18n } from '../i18n';
import { compact, daysBetween, dateTime, ms, num, todayISO } from '../format';
import { LineChart, MAX_SERIES, slotColor, type Series } from '../charts';
import { Field, LimitInput } from '../ui';
import type { DailyModel, Policy, Quota, RequestRow } from '../api';

export function QuotaBars({ quota }: { quota: Quota }) {
  const { t, lang } = useI18n();
  const rows: [string, number, number | null][] = [
    [t('Used today'), quota.used_today, quota.policy.tokens_per_day],
    [t('Used this month'), quota.used_month, quota.policy.tokens_per_month],
  ];
  return (
    <div className="stack" style={{ gap: 12 }}>
      {rows.map(([label, used, limit]) => {
        const pct = limit ? Math.min(100, (used / limit) * 100) : 0;
        return (
          <div key={label} className="stack" style={{ gap: 5 }}>
            <div className="row between">
              <span className="muted">{label}</span>
              <span className="num ltr">{compact(used, lang)} / {limit ? compact(limit, lang) : '∞'}</span>
            </div>
            <div className={`meter${pct >= 100 ? ' bad' : pct >= 80 ? ' warn' : ''}`}>
              <span style={{ width: limit ? `${pct}%` : '0%' }} />
            </div>
          </div>
        );
      })}
      <div className="row between">
        <span className="muted">{t('Requests per minute')}</span>
        <span className="num ltr">{quota.policy.requests_per_minute ?? '∞'}</span>
      </div>
      <div className="hint">{t('from {source}', { source: t(quota.source === 'user' ? 'Quota override' : quota.source === 'group' ? 'Groups' : 'Default quota') })}</div>
    </div>
  );
}

export function PolicyFields({ value, onChange }: { value: Policy; onChange: (p: Policy) => void }) {
  const { t } = useI18n();
  return (
    <div className="form-grid">
      <Field label={t('Tokens per day')} hint={t('Empty = no limit')}>
        <LimitInput value={value.tokens_per_day} onChange={(v) => onChange({ ...value, tokens_per_day: v })} />
      </Field>
      <Field label={t('Tokens per month')} hint={t('Empty = no limit')}>
        <LimitInput value={value.tokens_per_month} onChange={(v) => onChange({ ...value, tokens_per_month: v })} />
      </Field>
      <Field label={t('Requests per minute')} hint={t('Empty = no limit')}>
        <LimitInput value={value.requests_per_minute} onChange={(v) => onChange({ ...value, requests_per_minute: v })} />
      </Field>
    </div>
  );
}

export const emptyPolicy: Policy = { tokens_per_day: null, tokens_per_month: null, requests_per_minute: null };

export function UsageChart({ daily, days }: { daily: DailyModel[]; days: number }) {
  const { t } = useI18n();
  const dayList = useMemo(
    () => daysBetween(new Date(Date.now() - (days - 1) * 86400000).toISOString().slice(0, 10), todayISO()),
    [days],
  );
  const series: Series[] = useMemo(() => {
    const models = [...new Set(daily.map((d) => d.model))].sort();
    const idx = new Map(dayList.map((d, i) => [d, i]));
    const out: Series[] = models.slice(0, MAX_SERIES).map((m, i) => ({ key: m, label: m, color: slotColor(i), values: dayList.map(() => 0) }));
    const other: Series = { key: '__other', label: t('Other'), color: 'var(--other)', values: dayList.map(() => 0) };
    for (const d of daily) {
      const i = idx.get(d.day);
      if (i === undefined) continue;
      (out.find((s) => s.key === d.model) ?? other).values[i] += d.tokens;
    }
    if (other.values.some((v) => v > 0)) out.push(other);
    return out;
  }, [daily, dayList, t]);
  return <LineChart days={dayList} series={series} height={200} />;
}

const CLIENTS: Record<string, string> = { 'open-webui': 'Open WebUI', opencode: 'OpenCode', script: 'Script', api: 'API' };
export const clientName = (c: string) => CLIENTS[c] ?? c;

export function RequestTable({ rows, showUser }: { rows: RequestRow[]; showUser?: boolean }) {
  const { t, lang } = useI18n();
  const [open, setOpen] = useState<number | null>(null);
  return (
    <div className="table-wrap">
      <table className="t">
        <thead>
          <tr>
            <th>{t('Time')}</th>
            {showUser && <th>{t('User')}</th>}
            <th>{t('Model')}</th>
            <th>{t('Client')}</th>
            <th className="num">{t('Status')}</th>
            <th className="num">{t('Prompt')}</th>
            <th className="num">{t('Completion')}</th>
            <th className="num">TTFT</th>
            <th className="num">{t('Latency')}</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((r) => (
            <Fragment key={r.id}>
              <tr className={r.error ? 'click' : undefined} onClick={() => r.error && setOpen(open === r.id ? null : r.id)}>
                <td className="faint" style={{ whiteSpace: 'nowrap' }}>{dateTime(r.ts, lang)}</td>
                {showUser && <td>{r.display_name || r.username || '—'}</td>}
                <td>
                  <strong>{r.model}</strong>
                  {r.upstream_model && r.upstream_model !== r.model && <div className="faint" style={{ fontSize: 12 }}>{r.upstream_model}</div>}
                </td>
                <td>{clientName(r.client)}</td>
                <td className="num"><span className={`badge ${r.status >= 400 ? 'bad' : 'good'}`}>{r.status}</span></td>
                <td className="num">{num(r.prompt_tokens, lang)}</td>
                <td className="num">{num(r.completion_tokens, lang)}</td>
                <td className="num ltr">{r.ttft_ms !== null ? ms(r.ttft_ms) : '—'}</td>
                <td className="num ltr">{ms(r.latency_ms)}</td>
              </tr>
              {open === r.id && r.error && (
                <tr>
                  <td colSpan={showUser ? 9 : 8}><code className="error-text" style={{ whiteSpace: 'pre-wrap' }}>{r.error}</code></td>
                </tr>
              )}
            </Fragment>
          ))}
        </tbody>
      </table>
      {rows.length === 0 && <div className="empty">{t('No traffic yet')}</div>}
    </div>
  );
}


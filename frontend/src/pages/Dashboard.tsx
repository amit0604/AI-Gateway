import { useMemo, useState } from 'react';
import NumberFlow from '@number-flow/react';
import { useI18n } from '../i18n';
import { useLoad } from '../hooks';
import { TopBar } from '../App';
import { compact, daysBetween, ms, num, ago, todayISO, shortDay } from '../format';
import { BarChart, ChartCard, Heatmap, LineChart, MAX_SERIES, slotColor, type Series } from '../charts';
import { Avatar, Empty, Icon } from '../ui';
import type { DailyModel } from '../api';

interface Totals {
  requests: number;
  prompt_tokens: number;
  completion_tokens: number;
  users: number;
  chats: number;
  errors: number;
  ttft_p50: number;
  ttft_p95: number;
}

interface Overview {
  days: number;
  totals: Totals;
  prev_totals: Totals | null;
  daily: DailyModel[];
  daily_users: { day: string; users: number }[];
  by_model: { model: string; requests: number; tokens: number; users: number; errors: number; ttft_p50: number; speed_p50: number }[];
  by_user: { user_id: string; username: string; display_name: string; requests: number; tokens: number; chats: number; last_ts: string }[];
  by_client: { client: string; requests: number; tokens: number; users: number }[];
  heatmap: { dow: number; hour: number; requests: number }[];
  engagement: { total_users: number; dau: number; wau: number; mau: number; new_users: number; dormant_users: number };
}

interface Live {
  models: { model: string; inflight: number; waiting: number }[];
  last5m: { requests: number; completion_tokens: number; users: number };
}

const CLIENT_NAMES: Record<string, string> = { 'open-webui': 'Open WebUI', opencode: 'OpenCode', script: 'Scripts', api: 'API' };

/**
 * Stable model -> color: the registry order (models page) first, then other
 * names alphabetically. Colors follow the model, not its rank in the period.
 */
export function useModelColors(names: string[]) {
  const reg = useLoad<{ name: string }[]>('/admin/models');
  return useMemo(() => {
    const order = [...(reg.data ?? []).map((m) => m.name)];
    for (const n of [...names].sort()) if (!order.includes(n)) order.push(n);
    const map = new Map<string, number>();
    order.forEach((n, i) => map.set(n, i));
    return (name: string) => map.get(name) ?? MAX_SERIES;
  }, [reg.data, names]);
}

function Delta({ now, prev, invert }: { now: number; prev: number | undefined; invert?: boolean }) {
  const { t } = useI18n();
  if (prev === undefined) return <div className="delta">&nbsp;</div>;
  if (prev === 0) return <div className="delta">{now > 0 ? '—' : ''} {t('vs previous period')}</div>;
  const pct = ((now - prev) / prev) * 100;
  const good = invert ? pct < 0 : pct > 0;
  return (
    <div className="delta">
      <span className={Math.abs(pct) < 0.5 ? '' : good ? 'up' : 'down'}>
        {pct > 0 ? '▲' : pct < 0 ? '▼' : ''} <span className="ltr">{Math.abs(pct).toFixed(0)}%</span>
      </span>{' '}
      {t('vs previous period')}
    </div>
  );
}

function Kpi({ label, value, prev, format, invert }: { label: string; value: number; prev?: number; format?: 'compact' | 'pct' | 'ms'; invert?: boolean }) {
  const { lang } = useI18n();
  return (
    <div className="card kpi">
      <div className="label">{label}</div>
      <div className="value ltr" style={{ textAlign: 'start' }}>
        {format === 'ms' ? (
          ms(value)
        ) : format === 'pct' ? (
          <NumberFlow value={value} format={{ style: 'percent', maximumFractionDigits: 1 }} locales={lang === 'he' ? 'he-IL' : 'en-GB'} />
        ) : (
          <NumberFlow
            value={value}
            format={format === 'compact' ? { notation: 'compact', maximumFractionDigits: 1 } : undefined}
            locales={lang === 'he' ? 'he-IL' : 'en-GB'}
          />
        )}
      </div>
      <Delta now={value} prev={prev} invert={invert} />
    </div>
  );
}

export function Dashboard() {
  const { t, lang } = useI18n();
  const [days, setDays] = useState(30);
  const { data } = useLoad<Overview>(`/admin/analytics?days=${days}`, 60000);
  const live = useLoad<Live>('/admin/live', 5000);
  const modelNames = useMemo(() => [...new Set((data?.daily ?? []).map((d) => d.model))], [data]);
  const slotOf = useModelColors(modelNames);

  const dayList = useMemo(() => {
    if (!data) return [];
    const first = data.daily[0]?.day ?? data.daily_users[0]?.day;
    if (!first) return [];
    const from = days > 0 ? new Date(Date.now() - (days - 1) * 86400000).toISOString().slice(0, 10) : first;
    return daysBetween(from, todayISO());
  }, [data, days]);

  const series: Series[] = useMemo(() => {
    if (!data) return [];
    // top models by tokens keep their own color; the rest fold into "Other"
    const totals = new Map<string, number>();
    data.daily.forEach((d) => totals.set(d.model, (totals.get(d.model) ?? 0) + d.tokens));
    const ranked = [...totals.keys()].sort((a, b) => slotOf(a) - slotOf(b));
    const own = ranked.filter((m) => slotOf(m) < MAX_SERIES);
    const idx = new Map(dayList.map((d, i) => [d, i]));
    const out: Series[] = own.map((m) => ({ key: m, label: m, color: slotColor(slotOf(m)), values: dayList.map(() => 0) }));
    const other: Series = { key: '__other', label: t('Other'), color: 'var(--other)', values: dayList.map(() => 0) };
    for (const d of data.daily) {
      const i = idx.get(d.day);
      if (i === undefined) continue;
      const s = out.find((x) => x.key === d.model) ?? other;
      s.values[i] += d.tokens;
    }
    if (other.values.some((v) => v > 0)) out.push(other);
    return out;
  }, [data, dayList, slotOf, t]);

  const dau = useMemo(() => {
    const m = new Map((data?.daily_users ?? []).map((d) => [d.day, d.users]));
    return dayList.map((d) => m.get(d) ?? 0);
  }, [data, dayList]);

  const tot = data?.totals;
  const prev = data?.prev_totals ?? undefined;
  const totalTokens = (x?: Totals) => (x ? x.prompt_tokens + x.completion_tokens : 0);
  const modelTokens = data?.by_model.reduce((a, m) => a + m.tokens, 0) || 1;
  const e = data?.engagement;
  const liveTotal = (live.data?.models ?? []).reduce((a, m) => a + m.inflight, 0);

  return (
    <>
      <TopBar title={t('Dashboard')}>
        <div className="seg" role="group">
          {[
            [7, t('Last 7 days')],
            [30, t('Last 30 days')],
            [90, t('Last 90 days')],
            [0, t('All time')],
          ].map(([v, l]) => (
            <button key={v} aria-pressed={days === v} onClick={() => setDays(v as number)}>{l}</button>
          ))}
        </div>
      </TopBar>
      <div className="content stack">
        <div className="grid cols-4">
          <Kpi label={t('Active users')} value={tot?.users ?? 0} prev={prev?.users} />
          <Kpi label={t('Messages')} value={tot?.requests ?? 0} prev={prev?.requests} />
          <Kpi label={t('Tokens')} value={totalTokens(tot)} prev={prev ? totalTokens(prev) : undefined} format="compact" />
          <Kpi label={t('Time to first token')} value={tot?.ttft_p50 ?? 0} prev={prev?.ttft_p50} format="ms" invert />
        </div>

        <div className="grid wide-left">
          <ChartCard
            title={t('Daily tokens by model')}
            chart={<LineChart days={dayList} series={series} />}
            table={
              <table className="t">
                <thead><tr><th>{t('Time')}</th>{series.map((s) => <th key={s.key} className="num">{s.label}</th>)}</tr></thead>
                <tbody>
                  {dayList.map((d, i) => (
                    <tr key={d}><td>{shortDay(d, lang)}</td>{series.map((s) => <td key={s.key} className="num">{num(s.values[i], lang)}</td>)}</tr>
                  ))}
                </tbody>
              </table>
            }
          />
          <div className="card stack">
            <div className="card-head" style={{ marginBottom: 0 }}>
              <h2>{t('Engagement')}</h2>
            </div>
            <div className="grid cols-3" style={{ gap: 10 }}>
              {[
                [t('Today'), e?.dau ?? 0],
                [t('This week'), e?.wau ?? 0],
                [t('This month'), e?.mau ?? 0],
              ].map(([l, v]) => (
                <div key={l as string} className="kpi">
                  <div className="label">{l}</div>
                  <div className="value ltr" style={{ fontSize: 22, textAlign: 'start' }}>{num(v as number, lang)}</div>
                </div>
              ))}
            </div>
            <div className="stack" style={{ gap: 6 }}>
              <div className="row between">
                <span className="muted">{t('Adoption')}</span>
                <span className="num ltr">{e && e.total_users ? `${Math.round((e.mau / e.total_users) * 100)}%` : '—'}</span>
              </div>
              <div className="meter"><span style={{ width: `${e && e.total_users ? Math.min(100, (e.mau / e.total_users) * 100) : 0}%` }} /></div>
              <div className="hint">
                <span className="ltr">{e?.mau ?? 0} / {e?.total_users ?? 0}</span> {t('of registered users active in 30 days')}
              </div>
            </div>
            <div className="row between"><span className="muted">{t('New users')}</span><span className="num">{num(e?.new_users ?? 0, lang)}</span></div>
            <div className="row between"><span className="muted">{t('Dormant (30d+)')}</span><span className="num">{num(e?.dormant_users ?? 0, lang)}</span></div>
            <div className="row between"><span className="muted">{t('Error rate')}</span><span className="num ltr">{tot && tot.requests ? `${((tot.errors / tot.requests) * 100).toFixed(1)}%` : '—'}</span></div>
            <div className="card" style={{ background: 'var(--surface-2)', padding: '12px 14px' }}>
              <div className="row between">
                <strong className="row" style={{ gap: 6 }}><span className={`dot ${liveTotal > 0 ? 'on' : 'off'}`} />{t('Live now')}</strong>
                <span className="faint" style={{ fontSize: 12 }}>
                  <span className="ltr">{live.data?.last5m.requests ?? 0}</span> {t('requests in the last 5 minutes')}
                </span>
              </div>
              {(live.data?.models ?? []).filter((m) => m.inflight > 0 || m.waiting > 0).map((m) => (
                <div key={m.model} className="row between" style={{ marginTop: 6, fontSize: 13 }}>
                  <span>{m.model}</span>
                  <span className="faint"><span className="ltr">{m.inflight}</span> {t('in flight')}{m.waiting > 0 && <> · <span className="ltr">{m.waiting}</span> {t('waiting')}</>}</span>
                </div>
              ))}
            </div>
          </div>
        </div>

        <div className="grid cols-2">
          <ChartCard
            title={t('Daily active users')}
            chart={<BarChart labels={dayList} values={dau} format={(d) => shortDay(d, lang)} />}
            table={
              <table className="t">
                <thead><tr><th>{t('Time')}</th><th className="num">{t('Active users')}</th></tr></thead>
                <tbody>{dayList.map((d, i) => <tr key={d}><td>{shortDay(d, lang)}</td><td className="num">{dau[i]}</td></tr>)}</tbody>
              </table>
            }
          />
          <ChartCard
            title={t('When people use AI')}
            chart={<Heatmap cells={data?.heatmap ?? []} />}
            table={
              <table className="t">
                <thead><tr><th>{t('Time')}</th><th className="num">{t('Requests')}</th></tr></thead>
                <tbody>
                  {[...(data?.heatmap ?? [])].sort((a, b) => b.requests - a.requests).slice(0, 30).map((c) => (
                    <tr key={`${c.dow}-${c.hour}`}><td>{t(['', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'][c.dow])} {String(c.hour).padStart(2, '0')}:00</td><td className="num">{c.requests}</td></tr>
                  ))}
                </tbody>
              </table>
            }
          />
        </div>

        <div className="grid cols-2">
          <div className="card">
            <div className="card-head"><h2>{t('Model usage')}</h2></div>
            {data && data.by_model.length === 0 ? <Empty>{t('No traffic yet')}</Empty> : (
              <div className="table-wrap">
                <table className="t">
                  <thead>
                    <tr>
                      <th>{t('Model')}</th>
                      <th className="num">{t('Messages')}</th>
                      <th className="num">{t('Tokens')}</th>
                      <th className="num">{t('Users')}</th>
                      <th className="num">{t('Speed')}</th>
                      <th className="num">{t('Share')}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {data?.by_model.map((m) => (
                      <tr key={m.model}>
                        <td><span className="row" style={{ gap: 8 }}><span className="dot" style={{ background: slotColor(slotOf(m.model)) }} /><strong>{m.model}</strong></span></td>
                        <td className="num">{num(m.requests, lang)}</td>
                        <td className="num">{compact(m.tokens, lang)}</td>
                        <td className="num">{m.users}</td>
                        <td className="num" title={`TTFT ${ms(m.ttft_p50)}`}>{m.speed_p50 ? <span className="ltr">{m.speed_p50.toFixed(0)}</span> : '—'}</td>
                        <td className="num">
                          <div className="share">
                            <span className="ltr">{((m.tokens / modelTokens) * 100).toFixed(1)}%</span>
                            <span className="share-bar"><span style={{ width: `${(m.tokens / modelTokens) * 100}%`, background: slotColor(slotOf(m.model)) }} /></span>
                          </div>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
            <div className="hint" style={{ marginTop: 8 }}>{t('Speed')}: {t('tokens/s')}</div>
          </div>

          <div className="card">
            <div className="card-head"><h2>{t('Clients')}</h2></div>
            {data && data.by_client.length === 0 ? <Empty>{t('No traffic yet')}</Empty> : (
              <div className="stack" style={{ gap: 12 }}>
                {data?.by_client.map((c) => {
                  const pct = tot?.requests ? (c.requests / tot.requests) * 100 : 0;
                  return (
                    <div key={c.client} className="stack" style={{ gap: 5 }}>
                      <div className="row between">
                        <strong>{CLIENT_NAMES[c.client] ?? c.client}</strong>
                        <span className="faint num" style={{ fontSize: 12.5 }}>
                          <span className="ltr">{num(c.requests, lang)}</span> {t('Messages').toLowerCase()} · <span className="ltr">{compact(c.tokens, lang)}</span> {t('Tokens').toLowerCase()} · <span className="ltr">{c.users}</span> {t('Users').toLowerCase()}
                        </span>
                      </div>
                      <div className="meter"><span style={{ width: `${pct}%` }} /></div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </div>

        <div className="card">
          <div className="card-head">
            <h2>{t('User activity')}</h2>
            <a className="btn sm" href="#/users"><Icon name="users" size={14} /> {t('Users')}</a>
          </div>
          {data && data.by_user.length === 0 ? <Empty>{t('No traffic yet')}</Empty> : (
            <div className="table-wrap">
              <table className="t">
                <thead>
                  <tr>
                    <th style={{ width: 40 }}>#</th>
                    <th>{t('User')}</th>
                    <th className="num">{t('Messages')}</th>
                    <th className="num">{t('Chats')}</th>
                    <th className="num">{t('Tokens')}</th>
                    <th className="num">{t('Last active')}</th>
                  </tr>
                </thead>
                <tbody>
                  {data?.by_user.slice(0, 25).map((u, i) => (
                    <tr key={u.user_id} className="click" onClick={() => (window.location.hash = `/users?u=${u.user_id}`)}>
                      <td className="faint num">{i + 1}</td>
                      <td>
                        <div className="who"><Avatar name={u.display_name || u.username} /><span className="name">{u.display_name || u.username}</span></div>
                      </td>
                      <td className="num">{num(u.requests, lang)}</td>
                      <td className="num">{num(u.chats, lang)}</td>
                      <td className="num">{compact(u.tokens, lang)}</td>
                      <td className="num faint">{ago(u.last_ts, lang)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </div>
      </div>
    </>
  );
}

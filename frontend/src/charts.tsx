// Small SVG charts: line (multi-series), bars (one series), weekly heatmap.
// Thin 2px lines, recessive grid, hover crosshair + tooltip, legend for 2+
// series, and a table view on every chart.
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { useI18n } from './i18n';
import { compact, num, shortDay } from './format';
import { Icon } from './ui';

export const MAX_SERIES = 7; // the 8th slot becomes "Other"

/** Fixed categorical order: slot i is always the same hue. */
export function slotColor(i: number): string {
  return i < MAX_SERIES ? `var(--s${i + 1})` : 'var(--other)';
}

function useWidth<T extends HTMLElement>(): [React.RefObject<T | null>, number] {
  const ref = useRef<T>(null);
  const [w, setW] = useState(600);
  useEffect(() => {
    if (!ref.current) return;
    const ro = new ResizeObserver(([e]) => setW(Math.max(200, e.contentRect.width)));
    ro.observe(ref.current);
    return () => ro.disconnect();
  }, []);
  return [ref, w];
}

function niceMax(v: number): number {
  if (v <= 0) return 1;
  const p = Math.pow(10, Math.floor(Math.log10(v)));
  for (const m of [1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10]) if (m * p >= v) return m * p;
  return 10 * p;
}

export interface Series {
  key: string;
  label: string;
  color: string;
  values: number[];
}

/** Card chrome with a chart/table toggle. */
export function ChartCard(props: {
  title: string;
  sub?: string;
  right?: ReactNode;
  chart: ReactNode;
  table: ReactNode;
}) {
  const { t } = useI18n();
  const [asTable, setAsTable] = useState(false);
  return (
    <div className="card">
      <div className="card-head">
        <div>
          <h2>{props.title}</h2>
          {props.sub && <div className="card-sub">{props.sub}</div>}
        </div>
        <div className="row">
          {props.right}
          <button
            className="btn ghost icon sm"
            title={asTable ? t('Chart view') : t('Table view')}
            aria-label={asTable ? t('Chart view') : t('Table view')}
            onClick={() => setAsTable(!asTable)}
          >
            <Icon name={asTable ? 'chart' : 'table'} size={16} />
          </button>
        </div>
      </div>
      {asTable ? <div className="table-wrap" style={{ maxHeight: 320, overflowY: 'auto' }}>{props.table}</div> : props.chart}
    </div>
  );
}

const PAD = { l: 44, r: 12, t: 10, b: 26 };

export function LineChart({ days, series, height = 240, unit }: { days: string[]; series: Series[]; height?: number; unit?: string }) {
  const { lang, t } = useI18n();
  const [ref, width] = useWidth<HTMLDivElement>();
  const [hover, setHover] = useState<number | null>(null);
  if (days.length === 0 || series.length === 0) return <div className="empty">{t('No traffic yet')}</div>;

  const n = days.length;
  const max = niceMax(Math.max(1, ...series.flatMap((s) => s.values)));
  const iw = width - PAD.l - PAD.r;
  const ih = height - PAD.t - PAD.b;
  const x = (i: number) => PAD.l + (n === 1 ? iw / 2 : (i * iw) / (n - 1));
  const y = (v: number) => PAD.t + ih - (v / max) * ih;
  const ticks = [0, 0.25, 0.5, 0.75, 1].map((f) => f * max);
  const labelEvery = Math.max(1, Math.ceil(n / Math.max(2, Math.floor(iw / 70))));

  const onMove = (e: React.MouseEvent<SVGRectElement>) => {
    const r = (e.currentTarget as SVGRectElement).getBoundingClientRect();
    const px = e.clientX - r.left;
    const i = n === 1 ? 0 : Math.round((px / r.width) * (n - 1));
    setHover(Math.max(0, Math.min(n - 1, i)));
  };

  return (
    <div className="chart ltr" ref={ref}>
      <svg height={height} role="img" aria-label={series.map((s) => s.label).join(', ')}>
        {ticks.map((v) => (
          <g key={v}>
            <line className={v === 0 ? 'baseline' : 'gridline'} x1={PAD.l} x2={width - PAD.r} y1={y(v)} y2={y(v)} />
            <text className="tick" x={PAD.l - 8} y={y(v) + 4} textAnchor="end">{compact(v, lang)}</text>
          </g>
        ))}
        {days.map((d, i) =>
          i % labelEvery === 0 || i === n - 1 ? (
            <text key={d} className="tick" x={x(i)} y={height - 6} textAnchor={i === 0 ? 'start' : i === n - 1 ? 'end' : 'middle'}>
              {shortDay(d, lang)}
            </text>
          ) : null,
        )}
        {series.map((s) => (
          <path
            key={s.key}
            d={s.values.map((v, i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)},${y(v).toFixed(1)}`).join('')}
            fill="none"
            stroke={s.color}
            strokeWidth={2}
            strokeLinejoin="round"
            strokeLinecap="round"
          />
        ))}
        {hover !== null && (
          <g>
            <line className="crosshair" x1={x(hover)} x2={x(hover)} y1={PAD.t} y2={PAD.t + ih} />
            {series.map((s) => (
              <circle key={s.key} cx={x(hover)} cy={y(s.values[hover])} r={4} fill={s.color} stroke="var(--surface)" strokeWidth={2} />
            ))}
          </g>
        )}
        <rect x={PAD.l} y={PAD.t} width={iw} height={ih} fill="transparent" onMouseMove={onMove} onMouseLeave={() => setHover(null)} />
      </svg>
      {hover !== null && (
        <div
          className="tooltip"
          style={{
            top: 8,
            left: x(hover) > width / 2 ? undefined : x(hover) + 12,
            right: x(hover) > width / 2 ? width - x(hover) + 12 : undefined,
          }}
        >
          <div className="tt-title">{shortDay(days[hover], lang)}</div>
          {[...series]
            .sort((a, b) => b.values[hover] - a.values[hover])
            .map((s) => (
              <div className="tt-row" key={s.key}>
                <span className="k"><span className="dot" style={{ background: s.color }} />{s.label}</span>
                <span className="num">{num(s.values[hover], lang)}{unit ? ` ${unit}` : ''}</span>
              </div>
            ))}
        </div>
      )}
      {series.length > 1 && (
        <div className="legend">
          {series.map((s) => (
            <span key={s.key}><span className="sw" style={{ background: s.color }} />{s.label}</span>
          ))}
        </div>
      )}
    </div>
  );
}

export function BarChart({ labels, values, height = 200, color = 'var(--s1)', format }: {
  labels: string[];
  values: number[];
  height?: number;
  color?: string;
  format?: (l: string) => string;
}) {
  const { lang, t } = useI18n();
  const [ref, width] = useWidth<HTMLDivElement>();
  const [hover, setHover] = useState<number | null>(null);
  if (labels.length === 0) return <div className="empty">{t('No traffic yet')}</div>;
  const n = labels.length;
  const max = niceMax(Math.max(1, ...values));
  const iw = width - PAD.l - PAD.r;
  const ih = height - PAD.t - PAD.b;
  const slot = iw / n;
  const gap = Math.min(8, Math.max(2, slot * 0.25));
  const bw = Math.max(2, slot - gap);
  const y = (v: number) => PAD.t + ih - (v / max) * ih;
  const ticks = [0, 0.5, 1].map((f) => f * max);
  const labelEvery = Math.max(1, Math.ceil(n / Math.max(2, Math.floor(iw / 70))));
  const r = Math.min(4, bw / 2);

  return (
    <div className="chart ltr" ref={ref}>
      <svg height={height} role="img">
        {ticks.map((v) => (
          <g key={v}>
            <line className={v === 0 ? 'baseline' : 'gridline'} x1={PAD.l} x2={width - PAD.r} y1={y(v)} y2={y(v)} />
            <text className="tick" x={PAD.l - 8} y={y(v) + 4} textAnchor="end">{compact(v, lang)}</text>
          </g>
        ))}
        {values.map((v, i) => {
          const x0 = PAD.l + i * slot + gap / 2;
          const top = y(v);
          const h = PAD.t + ih - top;
          // rounded top, square base anchored on the baseline
          const d =
            h <= 0
              ? ''
              : `M${x0},${PAD.t + ih}V${top + Math.min(r, h)}Q${x0},${top} ${x0 + Math.min(r, h)},${top}H${x0 + bw - Math.min(r, h)}Q${x0 + bw},${top} ${x0 + bw},${top + Math.min(r, h)}V${PAD.t + ih}Z`;
          return (
            <g key={i} onMouseEnter={() => setHover(i)} onMouseLeave={() => setHover(null)}>
              <rect x={PAD.l + i * slot} y={PAD.t} width={slot} height={ih} fill="transparent" />
              <path d={d} fill={color} opacity={hover === null || hover === i ? 1 : 0.55} />
            </g>
          );
        })}
        {labels.map((l, i) =>
          i % labelEvery === 0 || i === n - 1 ? (
            <text key={l} className="tick" x={PAD.l + i * slot + slot / 2} y={height - 6} textAnchor="middle">
              {format ? format(l) : l}
            </text>
          ) : null,
        )}
      </svg>
      {hover !== null && (
        <div
          className="tooltip"
          style={{ top: 8, left: Math.min(width - 170, PAD.l + hover * slot + slot / 2 + 8) }}
        >
          <div className="tt-title">{format ? format(labels[hover]) : labels[hover]}</div>
          <div className="num">{num(values[hover], lang)}</div>
        </div>
      )}
    </div>
  );
}

/** Requests by weekday x hour, one-hue sequential scale. */
export function Heatmap({ cells }: { cells: { dow: number; hour: number; requests: number }[] }) {
  const { t, lang } = useI18n();
  const [hover, setHover] = useState<{ dow: number; hour: number; v: number } | null>(null);
  const max = Math.max(1, ...cells.map((c) => c.requests));
  const val = (d: number, h: number) => cells.find((c) => c.dow === d && c.hour === h)?.requests ?? 0;
  const steps = ['var(--seq-0)', 'var(--seq-1)', 'var(--seq-2)', 'var(--seq-3)', 'var(--seq-4)'];
  const color = (v: number) => (v === 0 ? 'var(--surface-2)' : steps[Math.min(4, Math.ceil((v / max) * 4))]);
  // ISO weekday 1 = Monday. Israel's week starts on Sunday.
  const order = [7, 1, 2, 3, 4, 5, 6];
  const names: Record<number, string> = { 1: 'Mon', 2: 'Tue', 3: 'Wed', 4: 'Thu', 5: 'Fri', 6: 'Sat', 7: 'Sun' };
  return (
    <div className="chart ltr" style={{ position: 'relative' }}>
      <div className="heat">
        <span />
        {Array.from({ length: 24 }, (_, h) => (
          <span key={h} style={{ textAlign: 'center' }}>{h % 3 === 0 ? h : ''}</span>
        ))}
        {order.map((d) => (
          <div key={d} style={{ display: 'contents' }}>
            <span className="hl">{t(names[d])}</span>
            {Array.from({ length: 24 }, (_, h) => {
              const v = val(d, h);
              return (
                <span
                  key={h}
                  className="cell"
                  style={{ background: color(v), outline: hover?.dow === d && hover.hour === h ? '2px solid var(--text)' : undefined }}
                  onMouseEnter={() => setHover({ dow: d, hour: h, v })}
                  onMouseLeave={() => setHover(null)}
                />
              );
            })}
          </div>
        ))}
      </div>
      <div className="heat-scale">
        <span style={{ marginInlineEnd: 'auto' }} className="faint">
          {hover ? `${t(names[hover.dow])} ${String(hover.hour).padStart(2, '0')}:00 · ${num(hover.v, lang)} ${t('Requests').toLowerCase()}` : ''}
        </span>
        {t('Fewer')}
        {steps.map((s) => <span key={s} className="c" style={{ background: s }} />)}
        {t('More')}
      </div>
    </div>
  );
}

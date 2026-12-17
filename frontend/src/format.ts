import type { Lang } from './i18n';

const locale = (lang: Lang) => (lang === 'he' ? 'he-IL' : 'en-GB');

export function compact(n: number, lang: Lang = 'en'): string {
  return new Intl.NumberFormat(locale(lang), { notation: 'compact', maximumFractionDigits: 1 }).format(n);
}

export function num(n: number, lang: Lang = 'en'): string {
  return new Intl.NumberFormat(locale(lang)).format(n);
}

export function dateTime(s: string | null | undefined, lang: Lang): string {
  if (!s) return '—';
  return new Intl.DateTimeFormat(locale(lang), { dateStyle: 'medium', timeStyle: 'short' }).format(new Date(s));
}

export function date(s: string | null | undefined, lang: Lang): string {
  if (!s) return '—';
  return new Intl.DateTimeFormat(locale(lang), { dateStyle: 'medium' }).format(new Date(s));
}

export function shortDay(day: string, lang: Lang): string {
  return new Intl.DateTimeFormat(locale(lang), { day: 'numeric', month: 'short' }).format(new Date(day + 'T12:00:00'));
}

/** "5 minutes ago", in the UI language. */
export function ago(s: string | null | undefined, lang: Lang, never = '—'): string {
  if (!s) return never;
  const rtf = new Intl.RelativeTimeFormat(locale(lang), { numeric: 'auto' });
  const diff = (new Date(s).getTime() - Date.now()) / 1000;
  const abs = Math.abs(diff);
  const units: [Intl.RelativeTimeFormatUnit, number][] = [
    ['year', 31536000],
    ['month', 2592000],
    ['day', 86400],
    ['hour', 3600],
    ['minute', 60],
    ['second', 1],
  ];
  for (const [u, sec] of units) {
    if (abs >= sec || u === 'second') return rtf.format(Math.round(diff / sec), u);
  }
  return never;
}

export function ms(n: number): string {
  if (n >= 10000) return `${(n / 1000).toFixed(0)} s`;
  if (n >= 1000) return `${(n / 1000).toFixed(1)} s`;
  return `${Math.round(n)} ms`;
}

/** Every day between two YYYY-MM-DD dates, inclusive. */
export function daysBetween(from: string, to: string): string[] {
  const out: string[] = [];
  const d = new Date(from + 'T12:00:00Z');
  const end = new Date(to + 'T12:00:00Z');
  while (d <= end && out.length < 2000) {
    out.push(d.toISOString().slice(0, 10));
    d.setUTCDate(d.getUTCDate() + 1);
  }
  return out;
}

export function todayISO(): string {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
}

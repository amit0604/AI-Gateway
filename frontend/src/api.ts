// Thin client for the portal API. Errors carry the server's message.

export class ApiError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

type Listener = (e: ApiError) => void;
const listeners = new Set<Listener>();
/** Called on 401 (signed out) and on "password_change_required". */
export function onAuthError(l: Listener) {
  listeners.add(l);
  return () => {
    listeners.delete(l);
  };
}

export async function api<T = any>(path: string, opts: { method?: string; body?: unknown } = {}): Promise<T> {
  const res = await fetch(`/api${path}`, {
    method: opts.method ?? (opts.body !== undefined ? 'POST' : 'GET'),
    headers: opts.body !== undefined ? { 'content-type': 'application/json' } : undefined,
    body: opts.body !== undefined ? JSON.stringify(opts.body) : undefined,
    credentials: 'same-origin',
  });
  const text = await res.text();
  const data = text ? JSON.parse(text) : null;
  if (!res.ok) {
    const err = new ApiError(res.status, data?.error?.message ?? res.statusText);
    if (res.status === 401 || err.message === 'password_change_required') {
      listeners.forEach((l) => l(err));
    }
    throw err;
  }
  return data as T;
}

export const get = <T = any>(p: string) => api<T>(p);
export const post = <T = any>(p: string, body: unknown = {}) => api<T>(p, { method: 'POST', body });
export const put = <T = any>(p: string, body: unknown = {}) => api<T>(p, { method: 'PUT', body });
export const patch = <T = any>(p: string, body: unknown = {}) => api<T>(p, { method: 'PATCH', body });
export const del = <T = any>(p: string) => api<T>(p, { method: 'DELETE' });

export interface User {
  id: string;
  username: string;
  display_name: string;
  email: string | null;
  role: 'admin' | 'user';
  source: 'local' | 'ldap' | 'oidc' | 'webui';
  must_change_password: boolean;
}

export interface Policy {
  tokens_per_day: number | null;
  tokens_per_month: number | null;
  requests_per_minute: number | null;
}

export interface Quota {
  policy: Policy;
  source: 'user' | 'group' | 'default';
  used_today: number;
  used_month: number;
}

export interface KeyView {
  id: string;
  name: string;
  prefix: string;
  kind: 'personal' | 'service';
  created_at: string;
  last_used_at: string | null;
  expires_at: string | null;
  revoked_at: string | null;
}

export interface DailyModel {
  day: string;
  model: string;
  requests: number;
  tokens: number;
}

export interface RequestRow {
  id: number;
  ts: string;
  user_id: string | null;
  username: string | null;
  display_name: string | null;
  model: string;
  upstream_model: string;
  client: string;
  endpoint: string;
  status: number;
  prompt_tokens: number;
  completion_tokens: number;
  latency_ms: number;
  ttft_ms: number | null;
  stream: boolean;
  error: string | null;
}

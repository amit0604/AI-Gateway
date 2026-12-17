import { useState } from 'react';
import { toast } from 'sonner';
import { del, type KeyView, type Quota, type User } from '../api';
import { useI18n } from '../i18n';
import { useLoad } from '../hooks';
import { TopBar } from '../App';
import { ago, date } from '../format';
import { CopyButton, Empty, Icon } from '../ui';
import { QuotaBars, RequestTable, UsageChart } from './shared';
import { NewKeyDialog, SecretDialog, keyState } from './Keys';

interface MeInfo {
  user: User;
  groups: string[];
  quota: Quota;
  portal_url: string;
}

export function MyUsage() {
  const { t } = useI18n();
  const me = useLoad<MeInfo>('/me');
  const usage = useLoad<{ daily: { day: string; model: string; requests: number; tokens: number }[]; recent: never[] }>('/me/usage?days=30');
  const models = useLoad<{ name: string; description: string; max_concurrency: number | null }[]>('/me/models');
  return (
    <>
      <TopBar title={t('My usage')} />
      <div className="content stack">
        <div className="grid wide-left">
          <div className="card">
            <div className="card-head"><h2>{t('Your activity')}</h2><span className="card-sub">{t('Last 30 days')}</span></div>
            {usage.data && <UsageChart daily={usage.data.daily} days={30} />}
          </div>
          <div className="card">
            <div className="card-head"><h2>{t('Your quota')}</h2></div>
            {me.data && <QuotaBars quota={me.data.quota} />}
            {me.data && me.data.groups.length > 0 && (
              <div className="row wrap" style={{ gap: 6, marginTop: 14 }}>{me.data.groups.map((g) => <span key={g} className="badge">{g}</span>)}</div>
            )}
          </div>
        </div>
        <div className="card">
          <div className="card-head"><h2>{t('Your models')}</h2></div>
          <div className="list">
            {models.data?.map((m) => (
              <div className="list-row" key={m.name}>
                <span className="model-icon">{m.name.slice(0, 2).toUpperCase()}</span>
                <div className="grow">
                  <div className="title ltr" style={{ justifyContent: 'flex-start' }}>{m.name}</div>
                  <div className="sub">{m.description}</div>
                </div>
                <span className="faint" style={{ fontSize: 12.5 }}>{m.max_concurrency ? t('up to {n} at once', { n: m.max_concurrency }) : ''}</span>
              </div>
            ))}
            {models.data?.length === 0 && <Empty>{t('None')}</Empty>}
          </div>
        </div>
        <div className="card">
          <div className="card-head"><h2>{t('Recent requests')}</h2></div>
          {usage.data && <RequestTable rows={usage.data.recent} />}
        </div>
      </div>
    </>
  );
}

export function MyKeys() {
  const { t, lang } = useI18n();
  const { data, reload } = useLoad<KeyView[]>('/me/keys');
  const [creating, setCreating] = useState(false);
  const [secret, setSecret] = useState<string | null>(null);
  return (
    <>
      <TopBar title={t('My keys')}>
        <button className="btn primary" onClick={() => setCreating(true)}><Icon name="plus" size={15} /> {t('Create key')}</button>
      </TopBar>
      <div className="content stack">
        <div className="hint">{t('Create a key, then use it in OpenCode, scripts or any OpenAI or Ollama client.')} <a href="#/connect">{t('How to connect')}</a></div>
        <div className="card">
          {data?.length === 0 ? <Empty>{t('None')}</Empty> : (
            <div className="list">
              {data?.map((k) => {
                const st = keyState(k);
                return (
                  <div key={k.id} className="list-row" style={{ opacity: st === 'Active' ? 1 : 0.5 }}>
                    <Icon name="keys" />
                    <div className="grow">
                      <div className="title">{k.name} <code className="faint ltr">{k.prefix}…</code> {st !== 'Active' && <span className="badge">{t(st)}</span>}</div>
                      <div className="sub">
                        {t('Created')} {date(k.created_at, lang)} · {t('Last used')}: {ago(k.last_used_at, lang, t('Never'))}
                        {k.expires_at && <> · {t('Expires')} {date(k.expires_at, lang)}</>}
                      </div>
                    </div>
                    {st === 'Active' && (
                      <button className="btn sm danger" onClick={async () => {
                        await del(`/me/keys/${k.id}`).catch((e) => toast.error(e.message));
                        reload();
                      }}>{t('Revoke')}</button>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>
      {creating && <NewKeyDialog onClose={(s) => { setCreating(false); reload(); if (s) setSecret(s); }} />}
      {secret && <SecretDialog secret={secret} onClose={() => setSecret(null)} />}
    </>
  );
}

function Block({ title, code }: { title: string; code: string }) {
  return (
    <div className="card">
      <div className="card-head"><h2>{title}</h2><CopyButton text={code} /></div>
      <pre className="code">{code}</pre>
    </div>
  );
}

export function Connect() {
  const { t } = useI18n();
  const me = useLoad<MeInfo>('/me');
  const models = useLoad<{ name: string }[]>('/me/models');
  const base = me.data?.portal_url || window.location.origin;
  const first = models.data?.[0]?.name ?? 'fast';
  const opencode = JSON.stringify(
    {
      $schema: 'https://opencode.ai/config.json',
      provider: {
        portal: {
          npm: '@ai-sdk/openai-compatible',
          name: 'AI Portal',
          options: { baseURL: `${base}/v1`, apiKey: '{env:AI_PORTAL_KEY}' },
          models: Object.fromEntries((models.data ?? [{ name: first }]).map((m) => [m.name, { name: m.name }])),
        },
      },
      model: `portal/${first}`,
    },
    null,
    2,
  );
  const curl = `curl ${base}/v1/chat/completions \\
  -H "Authorization: Bearer $AI_PORTAL_KEY" \\
  -H "Content-Type: application/json" \\
  -d '{"model":"${first}","messages":[{"role":"user","content":"Hello"}]}'`;
  const webui = `# Open WebUI -> Admin -> Settings -> Connections -> OpenAI API
URL:  ${base}/v1
Key:  <service key from AI Portal -> API keys>

# Count usage per user (Open WebUI environment):
ENABLE_FORWARD_USER_INFO_HEADERS=true`;

  return (
    <>
      <TopBar title={t('How to connect')} />
      <div className="content stack" style={{ maxWidth: 980 }}>
        <div className="hint">{t('Create a key, then use it in OpenCode, scripts or any OpenAI or Ollama client.')} <a href="#/me/keys">{t('My keys')}</a></div>
        <div className="grid cols-2">
          <div className="card stack" style={{ gap: 6 }}>
            <strong>{t('OpenAI-compatible address')}</strong>
            <div className="secret"><code className="ltr" style={{ flex: 1 }}>{base}/v1</code><CopyButton text={`${base}/v1`} /></div>
          </div>
          <div className="card stack" style={{ gap: 6 }}>
            <strong>{t('Ollama-compatible address')}</strong>
            <div className="secret"><code className="ltr" style={{ flex: 1 }}>{base}/ollama</code><CopyButton text={`${base}/ollama`} /></div>
          </div>
        </div>
        <Block title={`${t('OpenCode configuration')} (opencode.json)`} code={opencode} />
        <Block title={t('Use the key with any OpenAI client')} code={curl} />
        {me.data?.user.role === 'admin' && <Block title={t('Open WebUI connection (admins)')} code={webui} />}
      </div>
    </>
  );
}

'use client';

import Link from 'next/link';
import { usePathname } from 'next/navigation';
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from 'react';

import { GatewayError, LiveGateway, type GatewayClient } from '@/lib/gateway';
import { PreviewGateway } from '@/lib/preview/client';
import type { Lang, StringKey } from '@/lib/strings';
import type { ConsoleConnection, Session } from '@/lib/types';

import { LocaleProvider, useLocale } from './locale';
import { Fig, Lamp, Status } from './ui';

const UNDO_MS = 10_000;

interface Toast {
  id: number;
  tone: 'ok' | 'danger';
  title: string;
  text?: string;
  /** Offered until `until`; running it takes the change back. */
  undo?: () => void;
  until: number;
}

interface ConsoleContext {
  client: GatewayClient;
  session: Session;
  /** Bumped after every mutation; every poll refetches when it changes. */
  revision: number;
  refresh(): void;
  /** `undo` adds a ten-second undo button to the notice. */
  notify(tone: Toast['tone'], title: string, text?: string, undo?: () => void): void;
  /** Reports the outcome of a request, so the top bar can show a lost gateway. */
  report(error: unknown): void;
}

const Context = createContext<ConsoleContext | null>(null);

export function useConsole(): ConsoleContext {
  const value = useContext(Context);
  if (!value) throw new Error('useConsole must be used inside <Shell>');
  return value;
}

/** A clock that ticks, for "4 min ago". */
export function useNow(intervalMs = 1000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), intervalMs);
    return () => clearInterval(timer);
  }, [intervalMs]);
  return now;
}

/**
 * Loads `load(client)` now, again every `intervalMs`, and again whenever
 * anything in the console mutates the gateway. Keeps the last good value
 * while a refetch is failing.
 */
export function usePolled<T>(key: string, load: (client: GatewayClient) => Promise<T>, intervalMs = 5000): { data: T | undefined; error: GatewayError | null } {
  const { client, revision, report } = useConsole();
  const loader = useRef(load);
  loader.current = load;
  const [state, setState] = useState<{ key: string; data: T | undefined; error: GatewayError | null }>({ key, data: undefined, error: null });

  useEffect(() => {
    let cancelled = false;
    const run = () => {
      loader.current(client).then(
        (data) => {
          if (cancelled) return;
          report(null);
          setState({ key, data, error: null });
        },
        (error: unknown) => {
          if (cancelled) return;
          report(error);
          const failure =
            error instanceof GatewayError ? error : new GatewayError(0, 'client_error', error instanceof Error ? error.message : 'request failed');
          setState((previous) => ({ key, data: previous.key === key ? previous.data : undefined, error: failure }));
        },
      );
    };
    run();
    const timer = intervalMs > 0 ? setInterval(run, intervalMs) : null;
    return () => {
      cancelled = true;
      if (timer) clearInterval(timer);
    };
  }, [client, key, revision, intervalMs, report]);

  return state.key === key ? { data: state.data, error: state.error } : { data: undefined, error: null };
}

type Live = Extract<ConsoleConnection, { mode: 'live' }>;

type Phase =
  | { name: 'boot' }
  | { name: 'failed'; reason: StringKey }
  | { name: 'sign-in'; connection: Live; error: StringKey | null; busy: boolean }
  | { name: 'ready'; connection: ConsoleConnection; client: GatewayClient; session: Session };

export function Shell({ children }: { children: ReactNode }) {
  return (
    <LocaleProvider>
      <Console>{children}</Console>
    </LocaleProvider>
  );
}

function Console({ children }: { children: ReactNode }) {
  const [phase, setPhase] = useState<Phase>({ name: 'boot' });
  const [revision, setRevision] = useState(0);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [unreachable, setUnreachable] = useState(false);
  const nextToast = useRef(1);

  /** Opens the operator session through the proxy; the token itself stays on the server. */
  const open = useCallback(async (connection: Live) => {
    const client = new LiveGateway(connection.gateway);
    try {
      const session = await client.session();
      setPhase({ name: 'ready', connection, client, session });
    } catch (error) {
      const rejected = error instanceof GatewayError && error.status === 401;
      if (connection.auth === 'server') setPhase({ name: 'failed', reason: rejected ? 'shell.serverTokenRejected' : 'shell.gatewayUnreachable' });
      else setPhase({ name: 'sign-in', connection, busy: false, error: rejected ? 'signin.rejected' : 'shell.gatewayUnreachable' });
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      let connection: ConsoleConnection;
      try {
        const response = await fetch('/api/session', { cache: 'no-store', credentials: 'same-origin' });
        if (!response.ok) throw new Error(String(response.status));
        connection = (await response.json()) as ConsoleConnection;
      } catch {
        if (!cancelled) setPhase({ name: 'failed', reason: 'shell.consoleUnreachable' });
        return;
      }
      if (cancelled) return;
      if (connection.mode === 'preview') {
        const client = new PreviewGateway();
        const session = await client.session();
        if (!cancelled) setPhase({ name: 'ready', connection, client, session });
      } else if (connection.signed_in) {
        await open(connection);
      } else {
        setPhase({ name: 'sign-in', connection, error: null, busy: false });
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [open]);

  const signIn = useCallback(
    async (connection: Live, token: string) => {
      setPhase({ name: 'sign-in', connection, error: null, busy: true });
      let status = 0;
      try {
        // The token goes to the console server once, and comes back only as an HttpOnly cookie.
        const response = await fetch('/api/session', {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify({ token }),
          credentials: 'same-origin',
        });
        status = response.status;
      } catch {
        // Reported below.
      }
      if (status === 200) await open(connection);
      else setPhase({ name: 'sign-in', connection, busy: false, error: status === 401 ? 'signin.rejected' : 'shell.gatewayUnreachable' });
    },
    [open],
  );

  const signOut = useCallback(async (connection: Live) => {
    await fetch('/api/session', { method: 'DELETE', credentials: 'same-origin' }).catch(() => undefined);
    setPhase({ name: 'sign-in', connection, error: null, busy: false });
  }, []);

  const refresh = useCallback(() => setRevision((value) => value + 1), []);

  const dismiss = useCallback((id: number) => setToasts((current) => current.filter((toast) => toast.id !== id)), []);
  const notify = useCallback(
    (tone: Toast['tone'], title: string, text?: string, undo?: () => void) => {
      const id = nextToast.current++;
      const lifetime = undo ? UNDO_MS : tone === 'danger' ? 9000 : 4500;
      setToasts((current) => [...current.slice(-2), { id, tone, title, text, undo, until: Date.now() + lifetime }]);
      setTimeout(() => dismiss(id), lifetime);
    },
    [dismiss],
  );

  const report = useCallback((error: unknown) => {
    if (error instanceof GatewayError && error.status === 401) {
      setPhase((current) => {
        if (current.name !== 'ready' || current.connection.mode !== 'live') return current;
        return current.connection.auth === 'server'
          ? { name: 'failed', reason: 'shell.serverTokenRejected' }
          : { name: 'sign-in', connection: current.connection, error: 'signin.expired', busy: false };
      });
      return;
    }
    setUnreachable(error instanceof GatewayError && error.code === 'unreachable');
  }, []);

  const ready = phase.name === 'ready' ? phase : null;
  const context = useMemo<ConsoleContext | null>(
    () => (ready ? { client: ready.client, session: ready.session, revision, refresh, notify, report } : null),
    [ready, revision, refresh, notify, report],
  );
  const connection = phase.name === 'ready' || phase.name === 'sign-in' ? phase.connection : null;
  const operator = ready && ready.connection.mode === 'live' && ready.connection.auth === 'operator' ? ready.connection : null;

  return (
    <>
      <TopBar
        connection={connection}
        actor={ready?.session.actor ?? null}
        unreachable={unreachable}
        onSignOut={operator ? () => void signOut(operator) : null}
      />
      {context ? (
        <Context.Provider value={context}>
          <main className="page">{children}</main>
        </Context.Provider>
      ) : phase.name === 'sign-in' ? (
        <SignIn gateway={phase.connection.gateway} error={phase.error} busy={phase.busy} onSubmit={(token) => void signIn(phase.connection, token)} />
      ) : phase.name === 'failed' ? (
        <Failed reason={phase.reason} />
      ) : (
        <main className="page" aria-busy="true" />
      )}
      <div className="toasts" role="status" aria-live="polite">
        {toasts.map((toast) => (
          <ToastView key={toast.id} toast={toast} onDismiss={() => dismiss(toast.id)} />
        ))}
      </div>
    </>
  );
}

function ToastView({ toast, onDismiss }: { toast: Toast; onDismiss: () => void }) {
  const { t } = useLocale();
  const now = useNow(250);
  const { undo } = toast;
  return (
    <div className="toast" data-tone={toast.tone}>
      <Lamp tone={toast.tone} />
      <div className="toast__body">
        <strong>{toast.title}</strong>
        {toast.text && <span>{toast.text}</span>}
      </div>
      {undo && (
        <button
          type="button"
          className="btn"
          onClick={() => {
            onDismiss();
            undo();
          }}
        >
          {t('common.undo')}
          <Fig>{`${Math.max(0, Math.ceil((toast.until - now) / 1000))} s`}</Fig>
        </button>
      )}
    </div>
  );
}

const NAV = [
  { href: '/', label: 'nav.rollouts', match: (path: string) => path === '/' || path.startsWith('/stations') },
  { href: '/audit', label: 'nav.audit', match: (path: string) => path.startsWith('/audit') },
] as const;

const LANGS: readonly { value: Lang; label: string; name: string }[] = [
  { value: 'ja', label: 'JA', name: '日本語' },
  { value: 'en', label: 'EN', name: 'English' },
];

function TopBar({
  connection,
  actor,
  unreachable,
  onSignOut,
}: {
  connection: ConsoleConnection | null;
  actor: string | null;
  unreachable: boolean;
  onSignOut: (() => void) | null;
}) {
  const pathname = usePathname();
  const { lang, setLang, t } = useLocale();
  return (
    <header className="topbar">
      <div className="topbar__inner">
        <Link href="/" className="brand">
          Sta.Navi
          <span>{t('brand.console')}</span>
        </Link>
        <nav className="nav" aria-label={t('nav.label')}>
          {NAV.map((item) => (
            <Link key={item.href} href={item.href} aria-current={item.match(pathname) ? 'page' : undefined}>
              {t(item.label)}
            </Link>
          ))}
        </nav>
        <div className="topbar__end">
          {connection?.mode === 'live' && (
            <Status tone={unreachable ? 'danger' : actor ? 'ok' : 'off'} className="topbar__conn">
              {unreachable ? t('shell.unreachable') : actor ? t('shell.live') : t('shell.signedOut')} · <Fig>{connection.gateway}</Fig>
            </Status>
          )}
          {connection?.mode === 'preview' && (
            <Status tone="warn" className="topbar__conn">
              {t('shell.preview')}
            </Status>
          )}
          {actor && (
            <span className="topbar__actor" title={t('shell.actorTitle')}>
              {actor}
            </span>
          )}
          {onSignOut && (
            <button type="button" className="btn btn--quiet" onClick={onSignOut}>
              {t('shell.signOut')}
            </button>
          )}
          <div className="lang" role="group" aria-label={t('shell.language')}>
            {LANGS.map((option) => (
              <button
                key={option.value}
                type="button"
                lang={option.value}
                aria-pressed={lang === option.value}
                title={option.name}
                onClick={() => setLang(option.value)}
              >
                {option.label}
              </button>
            ))}
          </div>
        </div>
      </div>
    </header>
  );
}

function SignIn({ gateway, error, busy, onSubmit }: { gateway: string; error: StringKey | null; busy: boolean; onSubmit: (token: string) => void }) {
  const { t } = useLocale();
  const [token, setToken] = useState('');
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (token.trim()) onSubmit(token.trim());
  };
  return (
    <main className="page page--narrow">
      <h1 className="page__title">{t('signin.title')}</h1>
      <form className="signin" onSubmit={submit}>
        <dl className="facts">
          <dt>{t('signin.gateway')}</dt>
          <dd>
            <Fig>{gateway}</Fig>
          </dd>
        </dl>
        <label className="field">
          <span className="label">{t('signin.token')}</span>
          <input className="input" type="password" name="token" autoComplete="off" autoFocus value={token} onChange={(event) => setToken(event.target.value)} />
        </label>
        <p className="signin__note">{t('signin.notice')}</p>
        {error && (
          <p role="alert">
            <Status tone="danger">{t(error)}</Status>
          </p>
        )}
        <div>
          <button type="submit" className="btn btn--primary" disabled={busy || !token.trim()}>
            {busy ? t('signin.checking') : t('signin.submit')}
          </button>
        </div>
      </form>
    </main>
  );
}

function Failed({ reason }: { reason: StringKey }) {
  const { t } = useLocale();
  return (
    <main className="page page--narrow">
      <h1 className="page__title">{t('shell.failedTitle')}</h1>
      <p role="alert">
        <Status tone="danger">{t(reason)}</Status>
      </p>
      <div>
        <button type="button" className="btn" onClick={() => window.location.reload()}>
          {t('common.retry')}
        </button>
      </div>
    </main>
  );
}

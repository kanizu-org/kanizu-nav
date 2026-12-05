'use client';

import Link from 'next/link';
import { usePathname } from 'next/navigation';
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from 'react';

import { configuredGatewayUrl, GatewayError, LiveGateway, type GatewayClient } from '@/lib/gateway';
import { PreviewGateway } from '@/lib/preview/client';
import type { Session } from '@/lib/types';

import { Dot, Icon } from './ui';

/** Where the operator token lives: this tab only, never the bundle, never `localStorage`. */
const TOKEN_KEY = 'stanavi.ops.token';

interface Toast {
  id: number;
  tone: 'ok' | 'danger';
  title: string;
  text?: string;
}

interface ConsoleContext {
  client: GatewayClient;
  session: Session;
  /** Bumped after every mutation; every poll refetches when it changes. */
  revision: number;
  refresh(): void;
  notify(tone: Toast['tone'], title: string, text?: string): void;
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

type Phase = { name: 'boot' } | { name: 'sign-in'; error: string | null; busy: boolean } | { name: 'ready'; client: GatewayClient; session: Session };

function readToken(): string | null {
  try {
    return sessionStorage.getItem(TOKEN_KEY);
  } catch {
    return null;
  }
}

function writeToken(token: string | null): void {
  try {
    if (token === null) sessionStorage.removeItem(TOKEN_KEY);
    else sessionStorage.setItem(TOKEN_KEY, token);
  } catch {
    // Storage is unavailable (private mode): the token lives for this page only.
  }
}

export function Shell({ children }: { children: ReactNode }) {
  const gatewayUrl = useMemo(configuredGatewayUrl, []);
  const [phase, setPhase] = useState<Phase>({ name: 'boot' });
  const [revision, setRevision] = useState(0);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [unreachable, setUnreachable] = useState(false);
  const nextToast = useRef(1);

  const connect = useCallback(
    async (token: string) => {
      if (!gatewayUrl) return;
      setPhase({ name: 'sign-in', error: null, busy: true });
      const client = new LiveGateway(gatewayUrl, token);
      try {
        const session = await client.session();
        writeToken(token);
        setPhase({ name: 'ready', client, session });
      } catch (error) {
        const rejected = error instanceof GatewayError && error.status === 401;
        if (rejected) writeToken(null);
        setPhase({
          name: 'sign-in',
          busy: false,
          error: rejected ? 'That operator token was not accepted.' : error instanceof Error ? error.message : 'The gateway could not be reached.',
        });
      }
    },
    [gatewayUrl],
  );

  useEffect(() => {
    if (!gatewayUrl) {
      const client = new PreviewGateway();
      void client.session().then((session) => setPhase({ name: 'ready', client, session }));
      return;
    }
    const token = readToken();
    if (token) void connect(token);
    else setPhase({ name: 'sign-in', error: null, busy: false });
  }, [gatewayUrl, connect]);

  const signOut = useCallback(() => {
    writeToken(null);
    setPhase({ name: 'sign-in', error: null, busy: false });
  }, []);

  const refresh = useCallback(() => setRevision((value) => value + 1), []);

  const notify = useCallback((tone: Toast['tone'], title: string, text?: string) => {
    const id = nextToast.current++;
    setToasts((current) => [...current.slice(-2), { id, tone, title, text }]);
    setTimeout(() => setToasts((current) => current.filter((toast) => toast.id !== id)), tone === 'danger' ? 9000 : 4500);
  }, []);

  const report = useCallback((error: unknown) => {
    if (error instanceof GatewayError && error.status === 401) {
      writeToken(null);
      setPhase({ name: 'sign-in', error: 'Your operator token is no longer accepted.', busy: false });
      return;
    }
    setUnreachable(error instanceof GatewayError && error.code === 'unreachable');
  }, []);

  const ready = phase.name === 'ready' ? phase : null;
  const context = useMemo<ConsoleContext | null>(
    () => (ready ? { client: ready.client, session: ready.session, revision, refresh, notify, report } : null),
    [ready, revision, refresh, notify, report],
  );

  return (
    <>
      <TopBar gatewayUrl={gatewayUrl} actor={ready?.session.actor ?? null} unreachable={unreachable} onSignOut={gatewayUrl && ready ? signOut : null} />
      {context ? (
        <Context.Provider value={context}>
          <main className="page">{children}</main>
        </Context.Provider>
      ) : phase.name === 'sign-in' && gatewayUrl ? (
        <SignIn gatewayUrl={gatewayUrl} error={phase.error} busy={phase.busy} onSubmit={connect} />
      ) : (
        <main className="page" aria-busy="true" />
      )}
      <div className="toasts" role="status" aria-live="polite">
        {toasts.map((toast) => (
          <div key={toast.id} className={`toast toast--${toast.tone}`}>
            <Icon name={toast.tone === 'ok' ? 'check' : 'alert'} size={18} />
            <div>
              <strong>{toast.title}</strong>
              {toast.text}
            </div>
          </div>
        ))}
      </div>
    </>
  );
}

const NAV = [
  { href: '/', label: 'Rollouts', icon: 'layers', match: (path: string) => path === '/' || path.startsWith('/stations') },
  { href: '/audit', label: 'Audit log', icon: 'list', match: (path: string) => path.startsWith('/audit') },
] as const;

function TopBar({
  gatewayUrl,
  actor,
  unreachable,
  onSignOut,
}: {
  gatewayUrl: string | null;
  actor: string | null;
  unreachable: boolean;
  onSignOut: (() => void) | null;
}) {
  const pathname = usePathname();
  const host = gatewayUrl?.replace(/^https?:\/\//, '');
  return (
    <header className="topbar">
      <div className="topbar__inner">
        <Link href="/" className="brand">
          <span className="brand__mark" aria-hidden="true">
            <svg viewBox="0 0 64 64" width="18" height="18">
              <path d="M14 14h36v8H22v10h28v18H14v-8h28v-2H14z" fill="currentColor" />
            </svg>
          </span>
          Sta.Navi
          <span className="brand__sub">Ops Console</span>
        </Link>
        <nav className="nav" aria-label="Sections">
          {NAV.map((item) => (
            <Link key={item.href} href={item.href} className="nav__link" aria-current={item.match(pathname) ? 'page' : undefined}>
              <Icon name={item.icon} />
              {item.label}
            </Link>
          ))}
        </nav>
        <div className="topbar__end">
          {gatewayUrl ? (
            <span className="chip" title={`nav-gateway at ${gatewayUrl}`}>
              <Dot tone={unreachable ? 'danger' : actor ? 'ok' : 'neutral'} />
              {unreachable ? 'Gateway unreachable' : 'Live'}
              <span className="mono">{host}</span>
            </span>
          ) : (
            <span className="chip" title="No gateway configured: running on a seeded, synthetic snapshot. Changes reset on reload.">
              <Dot tone="warn" />
              Seeded preview
            </span>
          )}
          {actor && (
            <span className="chip">
              <Icon name="user" size={14} />
              <span className="mono">{actor}</span>
            </span>
          )}
          {onSignOut && (
            <button type="button" className="btn btn--ghost btn--sm" onClick={onSignOut} aria-label="Sign out">
              <Icon name="logout" size={15} />
            </button>
          )}
        </div>
      </div>
    </header>
  );
}

function SignIn({ gatewayUrl, error, busy, onSubmit }: { gatewayUrl: string; error: string | null; busy: boolean; onSubmit: (token: string) => void }) {
  const [token, setToken] = useState('');
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (token.trim()) onSubmit(token.trim());
  };
  return (
    <main className="gatekeeper">
      <section className="card">
        <header className="card__head">
          <h1 className="card__title">
            <Icon name="shield" />
            Operator sign-in
          </h1>
        </header>
        <form className="card__body" onSubmit={submit}>
          <p className="muted">Every change you make is recorded in the audit log under the operator this token belongs to.</p>
          <label className="field">
            <span className="micro">Gateway</span>
            <span className="mono">{gatewayUrl}</span>
          </label>
          <label className="field">
            <span className="micro">Operator token</span>
            <input
              className="input mono"
              type="password"
              name="token"
              autoComplete="off"
              autoFocus
              value={token}
              onChange={(event) => setToken(event.target.value)}
              placeholder="Bearer token"
            />
          </label>
          {error && (
            <p className="note note--danger" role="alert">
              <Icon name="alert" />
              {error}
            </p>
          )}
          <button type="submit" className="btn btn--primary" disabled={busy || !token.trim()}>
            {busy ? 'Checking…' : 'Sign in'}
          </button>
        </form>
      </section>
    </main>
  );
}

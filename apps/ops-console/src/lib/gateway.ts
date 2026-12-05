import type {
  AlignmentReport,
  AlignmentView,
  AuditFilter,
  AuditPage,
  CdnDocument,
  ControlPoint,
  DrillState,
  EmergencyOverride,
  NewOverride,
  PublishReport,
  SavedAlignment,
  Session,
  StationDetail,
  StationsResponse,
  UpstreamFault,
} from './types';

/** An error the gateway reported: `{ "error": { "code", "message", "detail"? } }`. */
export class GatewayError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
    readonly detail?: unknown,
  ) {
    super(message);
  }

  /** The alignment report attached to an `alignment_gate_failed` refusal. */
  get report(): AlignmentReport | null {
    const report = (this.detail as { report?: AlignmentReport } | undefined)?.report;
    return report ?? null;
  }
}

/**
 * Everything the console asks of a gateway. Two implementations: the live
 * one over HTTP, and a seeded in-memory one for previewing with no server.
 */
export interface GatewayClient {
  readonly mode: 'live' | 'preview';
  /** Where the gateway is, for display; `null` in preview. */
  readonly origin: string | null;
  session(): Promise<Session>;
  stations(): Promise<StationsResponse>;
  station(id: string): Promise<StationDetail>;
  alignment(id: string): Promise<AlignmentView>;
  testAlignment(id: string, points: ControlPoint[]): Promise<AlignmentReport>;
  saveAlignment(id: string, points: ControlPoint[]): Promise<{ saved: SavedAlignment; report: AlignmentReport }>;
  overrides(id: string): Promise<EmergencyOverride[]>;
  createOverride(id: string, request: NewOverride): Promise<EmergencyOverride>;
  clearOverride(id: string, overrideId: string): Promise<EmergencyOverride>;
  publish(id: string): Promise<PublishReport>;
  audit(filter: AuditFilter): Promise<AuditPage>;
  /** The public, signed `catalog.json`; `null` before the first publish. */
  catalog(): Promise<CdnDocument | null>;
  /** The public `overlay.json` of one station, as clients fetch it. */
  overlay(id: string): Promise<CdnDocument | null>;
  /** Upstream fault injection; `null` when the gateway is not in demo mode. */
  drill(): Promise<DrillState | null>;
  setDrill(fault: UpstreamFault): Promise<DrillState>;
}

export class LiveGateway implements GatewayClient {
  readonly mode = 'live' as const;
  readonly origin: string;

  constructor(
    baseUrl: string,
    private readonly token: string,
  ) {
    this.origin = baseUrl.replace(/\/+$/, '');
  }

  private async admin<T>(method: string, path: string, body?: unknown): Promise<T> {
    let response: Response;
    try {
      response = await fetch(`${this.origin}/api/admin${path}`, {
        method,
        headers: { authorization: `Bearer ${this.token}`, ...(body === undefined ? {} : { 'content-type': 'application/json' }) },
        body: body === undefined ? undefined : JSON.stringify(body),
        cache: 'no-store',
      });
    } catch {
      throw new GatewayError(0, 'unreachable', `The gateway at ${this.origin} could not be reached.`);
    }
    const payload: unknown = await response.json().catch(() => null);
    if (!response.ok) {
      const error = (payload as { error?: { code?: string; message?: string; detail?: unknown } } | null)?.error;
      throw new GatewayError(response.status, error?.code ?? 'http_error', error?.message ?? `The gateway answered ${response.status}.`, error?.detail);
    }
    return payload as T;
  }

  private async cdn(path: string): Promise<CdnDocument | null> {
    let response: Response;
    try {
      response = await fetch(`${this.origin}/cdn/${path}`, { cache: 'no-store' });
    } catch {
      throw new GatewayError(0, 'unreachable', `The gateway at ${this.origin} could not be reached.`);
    }
    if (response.status === 404) return null;
    if (!response.ok) throw new GatewayError(response.status, 'http_error', `The gateway answered ${response.status}.`);
    return { text: await response.text(), etag: response.headers.get('etag'), cacheControl: response.headers.get('cache-control') };
  }

  session = () => this.admin<Session>('GET', '/session');
  stations = () => this.admin<StationsResponse>('GET', '/stations');
  station = (id: string) => this.admin<StationDetail>('GET', `/stations/${id}`);
  alignment = (id: string) => this.admin<AlignmentView>('GET', `/stations/${id}/alignment`);
  testAlignment = (id: string, points: ControlPoint[]) => this.admin<AlignmentReport>('POST', `/stations/${id}/alignment/test`, { control_points: points });
  saveAlignment = (id: string, points: ControlPoint[]) =>
    this.admin<{ saved: SavedAlignment; report: AlignmentReport }>('PUT', `/stations/${id}/alignment`, { control_points: points });
  overrides = async (id: string) => (await this.admin<{ overrides: EmergencyOverride[] }>('GET', `/stations/${id}/overrides`)).overrides;
  createOverride = (id: string, request: NewOverride) => this.admin<EmergencyOverride>('POST', `/stations/${id}/overrides`, request);
  clearOverride = (id: string, overrideId: string) => this.admin<EmergencyOverride>('DELETE', `/stations/${id}/overrides/${overrideId}`);
  publish = (id: string) => this.admin<PublishReport>('POST', `/stations/${id}/publish`);
  catalog = () => this.cdn('catalog.json');
  overlay = (id: string) => this.cdn(`stations/${id}/overlay.json`);

  audit(filter: AuditFilter): Promise<AuditPage> {
    const query = new URLSearchParams();
    for (const [key, value] of Object.entries(filter)) {
      if (value !== undefined && value !== '') query.set(key, String(value));
    }
    const suffix = query.size > 0 ? `?${query}` : '';
    return this.admin<AuditPage>('GET', `/audit${suffix}`);
  }

  async drill(): Promise<DrillState | null> {
    try {
      return await this.admin<DrillState>('GET', '/demo/upstream');
    } catch (error) {
      if (error instanceof GatewayError && error.status === 404) return null;
      throw error;
    }
  }

  setDrill = (fault: UpstreamFault) => this.admin<DrillState>('PUT', '/demo/upstream', { fault });
}

/** `NEXT_PUBLIC_GATEWAY_URL`, or `null` to run on the seeded preview. */
export function configuredGatewayUrl(): string | null {
  const url = process.env.NEXT_PUBLIC_GATEWAY_URL?.trim();
  return url ? url.replace(/\/+$/, '') : null;
}

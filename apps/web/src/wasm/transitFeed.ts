import type { KnzTransit } from '../../../../crates/knz-ffi/web/knz-web.js';
import type { CatalogCache, StationPackage, TransitKey, TransitLine } from '../knznav/cache.ts';
import { clock, gatewayText } from '../lib/clock.ts';

export interface TransitGateway { base: string; cache: CatalogCache }

/** Discovery is not authoritative. In particular it cannot supply URLs or keys. */
function lines(rows: TransitLine[]): TransitLine[] {
  if (!Array.isArray(rows)) throw new Error('Missing railways');
  return rows.map(({ slug, railway, service_dates, attribution_id }) => {
    if (typeof slug !== 'string' || !/^[a-zA-Z0-9_-]+$/.test(slug) || typeof railway !== 'string' || !railway
      || !Array.isArray(service_dates) || !service_dates.every(d => typeof d === 'string' && /^\d{4}-\d\d-\d\d$/.test(d))
      || typeof attribution_id !== 'string') throw new Error('Invalid transit line');
    return { slug, railway, service_dates, attribution_id };
  });
}

export interface Face { face_id: string; railway: string; station: string; rail_directions: string[]; level_id: string }
interface Network {
  railway: string;
  service_date: string;
  valid_until_unix_ms: number;
  source: { attribution_id: string };
  stations: { id: string }[];
  services: { direction: string; stops: [number, number | null, number | null][] }[];
}

/** One feed per pushed engine. Failed polls do not restamp or clear sightings:
 * KnzTransit ages the last accepted document on frames and journey ticks. */
export class TransitFeed {
  private gateway: TransitGateway;
  private engine: Pick<KnzTransit, 'call'>;
  private controller = new AbortController();
  private railways: TransitLine[] = [];
  private networks = new Map<string, Network>();
  private nextIndex = 0;
  private polling?: Promise<void>;

  constructor(gateway: TransitGateway, engine: Pick<KnzTransit, 'call'>) {
    this.gateway = gateway;
    this.engine = engine;
  }

  dispose() { this.controller.abort(); }

  private get(path: string) {
    const signal = AbortSignal.any([this.controller.signal, AbortSignal.timeout(10_000)]);
    return gatewayText(this.gateway.base + path, signal);
  }

  private async discover() {
    const { cache, base } = this.gateway;
    try {
      const index = JSON.parse(await this.get('index.json'));
      if (index.schema !== 'transit-index.v1') throw new Error('Unsupported transit index');
      this.railways = lines(index.railways);
      this.nextIndex = performance.now() + 300_000;
      await cache.transitIndex(base, this.railways);
    } catch {
      this.controller.signal.throwIfAborted();
      if (!this.railways.length) this.railways = lines(await cache.transitIndex(base) ?? []);
      this.nextIndex = performance.now() + 30_000;
    }
  }

  private async signed(key: TransitKey, path: string) {
    const { cache } = this.gateway;
    // Only transport failures may fall back to a reverified cached envelope.
    const envelope = await this.get(path).catch(() => undefined);
    this.controller.signal.throwIfAborted();
    const doc = await cache.transit(key, envelope);
    this.controller.signal.throwIfAborted();
    return doc;
  }

  async calibration(pkg: Pick<StationPackage, 'stationId' | 'sha256'>) {
    const doc = await this.signed(pkg, `calibration/${pkg.sha256}.json`);
    if (!doc) throw new Error('Calibration unavailable');
    const accepted: string[] = JSON.parse(this.engine.call('transit.load', JSON.stringify(doc))).faces;
    return (doc.faces as Face[]).filter(f => accepted.includes(f.face_id));
  }

  private async network(line: TransitLine, serviceDate: string) {
    const key = `${line.railway}/${serviceDate}`;
    const held = this.networks.get(key);
    if (held && held.valid_until_unix_ms > clock.now()) return;
    this.networks.delete(key);
    const doc = await this.signed({ railway: line.railway, serviceDate }, `network/${line.slug}/${serviceDate}.json`);
    if (!doc) return;
    this.engine.call('transit.load', JSON.stringify(doc));
    this.networks.set(key, doc as unknown as Network);
  }

  private async live(line: TransitLine) {
    const text = await this.get(`live/${line.slug}.json`);
    this.controller.signal.throwIfAborted();
    if (JSON.parse(text).railway !== line.railway) throw new Error('Wrong live railway');
    this.engine.call('transit.push_live', text);
  }

  poll() {
    return this.polling ??= this.refresh().finally(() => { this.polling = undefined; });
  }

  private async refresh() {
    if (performance.now() >= this.nextIndex) await this.discover();
    this.controller.signal.throwIfAborted();
    // A broken service date or railway must not interrupt the other feeds.
    await Promise.allSettled(this.railways.flatMap(line => [
      this.live(line), ...line.service_dates.map(date => this.network(line, date)),
    ]));
  }

  attribution(railway: string) {
    for (const doc of this.networks.values()) {
      if (doc.railway === railway && doc.valid_until_unix_ms > clock.now()) return doc.source.attribution_id;
    }
    return this.railways.find(line => line.railway === railway)?.attribution_id;
  }

  /** Resolve the rail direction from the signed stop order, not array order
   * in a calibration. The engine decides which services are actually offered. */
  connection(from: Face[], to: Face[]) {
    for (const doc of this.networks.values()) {
      if (doc.valid_until_unix_ms <= clock.now()) continue;
      for (const a of from) for (const b of to) {
        if (doc.railway !== a.railway || doc.railway !== b.railway) continue;
        const service = doc.services.find(({ direction, stops }) => {
          if (!a.rail_directions.includes(direction) || !b.rail_directions.includes(direction)) return false;
          const start = stops.findIndex(([i]) => doc.stations[i].id === a.station);
          return start >= 0 && stops.some(([i], pos) => pos > start && doc.stations[i].id === b.station);
        });
        if (service) return { a, b, direction: service.direction };
      }
    }
    throw new Error('No direct service');
  }
}

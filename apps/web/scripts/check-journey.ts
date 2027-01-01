import assert from 'node:assert/strict';
import { drive, type Command } from '../src/wasm/transit.ts';

const ran: number[] = [];
const replies: Record<string, unknown>[] = [];
let revision = 1;
const command = (id: number): Command => ({ id, revision, target: 'host', method: 'notify', payload: {} });
const engine = {
  call(method: string, payload: string) {
    const p = JSON.parse(payload);
    if (method === 'journey.event') return JSON.stringify([command(1), command(2)]);
    if (method === 'journey.restore') {
      assert.equal(p.snapshot.phase, 'riding');
      revision++;
      return JSON.stringify([command(4)]);
    }
    assert.equal(method, 'journey.reply');
    if (p.revision !== revision) return '[]';
    replies.push(p);
    return JSON.stringify(p.id === 1 ? [command(3)] : []);
  },
};
const run = async (c: Command) => {
  ran.push(c.id);
  if (c.id === 2) throw new Error('no_route: refused');
  if (c.id === 3) await drive(engine, 'journey.restore', { snapshot: { phase: 'riding' } }, run);
  return { ok: true };
};
await drive(engine, 'journey.event', { kind: 'tick' }, run);
assert.deepEqual(ran, [1, 2, 3, 4]);
assert.deepEqual(
  replies.map((r) => r.id),
  [1, 2, 4],
);
assert.deepEqual(replies[1].error, { code: 'no_route', message: 'refused' });
assert.equal(replies[2].revision, 2);
console.log('check-journey: FIFO, errors, late replies and restore OK');

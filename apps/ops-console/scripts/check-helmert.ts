// Holds the TypeScript Helmert solver to the gateway's: for every station in
// the preview seed, solving the saved control points here must reproduce the
// report the Rust solver produced, to well under a millimetre.
//
//   npm run test:helmert

import { readFileSync } from 'node:fs';

import { evaluate, RMS_GATE_M } from '../src/lib/helmert.ts';
import type { AlignmentView, StationDetail } from '../src/lib/types.ts';

const seed = JSON.parse(readFileSync(new URL('../src/lib/preview/seed.json', import.meta.url), 'utf8')) as {
  details: Record<string, StationDetail>;
  alignments: Record<string, AlignmentView>;
};

const TOLERANCE_M = 1e-6;
let checked = 0;
const fail = (message: string): never => {
  console.error(`FAIL ${message}`);
  process.exit(1);
};
const close = (what: string, got: number, want: number, tolerance = TOLERANCE_M) => {
  if (!(Math.abs(got - want) <= tolerance)) fail(`${what}: got ${got}, the gateway has ${want}`);
  checked += 1;
};

for (const [id, view] of Object.entries(seed.alignments)) {
  const anchor = seed.details[id]?.station.package?.anchor;
  if (!anchor || !view.saved || !view.report) fail(`${id}: the seed has no saved alignment`);
  const theirs = view.report!;
  const ours = evaluate(anchor!, view.saved!.control_points);

  close(`${id} rms`, ours.rms_m, theirs.rms_m);
  close(`${id} max residual`, ours.max_residual_m, theirs.max_residual_m);
  close(`${id} tx`, ours.params.tx_m, theirs.params.tx_m);
  close(`${id} ty`, ours.params.ty_m, theirs.params.ty_m);
  close(`${id} scale`, ours.params.scale, theirs.params.scale, 1e-9);
  close(`${id} rotation`, ours.params.rotation_rad, theirs.params.rotation_rad, 1e-9);
  if (ours.passes_gate !== theirs.passes_gate || ours.used_points !== theirs.used_points) fail(`${id}: gate verdicts differ`);
  theirs.points.forEach((point, index) => {
    const mine = ours.points[index]!;
    close(`${id} ${point.id} east`, mine.residual.east_m, point.residual.east_m);
    close(`${id} ${point.id} north`, mine.residual.north_m, point.residual.north_m);
    close(`${id} ${point.id} source east`, mine.source_enu[0], point.source_enu[0]);
    close(`${id} ${point.id} target north`, mine.target_enu[1], point.target_enu[1]);
  });

  // The gate itself: switching every recorded point on must agree with the gateway's verdict logic.
  const all = evaluate(
    anchor!,
    view.saved!.control_points.map((point) => ({ ...point, enabled: true })),
  );
  if (all.passes_gate !== all.rms_m < RMS_GATE_M) fail(`${id}: the gate is not strict`);
  console.log(
    `ok   ${id}: rms ${ours.rms_m.toFixed(4)} m (${ours.used_points} points), all points on → ${all.rms_m.toFixed(3)} m ${all.passes_gate ? 'PASS' : 'FAIL'}`,
  );
}
if (checked === 0) fail('nothing was checked');
console.log(`${checked} values match the gateway's solver to ${TOLERANCE_M} m`);

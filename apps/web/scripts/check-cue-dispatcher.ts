import {
  CueDispatcher,
  cueAnnouncePriority,
  hapticVibrationPattern,
  resolveEffectiveHaptic,
  resolveVoiceMode,
  vibrateCue,
  voiceLocale,
  type HapticKind,
} from '../src/state/cueDispatcher.ts';
import { clearCueAnnouncement, getCueAnnouncement, initVoicePref, setRustNavState } from '../src/state/nav.ts';
import type { RustNavCue, RustNavState } from '../src/wasm/types.ts';
import { strict as assert } from 'node:assert';

function makeCue(seq: number, overrides: Partial<RustNavCue> = {}): RustNavCue {
  return {
    cue_seq: seq,
    kind: 'act',
    haptic: 'double',
    voice_level: 'alerts',
    timestamp_ms: Date.now(),
    spoken: { text: `Cue ${seq}`, lang: 'ja' },
    ...overrides,
  };
}

// --- Deduplication by cue_seq ---
{
  const d = new CueDispatcher();
  const cue = makeCue(1);
  const r1 = d.dispatch([cue], 0, 'full');
  assert.equal(r1.length, 1, 'first dispatch should produce 1 action');
  assert.equal(r1[0].speak, true);
  const r2 = d.dispatch([cue], 0, 'full');
  assert.equal(r2.length, 0, 'duplicate cue_seq should be suppressed');
}

// --- expires_at_m expiry ---
{
  const d = new CueDispatcher();
  const cue = makeCue(10, { expires_at_m: 50.0 });
  const r = d.dispatch([cue], 60.0, 'full');
  assert.equal(r.length, 0, 'expired cue should be dropped');
}

{
  const d = new CueDispatcher();
  const cue = makeCue(11, { expires_at_m: 100.0 });
  const r = d.dispatch([cue], 50.0, 'full');
  assert.equal(r.length, 1, 'non-expired cue should be delivered');
  assert.equal(r[0].speak, true);
}

// --- Voice mode filtering ---
{
  const d = new CueDispatcher();
  const r = d.dispatch([makeCue(20)], 0, 'off');
  assert.equal(r.length, 1);
  assert.equal(r[0].speak, false, 'muted voice should produce no speech');
  assert.equal(r[0].haptic, 'double', 'haptic still fires when muted');
}

{
  const d = new CueDispatcher();
  const fullCue = makeCue(30, { voice_level: 'full' });
  const r = d.dispatch([fullCue], 0, 'alerts');
  assert.equal(r.length, 1);
  assert.equal(r[0].speak, false, 'full-level cue should be suppressed in alerts mode');
}

{
  const d = new CueDispatcher();
  const alertCue = makeCue(31, { voice_level: 'alerts' });
  const r = d.dispatch([alertCue], 0, 'alerts');
  assert.equal(r.length, 1);
  assert.equal(r[0].speak, true, 'alert-level cue should pass in alerts mode');
}

// --- resolveVoiceMode ---
assert.equal(resolveVoiceMode('off'), 'mute');
assert.equal(resolveVoiceMode('alerts'), 'alerts');
assert.equal(resolveVoiceMode('full'), 'full');

// --- No spoken field produces no speech ---
{
  const d = new CueDispatcher();
  const cue = makeCue(50, { spoken: undefined });
  const r = d.dispatch([cue], 0, 'full');
  assert.equal(r.length, 1);
  assert.equal(r[0].speak, false, 'cue without spoken text should not speak');
}

// --- BCP-47 locale mapping ---
assert.equal(voiceLocale('ja'), 'ja-JP');
assert.equal(voiceLocale('en'), 'en-US');
assert.equal(voiceLocale('zh-Hant'), 'zh-TW');
assert.equal(voiceLocale('zh-Hans'), 'zh-CN');
assert.equal(voiceLocale('ko'), 'ko-KR');
assert.equal(voiceLocale('fr'), 'fr');

// --- Reset clears seen set ---
{
  const d = new CueDispatcher();
  const cue = makeCue(60);
  d.dispatch([cue], 0, 'full');
  d.reset();
  const r = d.dispatch([cue], 0, 'full');
  assert.equal(r.length, 1, 'after reset, same cue_seq should fire again');
  assert.equal(r[0].speak, true);
}

// --- StepFreeBlocked cue passes in alerts mode ---
{
  const d = new CueDispatcher();
  const cue = makeCue(70, { kind: 'step_free_blocked', haptic: 'step_free_blocked', voice_level: 'alerts' });
  const r = d.dispatch([cue], 0, 'alerts');
  assert.equal(r.length, 1);
  assert.equal(r[0].speak, true, 'StepFreeBlocked alert cue should pass in alerts mode');
  assert.equal(r[0].haptic, 'step_free_blocked');
}

// --- Prepare haptic is off by default and ticks when prepareTick is true ---
{
  const d = new CueDispatcher();
  const rustPrepare = makeCue(80, { kind: 'prepare', haptic: undefined, voice_level: 'full' });
  const offRes = d.dispatch([rustPrepare], 0, 'full', false);
  assert.equal(offRes.length, 1);
  assert.equal(offRes[0].haptic, null, 'Prepare cue should not emit tick when prepareTick=false');

  const d2 = new CueDispatcher();
  const onRes = d2.dispatch([rustPrepare], 0, 'full', true);
  assert.equal(onRes.length, 1);
  assert.equal(onRes[0].haptic, 'tick', 'Prepare cue should emit tick when prepareTick=true');

  // Even if a fixture carries haptic: 'tick' on Prepare, prepareTick=false suppresses it.
  assert.equal(resolveEffectiveHaptic({ kind: 'prepare', haptic: 'tick' }, false), null);
}

// --- RouteUpdated tick haptic MUST NEVER be suppressed when prepareTick=false ---
{
  const d = new CueDispatcher();
  const routeUpdated = makeCue(81, { kind: 'route_updated', haptic: 'tick', voice_level: 'alerts' });
  const r = d.dispatch([routeUpdated], 0, 'alerts', false);
  assert.equal(r.length, 1);
  assert.equal(r[0].haptic, 'tick', 'RouteUpdated tick must still fire when prepareTick=false');
  assert.equal(r[0].speak, true);
}

// --- Imminent tick haptic keeps its tick when prepareTick=false ---
{
  const d = new CueDispatcher();
  const imminent = makeCue(82, { kind: 'imminent', haptic: 'tick', voice_level: 'full' });
  const r = d.dispatch([imminent], 0, 'full', false);
  assert.equal(r.length, 1);
  assert.equal(r[0].haptic, 'tick', 'Imminent tick must stay intact');
}

// --- Multiple cues in one batch, only new seqs delivered ---
{
  const d = new CueDispatcher();
  const c1 = makeCue(90);
  const c2 = makeCue(91);
  const c3 = makeCue(92);
  d.dispatch([c1], 0, 'full');
  const r = d.dispatch([c1, c2, c3], 0, 'full');
  assert.equal(r.length, 2, 'only new cue_seqs should produce actions');
}

const urgentKinds = ['act', 'off_route', 'wrong_floor', 'wrong_way', 'wrong_stop', 'arrived', 'step_free_blocked'] as const;
const politeKinds = ['prepare', 'imminent', 'route_updated'] as const;

// --- Voice set to alerts: an ordinary cue isn't spoken and is announced once in the polite area ---
{
  const d = new CueDispatcher();
  const cue = makeCue(100, { kind: 'prepare', voice_level: 'full' });
  const r = d.dispatch([cue], 0, 'alerts');
  assert.equal(r.length, 1);
  assert.equal(r[0].speak, false);
  assert.equal(r[0].announce, 'polite', 'an ordinary cue should be announced in alerts mode');
  assert.equal(r[0].text, 'Cue 100');
  assert.equal(d.dispatch([cue], 0, 'alerts').length, 0, 'a repeated cue must not be announced again');

  const textless = d.dispatch(
    [
      makeCue(101, { voice_level: 'full', spoken: undefined }),
      makeCue(102, { voice_level: 'full', spoken: { text: '', lang: 'ja' } }),
    ],
    0,
    'alerts',
  );
  assert.deepEqual(textless.map((a) => a.announce), [null, null], 'a cue without text must not be announced');
}

// --- Voice set to alerts or full: a cue that the app speaks isn't announced ---
{
  const alerts = new CueDispatcher().dispatch([makeCue(110)], 0, 'alerts');
  assert.deepEqual([alerts[0].speak, alerts[0].announce], [true, null]);
  const full = new CueDispatcher().dispatch([makeCue(111), makeCue(112, { kind: 'imminent', voice_level: 'full' })], 0, 'full');
  assert.deepEqual(full.map((a) => [a.speak, a.announce]), [[true, null], [true, null]]);
}

// --- No speechSynthesis: every cue with text is announced exactly once, and urgent kinds are assertive ---
for (const voicePref of ['alerts', 'full'] as const) {
  const d = new CueDispatcher();
  let seq = 120;
  const cues = [
    ...urgentKinds.map((kind) => makeCue(seq++, { kind, voice_level: 'alerts' })),
    ...politeKinds.map((kind) => makeCue(seq++, { kind, voice_level: 'full' })),
  ];
  const actions = d.dispatch(cues, 0, voicePref, false, false);
  assert.equal(actions.length, cues.length, 'every cue should produce 1 action');
  for (let i = 0; i < actions.length; i++) {
    const expected = i < urgentKinds.length ? 'assertive' : 'polite';
    assert.equal(actions[i].speak, false, 'nothing can be spoken without speechSynthesis');
    assert.equal(actions[i].announce, expected, `cue kind ${cues[i].kind} should announce ${expected}`);
  }
  assert.equal(d.dispatch(cues, 0, voicePref, false, false).length, 0, 'repeated cues must not be announced again');
}

// --- Voice off: the dispatcher announces nothing, because NavBanner announces the banner itself ---
for (const canSpeak of [true, false]) {
  const d = new CueDispatcher();
  const r = d.dispatch([makeCue(200), makeCue(201, { kind: 'prepare', voice_level: 'full' })], 0, 'off', false, canSpeak);
  assert.deepEqual(r.map((a) => [a.speak, a.announce]), [[false, null], [false, null]]);
}

// --- setRustNavState finds out for itself whether the browser can speak ---
{
  const spoken: string[] = [];
  const g = globalThis as Record<string, unknown>;
  const navWith = (cue: RustNavCue) => ({ cues: [cue], progress_m: 0 }) as unknown as RustNavState;
  initVoicePref(() => 'full');
  try {
    setRustNavState(navWith(makeCue(210)));
    assert.deepEqual([getCueAnnouncement()?.text, getCueAnnouncement()?.priority], ['Cue 210', 'assertive']);

    // Two cues in one update: neither pushes the other out.
    setRustNavState({ ...navWith(makeCue(220)), cues: [makeCue(220), makeCue(221, { kind: 'prepare', voice_level: 'full' })] });
    assert.deepEqual([getCueAnnouncement()?.text, getCueAnnouncement()?.priority], ['Cue 220 · Cue 221', 'assertive']);
    clearCueAnnouncement();
    setRustNavState(navWith(makeCue(222)));

    g.SpeechSynthesisUtterance = class {
      text: string;
      constructor(text: string) {
        this.text = text;
      }
    };
    g.window = { speechSynthesis: { cancel() {}, speak: (u: { text: string }) => spoken.push(u.text) } };
    setRustNavState(navWith(makeCue(211)));
    assert.deepEqual(spoken, ['Cue 211']);
    assert.equal(getCueAnnouncement()?.text, 'Cue 222', 'a spoken cue must not be announced as well');
  } finally {
    delete g.window;
    delete g.SpeechSynthesisUtterance;
  }
}

assert.equal(cueAnnouncePriority('act'), 'assertive');
assert.equal(cueAnnouncePriority('off_route'), 'assertive');
assert.equal(cueAnnouncePriority('wrong_floor'), 'assertive');
assert.equal(cueAnnouncePriority('wrong_way'), 'assertive');
assert.equal(cueAnnouncePriority('wrong_stop'), 'assertive');
assert.equal(cueAnnouncePriority('arrived'), 'assertive');
assert.equal(cueAnnouncePriority('prepare'), 'polite');
assert.equal(cueAnnouncePriority('imminent'), 'polite');

// --- Directional haptic vocabulary passes through CueDispatcher with distinct vibration patterns ---
{
  const d = new CueDispatcher();
  const kinds: HapticKind[] = [
    'tick',
    'double',
    'warning',
    'success',
    'step_free_blocked',
    'turn_left',
    'turn_right',
    'off_route',
    'wrong_floor',
    'arrival',
  ];
  const cues = kinds.map((haptic, idx) =>
    makeCue(300 + idx, {
      kind: haptic === 'off_route' || haptic === 'wrong_floor' ? haptic : haptic === 'arrival' ? 'arrived' : 'act',
      haptic,
    }),
  );
  const actions = d.dispatch(cues, 0, 'off');
  assert.equal(actions.length, kinds.length);
  for (let i = 0; i < kinds.length; i++) {
    assert.equal(actions[i].haptic, kinds[i]);
    const pat = hapticVibrationPattern(kinds[i]);
    assert.ok(pat && pat.length > 0 && pat.every((ms) => ms > 0), `expected positive vibration pattern for ${kinds[i]}`);
  }
  assert.notDeepEqual(hapticVibrationPattern('turn_left'), hapticVibrationPattern('turn_right'));
  assert.deepEqual(hapticVibrationPattern('off_route'), [350]);
  assert.equal(vibrateCue(null), false);
}

console.log('OK: all cue dispatcher tests passed');

import { CueDispatcher, voiceLocale } from '../src/state/cueDispatcher.ts';
import type { RustNavCue } from '../src/wasm/types.ts';
import { strict as assert } from 'node:assert';

function makeCue(seq: number, overrides: Partial<RustNavCue> = {}): RustNavCue {
  return {
    cue_seq: seq,
    kind: 'act',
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
  const r1 = d.dispatch([cue], 0, 'full', 'full');
  assert.equal(r1.length, 1, 'first dispatch should produce 1 action');
  const r2 = d.dispatch([cue], 0, 'full', 'full');
  assert.equal(r2.length, 0, 'duplicate cue_seq should be suppressed');
}

// --- expires_at_m expiry ---
{
  const d = new CueDispatcher();
  const cue = makeCue(10, { expires_at_m: 50.0 });
  const r = d.dispatch([cue], 60.0, 'full', 'full');
  assert.equal(r.length, 0, 'expired cue should be dropped');
}

{
  const d = new CueDispatcher();
  const cue = makeCue(11, { expires_at_m: 100.0 });
  const r = d.dispatch([cue], 50.0, 'full', 'full');
  assert.equal(r.length, 1, 'non-expired cue should be delivered');
}

// --- Voice mode filtering ---
{
  const d = new CueDispatcher();
  const r = d.dispatch([makeCue(20)], 0, 'mute', 'off');
  assert.equal(r.length, 0, 'muted voice should produce no speech');
}

{
  const d = new CueDispatcher();
  const fullCue = makeCue(30, { voice_level: 'full' });
  const r = d.dispatch([fullCue], 0, 'alerts', 'alerts');
  assert.equal(r.length, 0, 'full-level cue should be suppressed in alerts mode');
}

{
  const d = new CueDispatcher();
  const alertCue = makeCue(31, { voice_level: 'alerts' });
  const r = d.dispatch([alertCue], 0, 'alerts', 'alerts');
  assert.equal(r.length, 1, 'alert-level cue should pass in alerts mode');
}

// --- Preference overrides Rust mode ---
{
  const d = new CueDispatcher();
  const r = d.dispatch([makeCue(40)], 0, 'full', 'off');
  assert.equal(r.length, 0, 'pref=off should mute even if Rust says full');
}

// --- No spoken field produces no action ---
{
  const d = new CueDispatcher();
  const cue = makeCue(50, { spoken: undefined });
  const r = d.dispatch([cue], 0, 'full', 'full');
  assert.equal(r.length, 0, 'cue without spoken text should produce no action');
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
  d.dispatch([cue], 0, 'full', 'full');
  d.reset();
  const r = d.dispatch([cue], 0, 'full', 'full');
  assert.equal(r.length, 1, 'after reset, same cue_seq should fire again');
}

// --- StepFreeBlocked cue passes in alerts mode ---
{
  const d = new CueDispatcher();
  const cue = makeCue(70, { kind: 'step_free_blocked', haptic: 'step_free_blocked', voice_level: 'alerts' });
  const r = d.dispatch([cue], 0, 'alerts', 'alerts');
  assert.equal(r.length, 1, 'StepFreeBlocked alert cue should pass in alerts mode');
}

// --- Finger-on-screen: haptics are web no-op but CueDispatcher speech still fires (suppression is UI-side) ---
{
  const d = new CueDispatcher();
  const cue = makeCue(80);
  const r = d.dispatch([cue], 0, 'full', 'full');
  assert.equal(r.length, 1, 'CueDispatcher does not suppress based on pointer state (that is UI-layer)');
}

// --- Multiple cues in one batch, only new seqs delivered ---
{
  const d = new CueDispatcher();
  const c1 = makeCue(90);
  const c2 = makeCue(91);
  const c3 = makeCue(92);
  d.dispatch([c1], 0, 'full', 'full');
  const r = d.dispatch([c1, c2, c3], 0, 'full', 'full');
  assert.equal(r.length, 2, 'only new cue_seqs should produce actions');
}

console.log('OK: all cue dispatcher tests passed');

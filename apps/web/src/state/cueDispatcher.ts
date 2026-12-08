import type { RustNavCue, RustVoiceMode } from '../wasm/types.ts';

export type VoicePreference = 'off' | 'alerts' | 'full';
export type HapticKind = NonNullable<RustNavCue['haptic']>;
export type AnnouncePriority = 'assertive' | 'polite';

export interface CueAction {
  speak: boolean;
  announce: AnnouncePriority | null;
  text: string;
  lang: string;
  haptic: HapticKind | null;
}

const ASSERTIVE_CUE_KINDS = new Set<string>([
  'act',
  'off_route',
  'wrong_floor',
  'wrong_way',
  'wrong_stop',
  'arrived',
  'step_free_blocked',
]);

export function cueAnnouncePriority(kind: RustNavCue['kind']): AnnouncePriority {
  return ASSERTIVE_CUE_KINDS.has(kind) ? 'assertive' : 'polite';
}

export class CueDispatcher {
  private seen = new Set<number>();

  reset(): void {
    this.seen.clear();
  }

  dispatch(
    cues: readonly RustNavCue[],
    progressM: number,
    voicePref: VoicePreference,
    prepareTick = false,
    screenReaderActive = false,
  ): CueAction[] {
    const effectiveMode = resolveVoiceMode(voicePref);
    const actions: CueAction[] = [];

    for (const cue of cues) {
      if (this.seen.has(cue.cue_seq)) continue;
      this.seen.add(cue.cue_seq);

      if (cue.expires_at_m != null && progressM > cue.expires_at_m) continue;

      let shouldSpeak = false;
      if (effectiveMode === 'full') {
        shouldSpeak = true;
      } else if (effectiveMode === 'alerts') {
        shouldSpeak = cue.voice_level === 'alerts';
      }

      const hasContent = shouldSpeak && cue.spoken != null;
      const speak = hasContent && !screenReaderActive;
      const announce: AnnouncePriority | null = hasContent && screenReaderActive ? cueAnnouncePriority(cue.kind) : null;
      const haptic = resolveEffectiveHaptic(cue, prepareTick);

      actions.push({
        speak,
        announce,
        text: cue.spoken?.text ?? '',
        lang: cue.spoken?.lang ?? 'ja',
        haptic,
      });
    }

    return actions;
  }
}

export function resolveVoiceMode(pref: VoicePreference): RustVoiceMode {
  if (pref === 'off') return 'mute';
  if (pref === 'alerts') return 'alerts';
  return 'full';
}

export function resolveEffectiveHaptic(cue: Pick<RustNavCue, 'kind' | 'haptic'>, prepareTick: boolean): HapticKind | null {
  if (cue.kind === 'prepare') {
    return prepareTick ? (cue.haptic ?? 'tick') : null;
  }
  return cue.haptic ?? null;
}

const BCP47_MAP: Record<string, string> = {
  ja: 'ja-JP',
  en: 'en-US',
  'zh-Hant': 'zh-TW',
  'zh-Hans': 'zh-CN',
  ko: 'ko-KR',
};

export function voiceLocale(lang: string): string {
  return BCP47_MAP[lang] ?? lang;
}

export function speakCue(text: string, lang: string): void {
  if (typeof window === 'undefined' || !window.speechSynthesis) return;
  cancelSpeech();
  const utterance = new SpeechSynthesisUtterance(text);
  utterance.lang = voiceLocale(lang);
  utterance.rate = 1.0;
  window.speechSynthesis.speak(utterance);
}

export function cancelSpeech(): void {
  if (typeof window === 'undefined' || !window.speechSynthesis) return;
  window.speechSynthesis.cancel();
}

const WEB_HAPTIC_PATTERNS: Readonly<Record<HapticKind, readonly number[]>> = {
  tick: [40],
  double: [50, 80, 50],
  warning: [100, 60, 100, 60, 100],
  success: [110],
  step_free_blocked: [150, 100, 150, 100, 200],
  // Apple Watch-inspired pocket rhythms matching iOS CoreHaptics and Android VibrationEffect.Composition:
  // turn_right: three crisp even taps; turn_left: two paired double-taps.
  turn_right: [50, 110, 50, 110, 50],
  turn_left: [50, 65, 50, 180, 50, 65, 50],
  off_route: [350],
  wrong_floor: [140, 100, 80],
  arrival: [50, 80, 130],
};

export function hapticVibrationPattern(kind: HapticKind): readonly number[] | null {
  return WEB_HAPTIC_PATTERNS[kind] ?? null;
}

export function vibrateCue(kind: HapticKind | null | undefined): boolean {
  if (!kind) return false;
  if (typeof navigator === 'undefined' || typeof navigator.vibrate !== 'function') return false;
  const pattern = hapticVibrationPattern(kind);
  if (!pattern) return false;
  try {
    return navigator.vibrate([...pattern]);
  } catch {
    return false;
  }
}

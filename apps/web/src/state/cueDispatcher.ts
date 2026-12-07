import type { RustNavCue, RustVoiceMode } from '../wasm/types.ts';

export type VoicePreference = 'off' | 'alerts' | 'full';
export type HapticKind = NonNullable<RustNavCue['haptic']>;

export interface CueAction {
  speak: boolean;
  text: string;
  lang: string;
  haptic: HapticKind | null;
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
      const haptic = resolveEffectiveHaptic(cue, prepareTick);

      actions.push({
        speak: hasContent,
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

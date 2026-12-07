import type { RustNavCue, RustVoiceMode } from '../wasm/types.ts';

export type VoicePreference = 'off' | 'alerts' | 'full';

export interface CueAction {
  speak: boolean;
  text: string;
  lang: string;
}

export class CueDispatcher {
  private seen = new Set<number>();

  reset(): void {
    this.seen.clear();
  }

  dispatch(
    cues: readonly RustNavCue[],
    progressM: number,
    voiceMode: RustVoiceMode,
    voicePref: VoicePreference,
  ): CueAction[] {
    const effectiveMode = resolveVoiceMode(voiceMode, voicePref);
    const actions: CueAction[] = [];

    for (const cue of cues) {
      if (this.seen.has(cue.cue_seq)) continue;
      this.seen.add(cue.cue_seq);

      if (cue.expires_at_m != null && progressM > cue.expires_at_m) continue;

      if (effectiveMode === 'mute') continue;
      if (effectiveMode === 'alerts' && cue.voice_level === 'full') continue;

      if (cue.spoken) {
        actions.push({ speak: true, text: cue.spoken.text, lang: cue.spoken.lang });
      }
    }

    return actions;
  }
}

function resolveVoiceMode(rustMode: RustVoiceMode, pref: VoicePreference): RustVoiceMode {
  if (pref === 'off') return 'mute';
  if (pref === 'alerts') return 'alerts';
  if (pref === 'full') return 'full';
  return rustMode;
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

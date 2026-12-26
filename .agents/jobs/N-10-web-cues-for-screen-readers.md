---
id: N-10
title: The web app passes on every cue that it doesn't speak itself
status: claimed
waits_on:
agent: Claude (2026-12-26T07:35Z)
---

# N-10: The web app passes on every cue that it doesn't speak itself

## Why

The web app has hidden text areas that a screen reader reads out during guidance. With voice set to alerts, the app speaks only the alerts and drops the other cues, so someone with a screen reader misses the ordinary turns. Where the browser can't speak at all, the alerts are lost too. Checked at `cc34f6e` by reading the code.

- `CueDispatcher.dispatch` in `apps/web/src/state/cueDispatcher.ts` announces a cue only when `screenReaderActive` is true.
- Its one caller, `setRustNavState` in `apps/web/src/state/nav.ts`, never passes that value, and a web page can't find out whether a screen reader is running.
- With voice off, `TopBar.tsx` puts the banner's text in the hidden area itself, so that case works.

## Do

1. In `cueDispatcher.ts`, announce every cue that has text and that the app doesn't speak itself. That covers the ordinary cues with voice set to alerts, and every cue where the browser has no `speechSynthesis`.
2. Take the `screenReaderActive` argument out, because nothing can set it. The dispatcher needs to know whether the browser can speak, so pass that in from `nav.ts`, where tests can set it.
3. Keep today's split: urgent kinds go to the assertive area and the rest to the polite one.

## Leave alone

- What the app speaks aloud. A cue is either spoken or announced, never both, so that two voices don't talk at once.
- Voice off. `TopBar.tsx` already handles it, and an announcement on top would be read twice.
- Vibration, and which cues are left out because they repeat or have expired.
- The Android and iOS apps, which can ask the system whether a screen reader is on.

## Done when

- With voice set to alerts, an ordinary cue isn't spoken and is announced once in the polite area.
- With voice set to alerts or full, a cue that the app speaks isn't announced.
- Without `speechSynthesis`, every cue with text is announced, and urgent ones go to the assertive area.
- With voice off, the dispatcher announces nothing.
- `check-cue-dispatcher.ts` tests all four. Tests that pass `screenReaderActive` are the only ones that change.

## Checks

```sh
cd apps/web && npm ci && npm run build:wasm && npm test && npm run test:routing && npm run build
```

Also run the demo walk with voice set to alerts and watch the two hidden areas (`nav-cue-announcer-polite` and `nav-cue-announcer-assertive`) in the browser's inspector. Nobody has tried this with a real screen reader, so say that in the PR.

This job shares no source file with N-5 to N-9, so they can all run at the same time.

## Ask Daniel first if

- You want the app to stop speaking, or to add a setting for screen readers.

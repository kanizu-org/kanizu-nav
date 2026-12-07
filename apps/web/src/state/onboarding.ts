/** Exact persistence keys for first-run terms consent and onboarding tutorial. */
export const TERMS_ACCEPTED_KEY = 'kanizu_terms_accepted_v1';
export const TUTORIAL_SEEN_KEY = 'kanizu_tutorial_seen_v1';

export interface StorageLike {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export interface OnboardingSnapshot {
  termsAccepted: boolean;
  tutorialSeen: boolean;
  tutorialOpen: boolean;
}

export function createMemoryStorage(): StorageLike {
  const map = new Map<string, string>();
  return {
    getItem(key: string) {
      return map.get(key) ?? null;
    },
    setItem(key: string, value: string) {
      map.set(key, value);
    },
  };
}

function defaultBrowserStorage(): StorageLike | null {
  try {
    if (typeof localStorage !== 'undefined') return localStorage;
  } catch {
    // Private browsing or blocked storage.
  }
  return null;
}

/**
 * Persists first-run terms consent and one-time onboarding tutorial completion
 * across page reloads, with injectable storage for tests.
 */
export class OnboardingController {
  private readonly storage: StorageLike | null;
  private state: OnboardingSnapshot;

  constructor(storage: StorageLike | null = defaultBrowserStorage(), search?: string) {
    this.storage = storage;
    this.state = resolveInitialOnboarding(storage, search);
  }

  getSnapshot(): OnboardingSnapshot {
    return { ...this.state };
  }

  acceptTerms(): OnboardingSnapshot {
    writeBool(this.storage, TERMS_ACCEPTED_KEY, true);
    this.state = {
      ...this.state,
      termsAccepted: true,
      tutorialOpen: !this.state.tutorialSeen,
    };
    return this.getSnapshot();
  }

  completeTutorial(): OnboardingSnapshot {
    writeBool(this.storage, TUTORIAL_SEEN_KEY, true);
    this.state = {
      ...this.state,
      tutorialSeen: true,
      tutorialOpen: false,
    };
    return this.getSnapshot();
  }

  openTutorial(): OnboardingSnapshot {
    this.state = {
      ...this.state,
      tutorialOpen: true,
    };
    return this.getSnapshot();
  }
}

export function readBool(storage: StorageLike | null, key: string): boolean {
  if (!storage) return false;
  try {
    const raw = storage.getItem(key);
    return raw === 'true' || raw === '1';
  } catch {
    return false;
  }
}

export function writeBool(storage: StorageLike | null, key: string, value: boolean): void {
  if (!storage) return;
  try {
    storage.setItem(key, value ? 'true' : 'false');
  } catch {
    // Private mode: preference simply does not persist.
  }
}

export function resolveInitialOnboarding(
  storage: StorageLike | null = defaultBrowserStorage(),
  search: string = typeof location !== 'undefined' ? location.search : '',
): OnboardingSnapshot {
  if (search) {
    const params = new URLSearchParams(search);
    if (params.get('skipOnboarding') === '1') {
      return { termsAccepted: true, tutorialSeen: true, tutorialOpen: false };
    }
  }
  const termsAccepted = readBool(storage, TERMS_ACCEPTED_KEY);
  const tutorialSeen = readBool(storage, TUTORIAL_SEEN_KEY);
  return {
    termsAccepted,
    tutorialSeen,
    tutorialOpen: termsAccepted && !tutorialSeen,
  };
}

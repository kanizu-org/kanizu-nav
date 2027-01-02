import { Dialog } from '@base-ui/react/dialog';
import { ChevronRight, CornerUpRight, Layers, MapPin, Route, X } from 'lucide-react';
import { useEffect, useMemo, useRef, useState } from 'react';
import {
  getLegalDocument,
  getLicenceEntries,
  getTutorialCards,
  type LegalDocument,
  type LegalDocumentKind,
  type TutorialCardData,
} from '../../data/aboutContent.ts';
import type { Lang } from '../../domain/types.ts';
import { formatStr, useT } from '../../i18n/index.ts';
import { useApp } from '../../state/store.ts';
import { Button } from '../ui/Button.tsx';
import { Pill } from '../ui/Pill.tsx';

function TutorialIllustration({ icon }: { icon: TutorialCardData['icon'] }) {
  switch (icon) {
    case 'map':
      return <Layers size={38} strokeWidth={2} aria-hidden />;
    case 'route':
      return <Route size={38} strokeWidth={2} aria-hidden />;
    case 'turns':
      return <CornerUpRight size={38} strokeWidth={2} aria-hidden />;
    case 'position':
      return <MapPin size={38} strokeWidth={2} aria-hidden />;
  }
}

/** Offline viewer for bundled placeholder legal documents (Terms, Privacy, Contact). */
export function LegalDocumentModal({
  doc,
  onClose,
}: {
  doc: LegalDocument;
  onClose: () => void;
}) {
  const { t, lang } = useT();

  return (
    <Dialog.Root
      open
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop forceRender className="sn-modal-backdrop" />
        <Dialog.Viewport className="sn-modal-viewport">
          <Dialog.Popup className="sn-modal-card sn-modal-card--doc" lang={lang}>
            <div className="sn-modal-head">
              <Dialog.Title className="sn-h1 flex-1 m-0">{doc.title}</Dialog.Title>
              <Dialog.Close className="sn-icon-btn sn-icon-btn--soft sn-icon-btn--sm" aria-label={t('close')}>
                <X size={18} strokeWidth={2.4} aria-hidden />
              </Dialog.Close>
            </div>
            <div className="sn-modal-body">
              <div className="mb-3">
                <Pill tone="neutral">{doc.badge}</Pill>
              </div>
              <p className="sn-doc-text m-0">{doc.body}</p>
            </div>
          </Dialog.Popup>
        </Dialog.Viewport>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/** Offline viewer for bundled open-source licence attributions. */
export function LicencesModal({ onClose }: { onClose: () => void }) {
  const { t, lang } = useT();
  const entries = useMemo(() => getLicenceEntries(lang), [lang]);

  return (
    <Dialog.Root
      open
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop forceRender className="sn-modal-backdrop" />
        <Dialog.Viewport className="sn-modal-viewport">
          <Dialog.Popup className="sn-modal-card sn-modal-card--doc" lang={lang}>
            <div className="sn-modal-head">
              <Dialog.Title className="sn-h1 flex-1 m-0">{t('openSourceLicences')}</Dialog.Title>
              <Dialog.Close className="sn-icon-btn sn-icon-btn--soft sn-icon-btn--sm" aria-label={t('close')}>
                <X size={18} strokeWidth={2.4} aria-hidden />
              </Dialog.Close>
            </div>
            <div className="sn-modal-body">
              <p className="sn-sub m-0 mb-3">{t('licencesIntro')}</p>
              <div className="sn-licence-list">
                {entries.map((entry) => (
                  <div key={entry.name} className="sn-licence-item">
                    <div className="flex items-center gap-2">
                      <span className="sn-row__title flex-1">{entry.name}</span>
                      <Pill tone="neutral">{entry.license}</Pill>
                    </div>
                    {entry.notice && <p className="sn-sub m-0 mt-1">{entry.notice}</p>}
                  </div>
                ))}
              </div>
            </div>
          </Dialog.Popup>
        </Dialog.Viewport>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/** Debug-only modal listing Q8 unreviewed UI string keys for the active language. */
export function Q8InspectorModal({
  lang,
  keys,
  onClose,
}: {
  lang: Lang;
  keys: string[];
  onClose: () => void;
}) {
  const { t } = useT();

  return (
    <Dialog.Root
      open
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop forceRender className="sn-modal-backdrop" />
        <Dialog.Viewport className="sn-modal-viewport">
          <Dialog.Popup className="sn-modal-card sn-modal-card--doc" lang={lang}>
            <div className="sn-modal-head">
              <Dialog.Title className="sn-h1 flex-1 m-0">{t('q8UnreviewedInspector')}</Dialog.Title>
              <Dialog.Close className="sn-icon-btn sn-icon-btn--soft sn-icon-btn--sm" aria-label={t('close')}>
                <X size={18} strokeWidth={2.4} aria-hidden />
              </Dialog.Close>
            </div>
            <div className="sn-modal-body">
              <p className="sn-sub m-0 mb-3">
                {keys.length === 0 ? t('q8AllReviewed') : formatStr('q8UnreviewedCount', lang, { count: keys.length })}
              </p>
              {keys.length > 0 && (
                <ul className="sn-q8-list">
                  {keys.map((k) => (
                    <li key={k}>{k}</li>
                  ))}
                </ul>
              )}
            </div>
          </Dialog.Popup>
        </Dialog.Viewport>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/** Non-dismissible first-run Terms & Privacy consent modal. */
function TermsConsentModal({ onAgree }: { onAgree: () => void }) {
  const { t, lang } = useT();
  const [inspectedDoc, setInspectedDoc] = useState<LegalDocumentKind | null>(null);

  return (
    <Dialog.Root
      open
      disablePointerDismissal
      onOpenChange={(nextOpen, details) => {
        if (!nextOpen) details.cancel();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop forceRender className="sn-modal-backdrop" />
        <Dialog.Viewport className="sn-modal-viewport">
          <Dialog.Popup className="sn-modal-card" lang={lang} data-testid="onboarding-consent">
            <div className="sn-modal-consent">
              <span className="sn-modal-eyebrow">{t('appName')}</span>
              <Dialog.Title className="sn-h1 m-0">{t('consentTitle')}</Dialog.Title>
              <p className="sn-sub m-0">{t('consentBody')}</p>
            </div>

            <div className="sn-about-list mt-4">
              <button
                type="button"
                className="sn-row sn-about-row"
                data-testid="consent-terms"
                onClick={() => setInspectedDoc('terms')}
              >
                <span className="sn-row__title flex-1">{t('termsOfUse')}</span>
                <ChevronRight size={17} strokeWidth={2.2} color="var(--sn-color-ink-3)" aria-hidden />
              </button>
              <button
                type="button"
                className="sn-row sn-about-row"
                data-testid="consent-privacy"
                onClick={() => setInspectedDoc('privacy')}
              >
                <span className="sn-row__title flex-1">{t('privacyPolicy')}</span>
                <ChevronRight size={17} strokeWidth={2.2} color="var(--sn-color-ink-3)" aria-hidden />
              </button>
            </div>

            <div className="mt-5">
              <Button variant="primary" block data-testid="consent-agree" onClick={onAgree}>
                {t('agreeAndContinue')}
              </Button>
            </div>
          </Dialog.Popup>
        </Dialog.Viewport>
      </Dialog.Portal>

      {inspectedDoc && (
        <LegalDocumentModal
          doc={getLegalDocument(inspectedDoc, lang)}
          onClose={() => setInspectedDoc(null)}
        />
      )}
    </Dialog.Root>
  );
}

/** 4-card swipeable offline onboarding tutorial modal. */
function OnboardingTutorialModal({ onComplete }: { onComplete: () => void }) {
  const { t, lang } = useT();
  const cards = useMemo(() => getTutorialCards(lang), [lang]);
  const [page, setPage] = useState(0);
  const touchStartX = useRef<number | null>(null);
  const isLast = page >= cards.length - 1;
  const card = cards[page] ?? cards[0];

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'ArrowRight') {
        setPage((p) => Math.min(cards.length - 1, p + 1));
      } else if (e.key === 'ArrowLeft') {
        setPage((p) => Math.max(0, p - 1));
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [cards.length]);

  return (
    <Dialog.Root
      open
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onComplete();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop forceRender className="sn-modal-backdrop" />
        <Dialog.Viewport className="sn-modal-viewport">
          <Dialog.Popup
            className="sn-modal-card sn-modal-card--tutorial"
            lang={lang}
            data-testid="onboarding-tutorial"
            onTouchStart={(e) => {
              touchStartX.current = e.touches[0]?.clientX ?? null;
            }}
            onTouchEnd={(e) => {
              const start = touchStartX.current;
              touchStartX.current = null;
              const end = e.changedTouches[0]?.clientX;
              if (start == null || end == null) return;
              const delta = end - start;
              if (delta < -40) setPage((p) => Math.min(cards.length - 1, p + 1));
              else if (delta > 40) setPage((p) => Math.max(0, p - 1));
            }}
          >
            <div className="sn-modal-head">
              <Dialog.Title className="sn-h1 flex-1 m-0">{t('tutorialTitle')}</Dialog.Title>
              <Dialog.Close className="sn-link" data-testid="tutorial-skip">
                {t('tutorialSkip')}
              </Dialog.Close>
            </div>

            <div className="sn-tutorial-card" key={card.index}>
              <div className="sn-tutorial-illus">
                <div className="sn-tutorial-badge">
                  <TutorialIllustration icon={card.icon} />
                </div>
                <Pill tone="neutral">{card.placeholderCaption}</Pill>
              </div>
              <h3 className="sn-tutorial-card__title m-0">{card.title}</h3>
              <p className="sn-sub m-0">{card.body}</p>
            </div>

            <div className="sn-tutorial-dots" role="tablist" aria-label={t('tutorialTitle')}>
              {cards.map((c) => (
                <button
                  key={c.index}
                  type="button"
                  role="tab"
                  aria-selected={c.index === page}
                  aria-label={`${c.index + 1} / ${cards.length}`}
                  className="sn-tutorial-dot"
                  data-active={c.index === page || undefined}
                  onClick={() => setPage(c.index)}
                />
              ))}
            </div>

            <Button
              variant="primary"
              block
              data-testid="tutorial-primary"
              onClick={() => {
                if (isLast) onComplete();
                else setPage((p) => Math.min(cards.length - 1, p + 1));
              }}
            >
              {isLast ? t('tutorialGetStarted') : t('next')}
            </Button>
          </Dialog.Popup>
        </Dialog.Viewport>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/** Root onboarding gate mounted in App.tsx. */
export function OnboardingModals() {
  const termsAccepted = useApp((s) => s.termsAccepted);
  const tutorialOpen = useApp((s) => s.tutorialOpen);
  const acceptTerms = useApp((s) => s.acceptTerms);
  const completeTutorial = useApp((s) => s.completeTutorial);

  if (!termsAccepted) {
    return <TermsConsentModal onAgree={acceptTerms} />;
  }
  if (tutorialOpen) {
    return <OnboardingTutorialModal onComplete={completeTutorial} />;
  }
  return null;
}

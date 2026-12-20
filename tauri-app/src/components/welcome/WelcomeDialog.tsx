import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { X } from '../../icons';
import { appService } from '../../services/appService';
import { useWelcomeStore } from '../../stores/welcomeStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { useUiStore } from '../../stores/uiStore';
import craftgineerMark from '../../assets/welcome/craftgineer-mark.svg';
import decofillPoster from '../../assets/welcome/craftgineer-decofill-poster.png';
import decofillPreview from '../../assets/welcome/craftgineer-decofill-preview.webp';
import stacklabPoster from '../../assets/welcome/craftgineer-stacklab-poster.png';
import stacklabPreview from '../../assets/welcome/craftgineer-stacklab-preview.webp';
import reliefmakerPoster from '../../assets/welcome/craftgineer-reliefmaker-poster.png';
import reliefmakerPreview from '../../assets/welcome/craftgineer-reliefmaker-preview.webp';
import photoConverterPoster from '../../assets/welcome/craftgineer-photo-converter-poster.png';
import photoConverterPreview from '../../assets/welcome/craftgineer-photo-converter-preview.webp';
import clocklabPoster from '../../assets/welcome/craftgineer-clocklab-poster.png';
import clocklabPreview from '../../assets/welcome/craftgineer-clocklab-preview.webp';
import vectorStudioPoster from '../../assets/welcome/craftgineer-vector-studio-poster.png';
import vectorStudioPreview from '../../assets/welcome/craftgineer-vector-studio-preview.webp';
import printCutCarveMark from '../../assets/welcome/printcutcarve-mark.svg';
import occasionPoster from '../../assets/welcome/printcutcarve-occasion-poster.jpg';
import occasionPreview from '../../assets/welcome/printcutcarve-occasion-preview.webp';
import clubPoster from '../../assets/welcome/printcutcarve-club-poster.jpg';
import clubPreview from '../../assets/welcome/printcutcarve-club-preview.webp';
import './WelcomeDialog.css';

const CRAFTGINEER_URL = 'https://craftgineer.com';
const PRINTCUTCARVE_URL = 'https://printcutcarve.com';

/** A clip stays up for at least this long; a shorter one repeats until it has. */
const MIN_CLIP_MS = 6500;

interface PromoClip {
  id: string;
  title: string;
  text: string;
  preview: string;
  poster: string;
  /** Length of one play of the animated preview. */
  durationMs: number;
}

/** How long a clip is shown: whole plays of the preview, at least MIN_CLIP_MS in all. */
export function clipHoldMs(durationMs: number): number {
  return Math.ceil(MIN_CLIP_MS / durationMs) * durationMs;
}

function prefersReducedMotion(): boolean {
  return typeof window.matchMedia === 'function' && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

interface BrandHalfProps {
  /** The site's own palette, from WelcomeDialog.css. */
  className: string;
  name: string;
  mark: string;
  clips: PromoClip[];
  price?: string;
  visitLabel: string;
  onVisit: () => void;
}

/**
 * One sister site: a moving preview that steps through its clips, thin bars
 * that show and pick the clip, and the caption with the button to the site.
 */
function BrandHalf({ className, name, mark, clips, price, visitLabel, onVisit }: BrandHalfProps) {
  const { t } = useTranslation();
  const [index, setIndex] = useState(0);
  const [still] = useState(prefersReducedMotion);
  const clip = clips[index];
  const holdMs = clipHoldMs(clip.durationMs);
  // The translated clip arrays are rebuilt on each render. Keep the timer
  // tied to the transition so it stays in sync with the progress bar.
  const nextIndex = (index + 1) % clips.length;
  const nextPreview = clips[nextIndex].preview;

  useEffect(() => {
    // With reduced motion the posters stay put; the bars still pick a clip.
    if (still || nextIndex === index) return;
    // Fetch the next preview ahead of time so the change does not show a blank.
    new Image().src = nextPreview;
    const timer = window.setTimeout(() => setIndex(nextIndex), holdMs);
    return () => window.clearTimeout(timer);
  }, [holdMs, index, nextIndex, nextPreview, still]);

  return (
    <section className={`welcome-half ${className}`} aria-label={name}>
      <div className="welcome-media">
        <picture key={clip.id}>
          <source media="(prefers-reduced-motion: reduce)" srcSet={clip.poster} />
          <img
            src={clip.preview}
            alt=""
            aria-hidden="true"
            onError={(event) => {
              const image = event.currentTarget;
              if (image.getAttribute('src') !== clip.poster) image.src = clip.poster;
            }}
          />
        </picture>
      </div>

      <div className="welcome-pips">
        {clips.map((entry, position) => (
          <button key={entry.id}
            type="button"
            className="welcome-pip"
            aria-label={t('dialog.welcome.show_clip_aria', { name: entry.title })}
            aria-current={position === index ? 'true' : undefined}
            data-state={position < index ? 'done' : position === index ? 'current' : 'next'}
            onClick={() => setIndex(position)}
          >
            <span className="welcome-pip-track">
              <span
                className="welcome-pip-bar"
                style={position === index && !still ? { animationDuration: `${holdMs}ms` } : undefined}
              />
            </span>
          </button>
        ))}
      </div>

      <div className="welcome-caption">
        <span className="welcome-brand">
          <img src={mark} alt="" />
          {name}
        </span>
        {price && <span className="welcome-price">{price}</span>}
        <h3>{clip.title}</h3>
        <button onClick={onVisit}
          type="button"
          className="welcome-visit"
        >
          {visitLabel}
        </button>
        <p>{clip.text}</p>
      </div>
    </section>
  );
}

/**
 * Startup screen for the two sister sites that fund Beam Bench. Animated WebP
 * previews preserve motion without invoking Linux WebKitGTK's GStreamer/H.264
 * playback path. Every visual is imported through Vite so the packaged app
 * receives a verified, hashed asset URL.
 */
export function WelcomeDialog() {
  const { t } = useTranslation();
  const overlayRef = useRef<HTMLDivElement>(null);
  const closeDialog = useWelcomeStore((s) => s.closeDialog);
  const pushNotification = useNotificationStore((s) => s.push);

  useEffect(() => {
    // Remember what had focus so closing the dialog can hand it back.
    const previouslyFocused = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    overlayRef.current?.focus();
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === 'Escape') closeDialog();
    };
    window.addEventListener('keydown', closeOnEscape);
    return () => {
      window.removeEventListener('keydown', closeOnEscape);
      if (previouslyFocused && previouslyFocused.isConnected) previouslyFocused.focus();
    };
  }, [closeDialog]);

  // Keys typed inside the dialog stay inside it: Escape closes, Tab cycles
  // through the dialog's own controls, and nothing reaches canvas shortcuts.
  // Chords with Ctrl, Cmd or Alt pass, so app shortcuts such as open work at launch.
  const handleKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (!event.ctrlKey && !event.metaKey && !event.altKey) event.stopPropagation();
    if (event.key === 'Escape') {
      closeDialog();
      return;
    }
    if (event.key !== 'Tab') return;
    const overlay = overlayRef.current;
    if (!overlay) return;
    const controls = Array.from(overlay.querySelectorAll<HTMLElement>('button:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])'));
    if (controls.length === 0) return;
    event.preventDefault();
    const index = controls.indexOf(document.activeElement as HTMLElement);
    const step = event.shiftKey ? -1 : 1;
    const next = index === -1
      ? (event.shiftKey ? controls.length - 1 : 0)
      : (index + step + controls.length) % controls.length;
    controls[next].focus();
  };

  const openExternal = (url: string) => {
    // Keep the panel open so the user can visit both products.
    void appService.openExternalUrl(url).catch((err) => {
      console.warn('[Beam Bench] Failed to open external URL', url, err);
      pushNotification(t('dialog.welcome.open_link_failed'), 'error');
    });
  };

  // Accounts are connected in the Library, which lives in the Design workspace.
  const connectAccount = () => {
    const ui = useUiStore.getState();
    if (ui.workspaceMode !== 'design') ui.setWorkspaceMode('design');
    ui.setLibraryDrawerTab('connections');
    if (!useUiStore.getState().libraryDrawerOpen) ui.toggleLibraryDrawer();
    closeDialog();
  };

  const craftgineerClips: PromoClip[] = [
    {
      id: 'decofill',
      title: t('dialog.welcome.decofill_name'),
      text: t('dialog.welcome.decofill_outcome'),
      preview: decofillPreview,
      poster: decofillPoster,
      durationMs: 5478,
    },
    {
      id: 'stacklab',
      title: t('dialog.welcome.stacklab_name'),
      text: t('dialog.welcome.stacklab_outcome'),
      preview: stacklabPreview,
      poster: stacklabPoster,
      durationMs: 3984,
    },
    {
      id: 'reliefmaker',
      title: t('dialog.welcome.reliefmaker_name'),
      text: t('dialog.welcome.reliefmaker_outcome'),
      preview: reliefmakerPreview,
      poster: reliefmakerPoster,
      durationMs: 3984,
    },
    {
      id: 'photo-converter',
      title: t('dialog.welcome.photo_converter_name'),
      text: t('dialog.welcome.photo_converter_outcome'),
      preview: photoConverterPreview,
      poster: photoConverterPoster,
      durationMs: 3984,
    },
    {
      id: 'clocklab',
      title: t('dialog.welcome.clocklab_name'),
      text: t('dialog.welcome.clocklab_outcome'),
      preview: clocklabPreview,
      poster: clocklabPoster,
      durationMs: 6972,
    },
    {
      id: 'vector-studio',
      title: t('dialog.welcome.vector_studio_name'),
      text: t('dialog.welcome.vector_studio_outcome'),
      preview: vectorStudioPreview,
      poster: vectorStudioPoster,
      durationMs: 5976,
    },
  ];

  const printCutCarveClips: PromoClip[] = [
    {
      id: 'occasion',
      title: t('dialog.welcome.printcutcarve_occasion_title'),
      text: t('dialog.welcome.printcutcarve_occasion_text'),
      preview: occasionPreview,
      poster: occasionPoster,
      durationMs: 10458,
    },
    {
      id: 'club',
      title: t('dialog.welcome.printcutcarve_club_title'),
      text: t('dialog.welcome.printcutcarve_club_text'),
      preview: clubPreview,
      poster: clubPoster,
      durationMs: 8466,
    },
  ];

  return createPortal(
    <div
      ref={overlayRef}
      role="dialog"
      aria-modal="true"
      aria-labelledby="welcome-dialog-title"
      tabIndex={-1}
      className="welcome-dialog-backdrop fixed inset-0 z-[9000] flex items-center justify-center"
      onKeyDown={handleKeyDown}
      onClick={(e) => {
        if (e.target === e.currentTarget) closeDialog();
      }}
    >
      <div className="welcome-dialog-shell">
        <button onClick={closeDialog}
          type="button"
          aria-label={t('dialog.welcome.close_aria')}
          className="welcome-dialog-close"
        >
          <X size={18} />
        </button>

        <header className="welcome-dialog-heading">
          <h2 id="welcome-dialog-title">
            <img src="/icon.png" alt="" />
            {t('dialog.welcome.title')}
          </h2>
          <p>{t('dialog.welcome.subtitle')}</p>
        </header>

        <div className="welcome-halves">
          <BrandHalf
            className="welcome-cg"
            name={t('dialog.welcome.craftgineer_name')}
            mark={craftgineerMark}
            clips={craftgineerClips}
            price={t('dialog.welcome.craftgineer_price')}
            visitLabel={t('dialog.welcome.craftgineer_visit')}
            onVisit={() => openExternal(CRAFTGINEER_URL)}
          />
          <BrandHalf
            className="welcome-pcc"
            name={t('dialog.welcome.printcutcarve_name')}
            mark={printCutCarveMark}
            clips={printCutCarveClips}
            visitLabel={t('dialog.welcome.printcutcarve_visit')}
            onVisit={() => openExternal(PRINTCUTCARVE_URL)}
          />
        </div>

        <footer className="welcome-dialog-footer">
          <p>
            <strong>{t('dialog.welcome.member_note_lead')}</strong>{' '}
            {t('dialog.welcome.member_note')}
          </p>
          <button onClick={connectAccount}
            type="button"
            className="welcome-footer-button welcome-connect"
          >
            {t('dialog.welcome.connect_account')}
          </button>
          <button className="welcome-footer-button welcome-start"
            type="button"
            onClick={closeDialog}
          >
            {t('dialog.welcome.start_working')}
          </button>
        </footer>
      </div>
    </div>,
    document.body,
  );
}

import { useEffect, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { useAppStore } from '../../stores/appStore';
import { appService } from '../../services/appService';
import { useNotificationStore } from '../../stores/notificationStore';
import type { BuildInfo } from '../../types/commands';
import { DIALOG_TONE, DialogButton, DialogFooter, DialogSectionHeader } from '../shared/DialogPrimitives';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { Button } from '../shared/Button';

const FACEBOOK_GROUP_URL = 'https://www.facebook.com/groups/beambench';
const CRAFTGINEER_URL = 'https://craftgineer.com';
const SOURCE_CODE_URL = 'https://github.com/schmnr/beambench';
const GPL_LICENSE_URL = 'https://www.gnu.org/licenses/gpl-3.0.html';
const POTRACE_URL = 'https://potrace.sourceforge.net/';
const APP_BRAND_NAME = 'Beam Bench';

function formatBuildDate(raw: string, unknownLabel: string, locale: string): string {
  if (!raw || raw === 'unknown-time') return unknownLabel;
  const parsed = new Date(raw);
  if (Number.isNaN(parsed.getTime())) return raw;
  return parsed.toLocaleDateString(locale, {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
  });
}

function shortSha(sha: string, unknownLabel: string): string {
  if (!sha || sha.startsWith('unknown')) return unknownLabel;
  return sha.slice(0, 7);
}

function buildVersionInfoText(
  version: string,
  build: BuildInfo | null,
  unknownLabel: string,
  locale: string,
): string {
  const lines = [
    `Beam Bench ${version} (beta)`,
  ];
  if (build) {
    lines.push(`build ${shortSha(build.git_sha, unknownLabel)} · ${formatBuildDate(build.build_timestamp, unknownLabel, locale)}`);
    lines.push(`${build.target_triple} · rustc ${build.rustc_version}`);
  }
  return lines.join('\n');
}

export function AboutDialog({ onClose }: { onClose: () => void }) {
  const { t, i18n } = useTranslation();
  const status = useAppStore((s) => s.status);
  const [build, setBuild] = useState<BuildInfo | null>(null);
  const pushNotification = useNotificationStore((s) => s.push);
  const version = status?.version ?? t('common.unknown');
  const unknownLabel = t('common.unknown');

  useEffect(() => {
    let cancelled = false;
    appService
      .getBuildInfo()
      .then((info) => {
        if (!cancelled) setBuild(info);
      })
      .catch((err) => {
        console.warn('[Beam Bench] Failed to load build info', err);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const handleCopyVersion = async () => {
    const text = buildVersionInfoText(version, build, unknownLabel, i18n.language);
    try {
      await navigator.clipboard.writeText(text);
      pushNotification(t('dialog.about.copied_toast'), 'success');
    } catch {
      pushNotification(t('dialog.about.copy_failed_toast'), 'error');
    }
  };

  const openExternal = (url: string) => {
    void appService.openExternalUrl(url).catch((err) => {
      console.warn('[Beam Bench] Failed to open external URL', url, err);
      pushNotification(t('dialog.about.open_link_failed_toast'), 'error');
    });
  };

  /** A link card: title, a line about it and the external-link arrow. */
  const linkCard = (url: string, title: string, subtitle: string) => (
    <Button wrap className="group w-full py-2.5" onClick={() => openExternal(url)}>
      <span className="flex w-full items-center justify-between gap-3 text-left">
        <span className="min-w-0">
          <span className="block text-label font-medium text-bb-text">{title}</span>
          <span className="mt-0.5 block text-hint font-normal text-bb-text-muted">{subtitle}</span>
        </span>
        <span className="shrink-0 text-bb-text-muted transition-colors group-hover:text-bb-accent">
          ↗
        </span>
      </span>
    </Button>
  );

  return createPortal(
    <MovableResizableDialogFrame
      title={APP_BRAND_NAME}
      titleId="about-dialog-title"
      testId="about-dialog"
      initialWidth={480}
      initialHeight={680}
      minWidth={420}
      minHeight={520}
      onRequestClose={onClose}
      closeOnBackdropClick
      zIndexClassName="z-[9000]"
      footer={<DialogFooter><DialogButton tone={DIALOG_TONE.secondary} onClick={onClose}>{t('common.close')}</DialogButton></DialogFooter>}
    >
      <div className="min-h-0 flex-1 overflow-y-auto bg-bb-bg/20">
        {/* Identity */}
        <div className="flex flex-col items-center px-6 pb-5 pt-7">
          <img
            src="/icon.png"
            alt=""
            className="mb-3 h-16 w-16 select-none rounded-bb-panel"
            draggable={false}
          />
          <div className="flex items-center gap-2">
            <h2 className="m-0 text-readout font-semibold leading-none text-bb-text">
              {APP_BRAND_NAME}
            </h2>
            <span className="rounded-bb-control border border-bb-border px-1.5 py-0.5 text-hint font-semibold text-bb-text-muted">
              {t('dialog.about.beta_badge')}
            </span>
          </div>
          <p className="m-0 mt-1.5 text-label text-bb-text-muted">
            {t('dialog.about.tagline')}
          </p>
        </div>

        {/* Version & build */}
        <div className="border-t border-bb-border">
          <DialogSectionHeader title={t('dialog.about.version_section')} />
          <div className="px-6 py-4">
            <div className="font-mono text-label text-bb-text">
              {version}
            </div>
            <div className="mt-1 font-mono text-hint text-bb-text-muted">
              {t('dialog.about.build_line', {
                sha: shortSha(build?.git_sha ?? '', unknownLabel),
                date: formatBuildDate(build?.build_timestamp ?? '', unknownLabel, i18n.language),
              })}
            </div>
            <div className="mt-0.5 font-mono text-hint text-bb-text-dim">
              {t('dialog.about.target_line', {
                triple: build?.target_triple ?? 'unknown-target',
                rustc: build?.rustc_version ?? unknownLabel,
              })}
            </div>
            <p className="m-0 mt-3 text-hint italic text-bb-text-muted">
              {t('dialog.about.beta_warning')}
            </p>
            <DialogButton className="mt-3" onClick={() => { void handleCopyVersion(); }}>
              {t('dialog.about.copy_version')}
            </DialogButton>
          </div>
        </div>

        {/* Get involved */}
        <div className="border-t border-bb-border">
          <DialogSectionHeader title={t('dialog.about.get_involved_section')} />
          <div className="space-y-3 px-6 py-4">
            {linkCard(FACEBOOK_GROUP_URL, t('dialog.about.facebook_title'), t('dialog.about.facebook_subtitle'))}
            {linkCard(CRAFTGINEER_URL, t('dialog.about.craftgineer_title'), t('dialog.about.craftgineer_subtitle'))}
          </div>
        </div>

        {/* Free-software and third-party notices */}
        <div className="border-t border-bb-border">
          <DialogSectionHeader title={t('dialog.about.free_software_section')} />
          <div className="px-6 py-4">
            <p className="m-0 text-hint leading-relaxed text-bb-text-muted">
              {t('dialog.about.gpl_summary')}
            </p>
            <p className="m-0 mt-2 text-hint leading-relaxed text-bb-text-muted">
              {t('dialog.about.potrace_notice')}
            </p>
            <div className="mt-3 flex flex-wrap gap-2">
              <DialogButton onClick={() => openExternal(SOURCE_CODE_URL)}>
                {t('dialog.about.source_code')} ↗
              </DialogButton>
              <DialogButton onClick={() => openExternal(GPL_LICENSE_URL)}>
                {t('dialog.about.gpl_license')} ↗
              </DialogButton>
              <DialogButton onClick={() => openExternal(POTRACE_URL)}>
                {t('dialog.about.potrace_link')} ↗
              </DialogButton>
            </div>
          </div>
        </div>
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}

import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { wrapBackendError } from '../../../i18n/errors';
import { appService } from '../../../services/appService';
import { loadStartupNotice, type StartupNotice } from '../../../services/onboardingNews';
import { LASER_CATALOG_UPDATED } from '../../../services/laserCatalog';
import { onboardingService } from '../../../services/onboardingService';
import { useNotificationStore } from '../../../stores/notificationStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { Button } from '../../shared/Button';
import type { ControllerSetup } from '../../../types/onboarding';
import { useOnboardingHost } from '../LaserOnboardingDialog';

export function OnboardingNewsNotice({ onSetupKnownController }: {
  onSetupKnownController: (target: ControllerSetup) => void;
}) {
  const { t } = useTranslation();
  const remote = useRemoteHostStore((s) => s.enabled);
  const startup = useRef<Promise<StartupNotice | null> | null>(null);
  const [notice, setNotice] = useState<StartupNotice | null>(null);
  const host = useOnboardingHost();

  useEffect(() => {
    let active = true;
    startup.current ??= loadStartupNotice();
    void startup.current
      .then((result) => {
        if (active && result) setNotice(result);
      })
      .catch(() => {
        // A failed startup check should leave manual onboarding available.
      });
    // A newer laser catalog can bring news for a laser between releases.
    const reload = () => {
      void loadStartupNotice()
        .then((result) => {
          if (active) setNotice(result);
        })
        .catch(() => {});
    };
    window.addEventListener(LASER_CATALOG_UPDATED, reload);
    return () => {
      active = false;
      window.removeEventListener(LASER_CATALOG_UPDATED, reload);
    };
  }, []);

  if (!notice || remote || host.active) return null;
  const { laser, news } = notice;
  // News about galvo setup is followed in galvo setup, not the wizard.
  const galvo = (news.galvo_facts?.length ?? 0) > 0;
  const open = () => {
    if (galvo) onSetupKnownController({ kind: 'bsl_setup' });
    else host.open(onSetupKnownController, notice);
    setNotice(null);
  };

  const later = async () => {
    setNotice(null);
    try {
      const { version } = await appService.getBuildInfo();
      await onboardingService.dismissNotice(laser.id, version);
    } catch (error) {
      useNotificationStore.getState().push(wrapBackendError(String(error)), 'warning');
    }
  };

  return (
    <div
      role="status"
      className="fixed bottom-10 left-1/2 z-40 flex max-w-[90vw] -translate-x-1/2 items-center gap-2 rounded-bb-panel border border-bb-border bg-bb-panel px-3 py-2 text-label text-bb-text shadow-bb-raised"
    >
      <span className="min-w-0 break-words">
        {galvo
          ? t('dialog.onboarding.news_galvo_setup_changed', {
            laser: laser.brand_and_model.trim() || t('dialog.onboarding.news_galvo_laser_fallback'),
          })
          : t('dialog.onboarding.news', { model: laser.brand_and_model.trim() || laser.fingerprint.key })}
      </span>
      <Button tone="tint" onClick={open}>
        {t('toolbars.main.open')}
      </Button>
      <Button tone="quiet" onClick={() => void later()}>
        {t('dialog.onboarding.later')}
      </Button>
    </div>
  );
}

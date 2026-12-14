import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { wrapBackendError } from '../../../i18n/errors';
import { appService } from '../../../services/appService';
import { loadStartupNotice, type StartupNotice } from '../../../services/onboardingNews';
import { onboardingService } from '../../../services/onboardingService';
import { useNotificationStore } from '../../../stores/notificationStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { Button } from '../../shared/Button';
import { LaserOnboardingDialog } from '../LaserOnboardingDialog';

export function OnboardingNewsNotice() {
  const { t } = useTranslation();
  const remote = useRemoteHostStore((s) => s.enabled);
  const startup = useRef<Promise<StartupNotice | null> | null>(null);
  const [notice, setNotice] = useState<StartupNotice | null>(null);
  const [open, setOpen] = useState(false);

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
    return () => {
      active = false;
    };
  }, []);

  if (!notice || remote) return null;
  const { laser, news } = notice;
  if (open) {
    return (
      <LaserOnboardingDialog resumeLaser={laser} news={news} onClose={() => setNotice(null)} />
    );
  }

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
        {t('dialog.onboarding.news', { model: laser.brand_and_model })}
      </span>
      <Button tone="tint" onClick={() => setOpen(true)}>
        {t('toolbars.main.open')}
      </Button>
      <Button tone="quiet" onClick={() => void later()}>
        {t('dialog.onboarding.later')}
      </Button>
    </div>
  );
}

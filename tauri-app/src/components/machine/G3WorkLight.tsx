import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';

const levels = ['on', 'off'] as const;

/** On and off for the G3 camera work light. The machine does not report its state. */
export function G3WorkLight() {
  const { t } = useTranslation();
  const [shown, setShown] = useState(false);
  const [light, setLight] = useState<'on' | 'off' | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => {
    let current = true;
    // Both checks read this computer only. Nothing is sent to the board.
    void Promise.all([machineService.bslSdkAvailable(), machineService.g3WorkLightConfigured()]).then(
      ([sdk, configured]) => { if (current) setShown(sdk && configured); },
      () => {},
    );
    return () => { current = false; };
  }, []);

  async function change(level: 'on' | 'off') {
    if (pending) return;
    setPending(true);
    setError('');
    setLight(null);
    try {
      await machineService.setG3WorkLight(level);
      setLight(level);
    } catch (e) {
      setError(localizeBackendMessage(backendErrorMessage(e)));
    } finally {
      setPending(false);
    }
  }

  if (!shown) return null;
  return <div className="space-y-1">
    <fieldset disabled={pending} className="flex items-center justify-between gap-2">
      <legend className="float-left font-medium">{t('dialog.device_settings.g3_work_light')}</legend>
      <span className="inline-flex overflow-hidden rounded border border-bb-border">
        {levels.map(level => <button key={level} type="button" aria-pressed={light === level}
          onClick={() => void change(level)}
          className="px-2.5 py-1 text-bb-text hover:bg-bb-hover disabled:opacity-50 aria-pressed:bg-bb-accent aria-pressed:text-bb-on-accent">
          {t(level === 'on' ? 'common.on' : 'common.off')}
        </button>)}
      </span>
    </fieldset>
    {error && <p role="alert" className="text-bb-warning-fg">{error}</p>}
  </div>;
}

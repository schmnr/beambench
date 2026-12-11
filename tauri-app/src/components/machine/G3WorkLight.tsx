import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';

const levels = ['on', 'off'] as const;

/**
 * On and off for the G3 camera work light. The machine does not report its state.
 * It is switched on the G3's connection, so it shows once a G3 is connected.
 */
export function G3WorkLight({ connected, ready }: { connected: boolean; ready: boolean }) {
  const { t } = useTranslation();
  const [usb, setUsb] = useState(false);
  const [light, setLight] = useState<'on' | 'off' | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => {
    let current = true;
    // Both checks read this computer only. Nothing is sent to the board.
    void Promise.all([machineService.bslStatusAvailable(), machineService.g3WorkLightConfigured()]).then(
      ([status, configured]) => { if (current && configured && status) setUsb(true); },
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

  if (!usb || !connected) return null;
  return <div className="space-y-1">
    <fieldset disabled={pending || !ready} className="flow-root">
      {/* Floats, because a fieldset does not lay its legend out as a flex item in every webview. */}
      <legend className="float-left py-1 font-medium">{t('dialog.device_settings.g3_work_light')}</legend>
      <span className="float-right inline-flex overflow-hidden rounded border border-bb-border">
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

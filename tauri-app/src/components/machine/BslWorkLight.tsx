import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';

const levels = ['on', 'off'] as const;

/**
 * On and off for the laser's own camera work light. The machine does not report its state.
 * It is switched on the laser's connection, so it shows once a galvo laser is connected.
 */
export function BslWorkLight({ connected, ready }: { connected: boolean; ready: boolean }) {
  const { t } = useTranslation();
  const [usb, setUsb] = useState(false);
  const [light, setLight] = useState<'on' | 'off' | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => {
    let current = true;
    // Both checks read this computer only. Nothing is sent to the board.
    void Promise.all([machineService.bslStatusAvailable(), machineService.bslWorkLightConfigured()]).then(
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
      await machineService.setBslWorkLight(level);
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
      <legend className="float-left py-1 font-medium text-bb-text">{t('dialog.device_settings.bsl_work_light')}</legend>
      {/* Drawn like a segmented control; either button can be unpressed, as the machine does not report the light. */}
      <span className="float-right inline-flex h-bb-control rounded-bb-control bg-bb-track p-0.5 shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]">
        {levels.map(level => <button key={level} type="button" aria-pressed={light === level}
          onClick={() => void change(level)}
          className="rounded-[5px] px-2.5 text-label text-bb-text-muted transition-colors hover:bg-bb-raised/50 hover:text-bb-text disabled:cursor-not-allowed disabled:text-bb-text-disabled aria-pressed:bg-bb-raised aria-pressed:font-semibold aria-pressed:text-bb-text aria-pressed:shadow-bb-raised">
          {t(level === 'on' ? 'common.on' : 'common.off')}
        </button>)}
      </span>
    </fieldset>
    {error && <p role="alert" className="text-bb-warning-fg">{error}</p>}
  </div>;
}

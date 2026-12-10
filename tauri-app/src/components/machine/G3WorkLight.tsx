import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';

const levels = ['on', 'off'] as const;

/**
 * On and off for the G3 camera work light. The machine does not report its state.
 * With the controller library the light has its own device. Directly over USB
 * it is switched on the G3's connection, so it shows once a G3 is connected.
 */
export function G3WorkLight({ connected, ready }: { connected: boolean; ready: boolean }) {
  const { t } = useTranslation();
  const [access, setAccess] = useState<'none' | 'library' | 'usb'>('none');
  const [light, setLight] = useState<'on' | 'off' | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => {
    let current = true;
    // Both checks read this computer only. Nothing is sent to the board.
    void Promise.all([
      machineService.bslSdkAvailable(), machineService.bslStatusAvailable(), machineService.g3WorkLightConfigured(),
    ]).then(
      ([sdk, status, configured]) => {
        if (current && configured && (sdk || status)) setAccess(sdk ? 'library' : 'usb');
      },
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

  const usb = access === 'usb';
  if (access === 'none' || (usb && !connected)) return null;
  return <div className="space-y-1">
    <fieldset disabled={pending || (usb && !ready)} className="flow-root">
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

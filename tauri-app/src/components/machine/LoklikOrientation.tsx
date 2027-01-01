import { useLayoutEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { machineService } from '../../services/machineService';
import { DialogButton } from '../shared/DialogPrimitives';

const model = 'LEF01';
const deviceFile = model + '.lbdev';
const bed = model + ' · 300 × 300 mm';
const axes = ['+X', '+Y'];

function identifiesLEF01(name: string, path: string) {
  const models = (name + ' ' + path.split(/[\\/]/).pop()).toUpperCase().match(/LEF\d+/g);
  return models?.every(id => id === model) ?? false;
}

interface Props {
  confirmed: boolean;
  onConfirm: (value: boolean) => void;
  disabled: boolean;
}

/** A device-file preview is evidence, never permission to change a profile. */
export function LoklikOrientation({ confirmed, onConfirm, disabled }: Props) {
  const { t } = useTranslation();
  const [reading, setReading] = useState(false);
  const [result, setResult] = useState('');
  const [matched, setMatched] = useState(false);
  const mounted = useRef(false);
  useLayoutEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  async function compare() {
    setReading(true);
    onConfirm(false);
    try {
      const path = await machineService.pickDeviceFileImportPath();
      if (!mounted.current) return;
      if (!path) {
        onConfirm(confirmed);
        return;
      }
      setResult('');
      setMatched(false);
      const { devices } = await machineService.previewDeviceFileImport(path);
      const device = devices.length === 1 ? devices[0] : undefined;
      const profile = device?.profile;
      if (!profile || !device?.importable || !device.explicit_geometry ||
          profile.firmware_type.toLowerCase() !== 'grbl' || !identifiesLEF01(device.display_name, device.source_file) ||
          profile.bed_width_mm !== 300 || profile.bed_height_mm !== 300 ||
          !['top_left', 'bottom_left'].includes(profile.origin)) {
        setResult(t('presetChecks.unverified'));
        return;
      }
      const origin = profile.origin === 'top_left'
        ? t('dialog.device_settings.origin_top_left')
        : t('dialog.device_settings.origin_bottom_left');
      setMatched(profile.origin === 'top_left');
      setResult(device.display_name + ' · ' + origin + (profile.origin === 'top_left' ? '' : ' · ' + t('presetChecks.mismatch')));
    } catch {
      setMatched(false);
      setResult(t('presetChecks.unverified'));
    } finally {
      setReading(false);
    }
  }
  return <div className="space-y-2 rounded-bb-control border border-bb-border p-2 text-hint">
    <div className="flex items-center gap-3">
      <svg aria-hidden="true" viewBox="0 0 74 62" width="74" height="62" className="shrink-0">
        <rect x="11" y="9" width="48" height="48" fill="none" stroke="currentColor" opacity=".5" />
        <circle cx="11" cy="9" r="3" fill="currentColor" />
        <path d="M16 9H48m-5 -4 5 4 -5 4 M11 14V46m-4 -5 4 5 4 -5" stroke="currentColor" fill="none" strokeWidth="1.5" />
        <g fill="currentColor" fontSize="10"><text x="30" y="22">{axes[0]}</text><text x="16" y="39">{axes[1]}</text></g>
      </svg>
      <div>{bed}<br />{t('presetChecks.axes')}</div>
    </div>
    <DialogButton disabled={reading || disabled} onClick={() => void compare()}>
      {t('presetChecks.compare')} · {deviceFile}
    </DialogButton>
    {result && <div role="status" className={matched ? 'text-bb-text' : 'text-bb-warning-fg'}>{result}</div>}
    <label className="flex items-start gap-2">
      <input type="checkbox" checked={confirmed} disabled={reading || disabled}
        onChange={event => onConfirm(event.target.checked)} />
      {t('presetChecks.verify')}
    </label>
  </div>;
}

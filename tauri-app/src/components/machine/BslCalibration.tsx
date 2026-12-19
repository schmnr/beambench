import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import type { GalvoProfileSettings } from '../../types/machine';
import { Button } from '../shared/Button';
import { NumberInput } from '../shared/NumberInput';

type Sample = [number, number, number];
const rowLabel = 'Y (px)';
const xLabel = 'X (px)';
const heightLabel = 'Z (mm)';
const axis = [' X (mm)', ' Y (mm)'];

function HeightPlot({ points }: { points: Sample[] }) {
  const [row, setRow] = useState(points[0][1]);
  const lo = points[0][1], hi = points[points.length - 1][1];
  const start = points[0][2], end = points[points.length - 1][2];
  const i = Math.max(1, points.findIndex(p => p[1] >= row));
  const a = points[i - 1], b = points[i];
  const t = (row - a[1]) / (b[1] - a[1]);
  const x = a[0] + t * (b[0] - a[0]), z = a[2] + t * (b[2] - a[2]);
  const px = (v: number) => 6 + (v - lo) / (hi - lo) * 228;
  const py = (v: number) => 94 - (v - Math.min(start, end)) / Math.abs(end - start) * 88;
  return <>
    <svg viewBox="0 0 240 100" className="block w-full" aria-hidden="true">
      <polyline fill="none" stroke="currentColor" points={points.map(p => [px(p[1]),py(p[2])].join(',')).join(' ')} />
      <circle cx={px(row)} cy={py(z)} r={4} className="fill-bb-text" />
    </svg>
    <p className="text-hint">{rowLabel} {lo.toFixed(2)} – {hi.toFixed(2)} · {heightLabel} {start.toFixed(2)} → {end.toFixed(2)}</p>
    <NumberInput label={rowLabel} min={lo} max={hi} step={0.1} value={row} commit="blur"
      onChange={value => setRow(Math.max(lo, Math.min(hi, value)))} />
    <p className="tabular-nums">{xLabel} {x.toFixed(2)} · {heightLabel} {z.toFixed(3)}</p>
  </>;
}

export function BslCalibration({ profileId, galvo }: { profileId: string; galvo: GalvoProfileSettings }) {
  const { t } = useTranslation();
  const connected = useMachineStore(s => s.sessionState !== 'disconnected');
  const reload = useMachineStore(s => s.loadProfiles);
  const [samples, setSamples] = useState<Sample[]>();
  const [error, setError] = useState('');
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState('');
  const initial: [number, number] = [galvo.pointer_offset_x_mm ?? 0, galvo.pointer_offset_y_mm ?? 0];
  const [edit, setEdit] = useState<[number, number]>();
  const values = edit ?? initial;
  const valid = Math.hypot(...values) <= 5;
  async function inspect() {
    setError('');
    try {
      const table = await machineService.bslHeightPoints(profileId);
      setSamples([...table].sort((a,b) => a[1] - b[1]));
    } catch (e) { setError(String(e)); }
  }
  async function save() {
    if (!edit || saving || connected || !valid) return;
    setSaving(true);
    try {
      await machineService.setBslPointer(profileId, edit);
      await reload();
      setEdit(undefined);
      setMessage(t('dialog.device_settings.saved'));
    } catch (e) { setMessage(String(e)); }
    finally { setSaving(false); }
  }
  const title = t('dialog.device_settings.bsl_pointer');
  return <>
    <details className="space-y-1">
      <summary>{title}</summary>
      <p className="text-hint">{t('dialog.device_settings.bsl_pointer_help')}</p>
      <fieldset disabled={connected || saving} className="min-w-0 space-y-1">
        {values.map((value, i) => <NumberInput key={i} label={title + axis[i]} value={value}
          min={-5} max={5} step={0.01} commit="blur" onChange={v => {
            setMessage('');
            setEdit(i ? [values[0], v] : [v, values[1]]);
          }} />)}
        {edit && !valid && <p role="alert" className="text-bb-warning-fg">{t('dialog.device_settings.bsl_pointer_help')}</p>}
        {edit && <div className="flex gap-1">
          <Button disabled={!valid} onClick={() => void save()}>{t('common.save')}</Button>
          <Button onClick={() => setEdit(undefined)}>{t('common.cancel')}</Button>
        </div>}
      </fieldset>
      {message && <p role="status">{message}</p>}
    </details>
    <details className="space-y-1" onToggle={e => { if (e.currentTarget.open && !samples) void inspect(); }}>
      <summary>{t('dialog.device_settings.bsl_setup_height_table')}</summary>
      <p className="text-hint">{t('dialog.device_settings.bsl_table_help')}</p>
      {error && <p role="alert">{error}</p>}
      {samples && (samples.length > 1 ? <HeightPlot points={samples} /> : <p>{t('panels.machine.camera.focus_no_height_table')}</p>)}
    </details>
  </>;
}

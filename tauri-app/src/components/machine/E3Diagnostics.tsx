import { useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { machineService } from '../../services/machineService';
import { DialogButton } from '../shared/DialogPrimitives';
import { NumberStepper } from '../shared/NumberStepper';

const sourceModel = 'E3 10W';
const formatMm = (mm: number | string) => mm + ' mm';
const hexWord = (word: number) => '0x' + word.toString(16).padStart(4, '0');

type Reading = Awaited<ReturnType<typeof machineService.readE3Status>>;
type Timing = Awaited<ReturnType<typeof machineService.previewE3Timing>>;
type Lens = Awaited<ReturnType<typeof machineService.inspectE3Lens>>;
type StatusAction = Promise<void>;

export function E3Status({ candidateId, disabled, run }: {
  candidateId: string;
  disabled: boolean;
  run: (action: () => StatusAction) => StatusAction;
}) {
  const { t } = useTranslation();
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [reading, setReading] = useState<Reading>();
  const [error, setError] = useState('');
  async function read() {
    if (busy || disabled || !confirmed) return;
    setReading(undefined);
    setConfirmed(false);
    setBusy(true);
    setError('');
    try {
      setReading(await machineService.readE3Status(candidateId));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  return <div className="space-y-1 text-hint">
    <label className="flex items-center gap-2">
      <input type="checkbox" disabled={busy || disabled} checked={confirmed}
        onChange={e => setConfirmed(e.target.checked)} />
      {t('presetChecks.confirm')}
    </label>
    <DialogButton disabled={busy || disabled || !confirmed} onClick={() => void run(read)}>
      {t('dialog.onboarding.read_status')}
    </DialogButton>
    {reading && <output className="block font-mono" dir="ltr">
      {t('presetChecks.raw')} · {reading.activity} / {reading.flag} / {hexWord(reading.buffer_word)}
    </output>}
    {error && <div role="alert" className="text-bb-warning-fg">{error}</div>}
  </div>;
}

const fixed = (mm: number) => mm.toFixed(4);
const rmsLabel = 'RMS';
const peakLabel = 'max';
const pairLabel = (prefix: string, values: number[]) => prefix + ' (' + values.map(fixed).join(', ') + ') mm';
const measure = (value: number) => formatMm(fixed(value));

function LensMap({ lens }: { lens: Lens }) {
  const { t } = useTranslation();
  return <div className="space-y-2">
    <p>{formatMm(lens.field_mm)} · {t('presetChecks.deviation')}</p>
    {lens.deviations.map((grid, i) => {
      const side = Math.sqrt(grid.tiles_mm.length);
      const size = lens.grids[i];
      return <div key={i} dir="ltr" className="flex flex-wrap items-center gap-2 tabular-nums">
        <svg aria-hidden="true" width="86" height="86" viewBox={['0 0', side, side].join(' ')}>
          {grid.tiles_mm.map((mm, j) => <rect key={j} x={j % side} y={Math.floor(j / side)}
            width={0.94} height={0.94} fill="currentColor"
            opacity={grid.peak_mm ? 0.08 + 0.92 * mm / grid.peak_mm : 0.08} />)}
        </svg>
        <div className="min-w-0 break-words">
          <div>{size} × {size} · {rmsLabel} {measure(grid.rms_mm)}</div>
          <div>{peakLabel} {measure(grid.peak_mm)} {pairLabel('@', grid.peak_xy_mm)}</div>
          <div>{pairLabel('Δ', grid.peak_delta_mm)}</div>
        </div>
      </div>;
    })}
  </div>;
}

export function E3Preview({ field }: { field: 70 | 150 }) {
  const { t } = useTranslation();
  const [values, setValues] = useState({ khz: '40', width: '5', lift: '0' });
  const [timing, setTiming] = useState<Timing>();
  const [error, setError] = useState('');
  const [lens, setLens] = useState<Lens>();
  const [lensError, setLensError] = useState('');
  const lensRequest = useRef(0);
  const timingRequest = useRef(0);
  const preview = async () => {
    const id = ++timingRequest.current;
    setTiming(undefined);
    setError('');
    try {
      if (Object.values(values).some(value => !value.trim())) throw new Error();
      const result = await machineService.previewE3Timing(Number(values.khz), Number(values.width), Number(values.lift));
      if (id === timingRequest.current) setTiming(result);
    } catch (e) {
      if (id === timingRequest.current) {
        setError(String(e).includes('pulse_too_long')
          ? 'Q ≤ 90% × T · Q ↓'
          : '40–200 kHz · Q 1–20 µs · ΔZ −5…+5 mm');
      }
    }
  };
  const inspect = async (file?: File) => {
    const id = ++lensRequest.current;
    setLens(undefined);
    setLensError('');
    if (!file) return;
    try {
      if (file.size > 2 * 1024 * 1024 || !/\.cor$/i.test(file.name)) throw new Error();
      const data = await file.arrayBuffer();
      const result = await machineService.inspectE3Lens(Array.from(new Uint8Array(data)), field);
      if (id === lensRequest.current) setLens(result);
    } catch (e) {
      if (id === lensRequest.current) setLensError(t(String(e).includes('wrong_field') ? 'presetChecks.wrong_field' : 'presetChecks.invalid'));
    }
  };
  const input = (key: keyof typeof values, label: string, min: number, max: number) => (
    <label key={key} className="min-w-0">
      {label}
      <NumberStepper containerClassName="w-full"
        className="w-full min-w-0 h-bb-control rounded-bb-control border border-bb-control-border bg-bb-input px-2 text-right text-label tabular-nums text-bb-text"
        value={values[key]} min={min} max={max} step="any" onChange={e => {
          ++timingRequest.current;
          setValues({ ...values, [key]: e.target.value });
          setTiming(undefined);
          setError('');
        }} />
    </label>
  );
  const previewLabel = t('menus.view.preview') + ' · Q / ΔZ';
  const fields = [
    input('khz', t('dialog.preview.galvo_frequency'), 40, 200),
    input('width', 'Q (µs)', 1, 20),
    input('lift', 'ΔZ (mm)', -5, 5),
  ];
  const summary = timing && timing[0].period_ticks + ' / ' + timing[0].high_ticks + ' · ΔZ ' + timing[1];
  return <details className="space-y-2 rounded-bb-control border border-bb-border p-2 text-hint">
    <summary className="cursor-pointer font-medium">{sourceModel} · {t('presetChecks.offline')}</summary>
    <div>{t('dialog.onboarding.simulation_note')}</div>
    <div className="grid grid-cols-3 gap-2">
      {fields}
    </div>
    <DialogButton onClick={() => void preview()}>{previewLabel}</DialogButton>
    {error && <div role="alert" className="text-bb-warning-fg">{error}</div>}
    {timing && <output className="block tabular-nums">
      {t('presetChecks.ticks')} · {summary}
      <span className="block">{t('laserChecks.q_percent')} · {(100 * timing[0].high_ticks / timing[0].period_ticks).toFixed(2)}%</span>
    </output>}
    <label className="block border-t border-bb-border pt-2">
      {t('presetChecks.lens')} · {formatMm(field)}
      <input className="block w-full py-1" type="file" accept=".cor" onChange={e => void inspect(e.target.files?.[0])} />
    </label>
    {lens && <LensMap lens={lens} />}
    {lensError && <div role="alert" className="text-bb-warning-fg">{lensError}</div>}
  </details>;
}

import { useTranslation } from 'react-i18next';
import type { RasterSettings } from '../../types/project';
import { fillAngles } from '../../utils/fillAngles';
import { NumberInput } from '../shared/NumberInput';

export function FillAngles({ raster, onChange }: {
  raster: RasterSettings;
  onChange: (settings: RasterSettings) => void;
}) {
  const { t } = useTranslation();
  const { count, increment, sequence, sweeps } = fillAngles(raster);
  const mode = count <= 1 ? 'single' : count === 2 && increment === 90 ? 'cross' : 'multiple';
  const setAngles = (angle_passes: number, angle_increment_deg: number) =>
    onChange({ ...raster, crosshatch: angle_passes === 2 && angle_increment_deg === 90,
      angle_passes, angle_increment_deg });
  return (
    <div className="col-span-full flex flex-col gap-2">
      <label className="flex items-center justify-between gap-2 text-xs">
        {t('marking.angles')}
        <select className="min-w-0 rounded border border-bb-border bg-bb-input px-2 py-1"
          value={mode} onChange={event => {
            if (event.target.value === 'single') setAngles(1, increment);
            else if (event.target.value === 'cross') setAngles(2, 90);
            else setAngles(3, 60);
          }}>
          <option value="single">{t('marking.single')}</option>
          <option value="cross">{t('panels.sub_layer_stack.cross_hatch')}</option>
          <option value="multiple">{t('marking.multiple')}</option>
        </select>
      </label>
      {mode !== 'single' && <>
        <NumberInput commit="blur" label={t('marking.count')} min={2} max={36}
          value={count} onChange={v => {
            const n = Math.round(v);
            // Keep even spacing as the count changes, including after rounding
            // a repeating decimal (e.g. 180 / 7) to the displayed precision.
            const even = Math.abs(increment - 180 / count) <= 0.0005;
            setAngles(n, even ? Number((180 / n).toFixed(3)) : increment);
          }} />
        <NumberInput commit="blur" label={t('panels.sub_layer_stack.depth_angle_increment')}
          min={0.001} max={359.999} step={1} value={increment} onChange={v => setAngles(count, v)} />
        <p className="text-xs text-bb-text-muted">{sequence} · {t('marking.sweeps', { total: sweeps })}</p>
      </>}
    </div>
  );
}

import { useTranslation } from 'react-i18next';
import type { RasterSettings } from '../../types/project';
import { fillAngles } from '../../utils/fillAngles';
import { NumberInput } from '../shared/NumberInput';
import { Select } from '../shared/Select';

const ANGLES_SINGLE = 'single';
const ANGLES_CROSS = 'cross';
const ANGLES_MULTIPLE = 'multiple';

export function FillAngles({ raster, onChange, fieldWidthClassName }: {
  raster: RasterSettings;
  onChange: (settings: RasterSettings) => void;
  /** Width of the number boxes, to line up with the rows around them (default: NumberInput's own). */
  fieldWidthClassName?: string;
}) {
  const { t } = useTranslation();
  const { count, increment, sequence, sweeps } = fillAngles(raster);
  const mode = count <= 1 ? 'single' : count === 2 && increment === 90 ? 'cross' : 'multiple';
  const setAngles = (angle_passes: number, angle_increment_deg: number) =>
    onChange({ ...raster, crosshatch: angle_passes === 2 && angle_increment_deg === 90,
      angle_passes, angle_increment_deg });
  return (
    <div className="col-span-full flex flex-col gap-2">
      <Select
        label={t('marking.angles')}
        value={mode}
        options={[
          { value: ANGLES_SINGLE, label: t('marking.single') },
          { value: ANGLES_CROSS, label: t('panels.sub_layer_stack.cross_hatch') },
          { value: ANGLES_MULTIPLE, label: t('marking.multiple') },
        ]}
        onChange={value => {
          // Like a native select, picking the shown choice again changes nothing.
          if (value === mode) return;
          if (value === 'single') setAngles(1, increment);
          else if (value === 'cross') setAngles(2, 90);
          else setAngles(3, 60);
        }}
      />
      {mode !== 'single' && <>
        <NumberInput commit="blur" label={t('marking.count')} min={2} max={36}
          inputWidthClassName={fieldWidthClassName}
          value={count} onChange={v => {
            const n = Math.round(v);
            // Keep even spacing as the count changes, including after rounding
            // a repeating decimal (e.g. 180 / 7) to the displayed precision.
            const even = Math.abs(increment - 180 / count) <= 0.0005;
            setAngles(n, even ? Number((180 / n).toFixed(3)) : increment);
          }} />
        <NumberInput commit="blur" label={t('panels.sub_layer_stack.depth_angle_increment')}
          inputWidthClassName={fieldWidthClassName}
          min={0.001} max={359.999} step={1} value={increment} onChange={v => setAngles(count, v)} />
        <p className="m-0 text-hint text-bb-text-muted">{sequence} · {t('marking.sweeps', { total: sweeps })}</p>
      </>}
    </div>
  );
}

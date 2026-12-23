import { useTranslation } from 'react-i18next';
import type { VectorSettings } from '../../types/project';
import {
  type DisplayUnit, displayLineInterval, displayToMm, labelWithUnit, lengthStep, lengthUnitLabel,
} from '../../utils/lengthUnits';
import { NumberInput } from '../shared/NumberInput';
import { Select } from '../shared/Select';
import { Toggle } from '../shared/Toggle';

interface PerforationFieldsProps {
  settings: VectorSettings;
  speedMmMin: number;
  displayUnit: DisplayUnit;
  onChange: (settings: VectorSettings) => void;
}

const MIN_LENGTH_MM = 0.001;
const TIME_UNIT = 'ms';
const PHASES = [
  { phase: 'on', timing: 'perforation_on_ms' },
  { phase: 'off', timing: 'perforation_off_ms' },
] as const;

export function PerforationFields({ settings, speedMmMin, displayUnit, onChange }: PerforationFieldsProps) {
  const { t } = useTranslation();
  const label = t('panels.sub_layer_stack.perforation');
  const lengths = settings.perforation_lengths_mm;
  const lengthUnit = lengthUnitLabel(displayUnit);
  const mmPerMs = speedMmMin / 60_000;
  const canConvert = Number.isFinite(mmPerMs) && mmPerMs > 0 && (
    lengths
      ? Number.isFinite(Math.max(lengths.on, lengths.off) / mmPerMs)
      : Math.min(settings.perforation_on_ms, settings.perforation_off_ms) * mmPerMs >= MIN_LENGTH_MM
  );
  const update = (patch: Partial<VectorSettings>) => onChange({ ...settings, ...patch });

  // Change both phases in one undo step, without rounding through the displayed values.
  function switchUnit(unit: string) {
    if (unit === TIME_UNIT && lengths) {
      update({
        perforation_on_ms: lengths.on / mmPerMs,
        perforation_off_ms: lengths.off / mmPerMs,
        perforation_lengths_mm: null,
      });
    } else if (unit === lengthUnit && !lengths) {
      update({
        perforation_lengths_mm: {
          on: settings.perforation_on_ms * mmPerMs,
          off: settings.perforation_off_ms * mmPerMs,
        },
      });
    }
  }

  return (
    <>
      <div className="flex items-center gap-3">
        <Toggle
          className="min-w-0 flex-1"
          label={label}
          checked={settings.perforation_enabled}
          onChange={(perforation_enabled) =>
            update({
              perforation_enabled,
              ...(perforation_enabled ? { dot_mode_enabled: false } : {}),
            })
          }
        />
        {settings.perforation_enabled && (
          <Select
            hideLabel
            label={`${label} · ${t('dialog.settings.display_unit')}`}
            value={lengths ? lengthUnit : TIME_UNIT}
            options={[{ value: lengthUnit, label: lengthUnit }, { value: TIME_UNIT, label: TIME_UNIT }]}
            disabled={!canConvert}
            onChange={switchUnit}
            selectClassName="w-20"
          />
        )}
      </div>
      {settings.perforation_enabled && PHASES.map(({ phase, timing }) => {
        return lengths ? (
          <NumberInput
            key={phase}
            commit="blur"
            wrapLabel
            label={labelWithUnit(t(phase === 'on' ? 'common.on' : 'common.off'), lengthUnit)}
            value={displayLineInterval(lengths[phase], displayUnit)}
            min={displayLineInterval(MIN_LENGTH_MM, displayUnit)}
            step={lengthStep(displayUnit, 0.01, 0.001)}
            onChange={(value) => update({
              perforation_lengths_mm: {
                ...lengths,
                [phase]: Math.max(MIN_LENGTH_MM, displayToMm(value, displayUnit)),
              },
            })}
          />
        ) : (
          <NumberInput
            key={phase}
            commit="blur"
            wrapLabel
            label={t(phase === 'on' ? 'panels.layers.quick_edit.on_ms' : 'panels.layers.quick_edit.off_ms')}
            value={Number(settings[timing].toFixed(6))}
            min={settings[timing] > 0 ? Math.min(1, settings[timing]) : 1}
            max={Math.max(1000, settings[timing])}
            step={1}
            onChange={(value) => update({ [timing]: value })}
          />
        );
      })}
    </>
  );
}

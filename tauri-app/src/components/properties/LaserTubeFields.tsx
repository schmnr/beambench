import { useTranslation } from 'react-i18next';
import type { CutEntry, LaserTube, LaserTubeSettings, SecondTubePower } from '../../types/project';
import { CommitRangeInput } from '../shared/CommitRangeInput';
import { NumberInput } from '../shared/NumberInput';
import { Select } from '../shared/Select';

const TUBE_FIRST: LaserTube = 'first';
const TUBE_SECOND: LaserTube = 'second';
const TUBE_BOTH: LaserTube = 'both';

interface LaserTubeControlProps {
  /** The laser is set up with two tubes. */
  twoTubes: boolean;
  settings?: LaserTubeSettings | null;
  onChange: (settings: LaserTubeSettings | null) => void;
}

/**
 * Which tube of a two-tube laser burns a sub-layer. Shown on a laser with two
 * tubes, and for a sub-layer that already asks for the second one.
 */
export function LaserTubeControl({ twoTubes, settings, onChange }: LaserTubeControlProps) {
  const { t } = useTranslation();
  const tube = settings?.tube ?? TUBE_FIRST;
  if (!twoTubes && tube === TUBE_FIRST) return null;

  return (
    <div className="flex flex-col gap-1" data-cut-control="advanced" data-testid="laser-tube-control">
      <Select
        testId="laser-tube-select"
        label={t('panels.sub_layer_stack.laser_tube')}
        value={tube}
        options={[
          { value: TUBE_FIRST, label: t('panels.sub_layer_stack.laser_tube_first') },
          { value: TUBE_SECOND, label: t('panels.sub_layer_stack.laser_tube_second') },
          { value: TUBE_BOTH, label: t('panels.sub_layer_stack.laser_tube_both') },
        ]}
        onChange={(value) => onChange(value === TUBE_FIRST ? null : { tube: value as LaserTube })}
      />
      {!twoTubes && (
        <p className="text-hint text-bb-warning-fg" data-testid="laser-tube-one-tube">
          {t('dialog.preflight.advisories.second_tube_ignored.message')}
        </p>
      )}
    </div>
  );
}

interface SecondTubePowerFieldsProps {
  entry: CutEntry;
  step: number;
  fieldWidthClassName: string;
  /** May return a promise that settles once the project has the value. */
  onChange: (settings: LaserTubeSettings) => unknown;
}

/** The second tube's own powers while both burn. Until set, it follows the first. */
export function SecondTubePowerFields({ entry, step, fieldWidthClassName, onChange }: SecondTubePowerFieldsProps) {
  const { t } = useTranslation();
  if (entry.laser_tube?.tube !== TUBE_BOTH) return null;

  const power = entry.laser_tube.second ?? {
    power_percent: entry.power_percent,
    power_min_percent: entry.power_min_percent,
  };
  const minimum = Math.min(power.power_min_percent, power.power_percent);
  const save = (second: SecondTubePower) => onChange({ tube: TUBE_BOTH, second });

  return (
    <>
      <div data-cut-control="power">
        <CommitRangeInput
          label={t('panels.sub_layer_stack.tube_2_power_percent')}
          value={power.power_percent}
          onCommit={(power_percent) =>
            save({ power_percent, power_min_percent: Math.min(minimum, power_percent) })
          }
          min={0}
          max={100}
          step={step}
          inputWidthClassName={fieldWidthClassName}
          testId={`sub-layer-tube-2-power-slider-${entry.id}`}
        />
      </div>
      <div data-cut-control="advanced">
        <NumberInput
          commit="blur"
          label={t('panels.sub_layer_stack.tube_2_min_power_percent')}
          value={minimum}
          onChange={(value) =>
            save({
              power_percent: power.power_percent,
              power_min_percent: Math.max(0, Math.min(value, power.power_percent)),
            })
          }
          min={0}
          max={power.power_percent}
          step={1}
          inputWidthClassName={fieldWidthClassName}
          testId={`sub-layer-tube-2-min-power-${entry.id}`}
        />
      </div>
    </>
  );
}

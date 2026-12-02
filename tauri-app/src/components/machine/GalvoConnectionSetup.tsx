import { open } from '@tauri-apps/plugin-dialog';
import { useTranslation } from 'react-i18next';
import { useAppStore } from '../../stores/appStore';
import { useMachineStore } from '../../stores/machineStore';
import type { GalvoConnectionOptions, GalvoSourceKind } from '../../types/machine';
import { lengthUnitLabel, mmToDisplay, roundDisplayLength } from '../../utils/lengthUnits';
import { Select } from '../shared/Select';

const SOURCE_FIBER: GalvoSourceKind = 'fiber';
const SOURCE_CO2: GalvoSourceKind = 'co2';
const SWAP_XY = 'swap_xy';
const FLIP_X = 'flip_x';
const FLIP_Y = 'flip_y';
type OrientationKey = typeof SWAP_XY | typeof FLIP_X | typeof FLIP_Y;

export const EMPTY_GALVO_CONNECTION_OPTIONS: GalvoConnectionOptions = {
  // Never preselected: the user must say which laser source the machine has.
  source_kind: null,
  swap_xy: false,
  flip_x: false,
  flip_y: false,
  correction_file: null,
  first_use_acknowledged: false,
};

/**
 * The few choices a galvo connection needs: the laser source, how the field
 * is oriented, and an optional lens correction file. Also the control that
 * resets the first-use checks.
 */
export function GalvoConnectionSetup({
  options,
  onChange,
  fieldWidthMm,
  fieldHeightMm,
  needsFirmware,
  disabled = false,
}: {
  options: GalvoConnectionOptions;
  onChange: (options: GalvoConnectionOptions) => void;
  fieldWidthMm: number;
  fieldHeightMm: number;
  needsFirmware: boolean;
  disabled?: boolean;
}) {
  const { t } = useTranslation();
  const displayUnit = useAppStore((state) => state.settings?.display_unit ?? 'mm');
  const jobActive = useMachineStore((state) => state.jobProgress !== null);
  const resetChecks = useMachineStore((state) => state.resetGalvoFirstUseChecks);

  const chooseCorrectionFile = async () => {
    const path = await open({
      multiple: false,
      filters: [{ name: t('controller_choice.galvo_correction_file'), extensions: ['cor'] }],
    });
    if (typeof path === 'string') onChange({ ...options, correction_file: path });
  };

  const checkbox = (key: OrientationKey, label: string) => (
    <label className="flex items-center gap-2 text-xs text-bb-text">
      <input
        type="checkbox"
        checked={options[key]}
        disabled={disabled}
        onChange={(event) => onChange({ ...options, [key]: event.target.checked })}
        data-testid={`galvo-setup-${key}`}
      />
      <span>{label}</span>
    </label>
  );

  return (
    <div className="space-y-2" data-testid="galvo-connection-setup">
      <p
        role="note"
        className="rounded border border-bb-warning-border bg-bb-warning-bg px-3 py-2 text-xs text-bb-warning-fg"
      >
        {t('controller_choice.galvo_untested_notice')}
      </p>
      {needsFirmware && (
        <p
          role="alert"
          data-testid="galvo-needs-firmware"
          className="rounded border border-bb-warning-border bg-bb-warning-bg px-3 py-2 text-xs text-bb-warning-fg"
        >
          {t('controller_choice.galvo_needs_firmware')}
        </p>
      )}
      <Select
        label={t('controller_choice.galvo_source')}
        value={options.source_kind ?? ''}
        options={[
          { value: '', label: t('controller_choice.galvo_source_choose') },
          { value: SOURCE_FIBER, label: t('controller_choice.galvo_source_fiber') },
          { value: SOURCE_CO2, label: t('controller_choice.galvo_source_co2') },
        ]}
        onChange={(value) =>
          onChange({ ...options, source_kind: value === '' ? null : (value as GalvoSourceKind) })
        }
        disabled={disabled}
      />
      <p className="text-xs text-bb-text-muted">
        {t('controller_choice.galvo_field_size', {
          width: roundDisplayLength(mmToDisplay(fieldWidthMm, displayUnit), displayUnit),
          height: roundDisplayLength(mmToDisplay(fieldHeightMm, displayUnit), displayUnit),
          unit: lengthUnitLabel(displayUnit),
        })}
      </p>
      <div className="space-y-1">
        {checkbox(SWAP_XY, t('controller_choice.galvo_swap_xy'))}
        {checkbox(FLIP_X, t('controller_choice.galvo_flip_x'))}
        {checkbox(FLIP_Y, t('controller_choice.galvo_flip_y'))}
        <p className="text-xs text-bb-text-muted">{t('controller_choice.galvo_orientation_hint')}</p>
      </div>
      <div className="space-y-1 text-xs">
        <div className="text-bb-text">{t('controller_choice.galvo_correction_file')}</div>
        <div className="break-all text-bb-text-muted" data-testid="galvo-correction-file">
          {options.correction_file ?? t('controller_choice.galvo_correction_none')}
        </div>
        <div className="flex gap-1">
          <button
            type="button"
            className="rounded border border-bb-border bg-bb-bg px-2 py-1 text-xs text-bb-text hover:bg-bb-hover disabled:opacity-60"
            disabled={disabled}
            onClick={() => void chooseCorrectionFile()}
          >
            {t('controller_choice.galvo_correction_choose')}
          </button>
          {options.correction_file && (
            <button
              type="button"
              className="rounded border border-bb-border bg-bb-bg px-2 py-1 text-xs text-bb-text hover:bg-bb-hover disabled:opacity-60"
              disabled={disabled}
              onClick={() => onChange({ ...options, correction_file: null })}
            >
              {t('controller_choice.galvo_correction_clear')}
            </button>
          )}
        </div>
      </div>
      <div className="space-y-1 border-t border-bb-border pt-2 text-xs">
        <button
          type="button"
          className="rounded border border-bb-border bg-bb-bg px-2 py-1 text-xs text-bb-text hover:bg-bb-hover disabled:opacity-60"
          disabled={jobActive}
          onClick={() => void resetChecks()}
          data-testid="galvo-reset-first-use"
        >
          {t('controller_choice.galvo_reset_checks')}
        </button>
        <p className="text-bb-text-muted">{t('controller_choice.galvo_reset_checks_hint')}</p>
      </div>
    </div>
  );
}

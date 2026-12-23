import { useState } from 'react';
import type { ControllerSetup } from '../../types/onboarding';
import { open } from '@tauri-apps/plugin-dialog';
import { useTranslation } from 'react-i18next';
import { GalvoFieldCalibrationDialog } from '../dialogs/GalvoFieldCalibrationDialog';
import { useOnboardingHost } from '../dialogs/LaserOnboardingDialog';
import { GalvoConfigImportReview } from './GalvoConfigImportReview';
import { blankDossier } from '../../stores/onboardingStore';
import { useAppStore } from '../../stores/appStore';
import { useMachineStore } from '../../stores/machineStore';
import { machineService } from '../../services/machineService';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import type {
  GalvoConfigImportReport,
  GalvoConnectionOptions,
  GalvoSourceKind,
} from '../../types/machine';
import { lengthUnitLabel, mmToDisplay, roundDisplayLength } from '../../utils/lengthUnits';
import { Select } from '../shared/Select';
import { Toggle } from '../shared/Toggle';
import { DialogButton, DialogNotice, DIALOG_TONE } from '../shared/DialogPrimitives';

const SOURCE_FIBER: GalvoSourceKind = 'fiber';
const SOURCE_CO2: GalvoSourceKind = 'co2';
const SOURCE_UV: GalvoSourceKind = 'uv';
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
 * is oriented, and an optional lens correction file.
 */
export function GalvoConnectionSetup({
  options,
  onChange,
  fieldWidthMm,
  fieldHeightMm,
  needsFirmware,
  onSetup,
  onScan,
  usbPath = '',
  disabled = false,
}: {
  options: GalvoConnectionOptions;
  onChange: (options: GalvoConnectionOptions) => void;
  fieldWidthMm: number;
  fieldHeightMm: number;
  needsFirmware: boolean;
  onSetup?: (target: ControllerSetup) => void;
  onScan?: () => void;
  usbPath?: string;
  disabled?: boolean;
}) {
  const { t } = useTranslation();
  const { openJcz } = useOnboardingHost();
  const displayUnit = useAppStore((state) => state.settings?.display_unit ?? 'mm');
  const activeProfileId = useMachineStore((state) => state.activeProfileId);
  const [fieldCalOpen, setFieldCalOpen] = useState(false);
  const [importReport, setImportReport] = useState<GalvoConfigImportReport | null>(null);
  const [importError, setImportError] = useState<string | null>(null);
  const [applyingImport, setApplyingImport] = useState(false);
  const [referencedCorFile, setReferencedCorFile] = useState<string | null>(null);

  const reportLaser = () => openJcz({
    ...blankDossier(),
    motion_kind: 'galvo',
    laser_sources: options.source_kind ?? '',
    workspace_mm: usbPath && fieldWidthMm > 0 && fieldHeightMm > 0 ? [fieldWidthMm, fieldHeightMm] : null,
  }, usbPath, onSetup);

  const importGalvoConfig = async () => {
    setImportError(null);
    try {
      const path = await machineService.pickGalvoConfigFilePath();
      if (!path) return;
      const report = await machineService.importGalvoConfigFile(path);
      setImportReport(report);
    } catch (error) {
      setImportError(localizeBackendMessage(backendErrorMessage(error)));
    }
  };

  const confirmGalvoConfigImport = async () => {
    if (!importReport) return;
    setApplyingImport(true);
    setImportError(null);
    try {
      if (activeProfileId) {
        const saved = await machineService.applyGalvoConfigImport(
          importReport.config,
          activeProfileId,
        );
        useMachineStore.setState((current) => ({
          profiles: (current.profiles ?? []).map((profile) =>
            profile.id === saved.id ? saved : profile,
          ),
        }));
      }
      const imported = importReport.config;
      const nextSource =
        imported.source_kind === 'fiber' ||
        imported.source_kind === 'co2' ||
        imported.source_kind === 'uv'
          ? imported.source_kind
          : options.source_kind;
      onChange({
        ...options,
        source_kind: nextSource,
        swap_xy: imported.swap_xy ?? options.swap_xy,
        flip_x: imported.flip_x ?? options.flip_x,
        flip_y: imported.flip_y ?? options.flip_y,
      });
      setReferencedCorFile(imported.referenced_cor_file ?? null);
      setImportReport(null);
    } catch (error) {
      setImportError(localizeBackendMessage(backendErrorMessage(error)));
    } finally {
      setApplyingImport(false);
    }
  };

  const chooseCorrectionFile = async () => {
    const path = await open({
      multiple: false,
      filters: [{ name: t('controller_choice.galvo_correction_file'), extensions: ['cor'] }],
    });
    if (typeof path === 'string') onChange({ ...options, correction_file: path });
  };

  const checkbox = (key: OrientationKey, label: string) => (
    <Toggle
      label={label}
      checked={options[key]}
      disabled={disabled}
      onChange={(checked) => onChange({ ...options, [key]: checked })}
      testId={`galvo-setup-${key}`}
    />
  );

  return (
    <div className="space-y-2" data-testid="galvo-connection-setup">
      <p
        role="note"
        className="rounded-bb-control border border-bb-warning-border bg-bb-warning-bg px-3 py-2 text-label text-bb-warning-fg"
      >
        {t('controller_choice.galvo_untested_notice')}
      </p>
      <div className="flex flex-wrap gap-1.5">
        {onScan && <DialogButton onClick={onScan}>{t('dialog.onboarding.title_scan')}</DialogButton>}
        <DialogButton onClick={reportLaser}>{t('dialog.device_settings.bsl_setup_send_details')}</DialogButton>
        <DialogButton
          disabled={disabled}
          onClick={() => void importGalvoConfig()}
          data-testid="galvo-import-config"
        >
          {t('dialog.galvo_config_import.button')}
        </DialogButton>
      </div>
      {importError && !importReport && (
        <DialogNotice tone={DIALOG_TONE.error} role="alert" testId="galvo-import-config-error">
          {importError}
        </DialogNotice>
      )}
      {needsFirmware && (
        <p
          role="alert"
          data-testid="galvo-needs-firmware"
          className="rounded-bb-control border border-bb-warning-border bg-bb-warning-bg px-3 py-2 text-label text-bb-warning-fg"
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
          { value: SOURCE_UV, label: t('controller_choice.galvo_source_uv') },
        ]}
        onChange={(value) =>
          onChange({ ...options, source_kind: value === '' ? null : (value as GalvoSourceKind) })
        }
        disabled={disabled}
        selectClassName="min-w-[12rem]"
      />
      <p className="text-hint text-bb-text-muted">
        {t('controller_choice.galvo_field_size', {
          width: roundDisplayLength(mmToDisplay(fieldWidthMm, displayUnit), displayUnit),
          height: roundDisplayLength(mmToDisplay(fieldHeightMm, displayUnit), displayUnit),
          unit: lengthUnitLabel(displayUnit),
        })}
      </p>
      <div>
        {checkbox(SWAP_XY, t('controller_choice.galvo_swap_xy'))}
        {checkbox(FLIP_X, t('controller_choice.galvo_flip_x'))}
        {checkbox(FLIP_Y, t('controller_choice.galvo_flip_y'))}
        <p className="text-hint text-bb-text-muted">{t('controller_choice.galvo_orientation_hint')}</p>
      </div>
      <div className="space-y-1 text-label">
        <div className="text-bb-text-muted">{t('controller_choice.galvo_correction_file')}</div>
        <div className="break-all text-hint text-bb-text-muted" data-testid="galvo-correction-file">
          {options.correction_file ?? t('controller_choice.galvo_correction_none')}
        </div>
        {referencedCorFile && !options.correction_file && (
          <p className="text-hint text-bb-accent" data-testid="galvo-referenced-cor-hint">
            {t('dialog.galvo_config_import.cor_file_next_step', { file: referencedCorFile })}
          </p>
        )}
        <div className="flex flex-wrap gap-1.5">
          <DialogButton disabled={disabled} onClick={() => void chooseCorrectionFile()}>
            {t('controller_choice.galvo_correction_choose')}
          </DialogButton>
          <DialogButton
            disabled={disabled}
            onClick={() => setFieldCalOpen(true)}
            data-testid="galvo-open-field-cal"
          >
            {t('dialog.galvo_field_cal.open_button')}
          </DialogButton>
          {options.correction_file && (
            <DialogButton
              tone="quiet"
              disabled={disabled}
              onClick={() => onChange({ ...options, correction_file: null })}
            >
              {t('controller_choice.galvo_correction_clear')}
            </DialogButton>
          )}
        </div>
      </div>
      {fieldCalOpen && (
        <GalvoFieldCalibrationDialog
          onClose={() => setFieldCalOpen(false)}
          initialFieldWidthMm={fieldWidthMm}
          initialFieldHeightMm={fieldHeightMm}
          swapXy={options.swap_xy}
          flipX={options.flip_x}
          flipY={options.flip_y}
          onJczCorSaved={(path) => onChange({ ...options, correction_file: path })}
        />
      )}
      {importReport && (
        <GalvoConfigImportReview
          report={importReport}
          applying={applyingImport}
          error={importError}
          onCancel={() => {
            setImportReport(null);
            setImportError(null);
          }}
          onConfirm={() => void confirmGalvoConfigImport()}
        />
      )}
    </div>
  );
}

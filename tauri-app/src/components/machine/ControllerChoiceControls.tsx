import { useEffect } from 'react';
import type { TFunction } from 'i18next';
import { useTranslation } from 'react-i18next';
import { useMachineStore } from '../../stores/machineStore';
import type {
  ControllerMismatchDecision,
  ControllerSelection,
  ExplicitControllerSelection,
  TransportKind,
} from '../../types/machine';
import { Select } from '../shared/Select';
import { DialogButton } from '../shared/DialogPrimitives';

const CANCEL_DECISION: ControllerMismatchDecision = 'cancel';

type ControllerSelectionValue =
  | 'auto_detect'
  | 'grbl'
  | 'fluid_nc'
  | 'grbl_hal'
  | 'laser_pecker'
  | 'xtool_m1'
  | 'xtool_d1'
  | 'xtool_v2'
  | 'marlin'
  | 'snapmaker'
  | 'smoothieware'
  | 'ruida'
  | 'lihuiyu'
  | 'jcz_galvo'
  | 'aliencell_wifi'
  | 'generic_grbl_compatible';

export function controllerSelectionValue(selection: ControllerSelection): ControllerSelectionValue {
  if (selection.mode === 'auto_detect') return 'auto_detect';
  if (selection.mode === 'generic_grbl_compatible') return 'generic_grbl_compatible';
  if (selection.mode === 'known_driver') {
    if (selection.driver === 'fluid_nc') return 'fluid_nc';
    if (selection.driver === 'grbl_hal') return 'grbl_hal';
    if (selection.driver === 'laser_pecker') return 'laser_pecker';
    if (selection.driver === 'xtool_d1') return 'xtool_d1';
    if (selection.driver === 'xtool_m1') return 'xtool_m1';
    if (selection.driver === 'xtool_v2') return 'xtool_v2';
    if (selection.driver === 'marlin') return 'marlin';
    if (selection.driver === 'snapmaker') return 'snapmaker';
    if (selection.driver === 'smoothieware') return 'smoothieware';
    if (selection.driver === 'ruida') return 'ruida';
    if (selection.driver === 'lihuiyu') return 'lihuiyu';
    if (selection.driver === 'jcz_galvo') return 'jcz_galvo';
    if (selection.driver === 'aliencell_wifi') return 'aliencell_wifi';
    return 'grbl';
  }
  return 'auto_detect';
}

export function controllerSelectionFromValue(value: string): ControllerSelection {
  switch (value) {
    case 'grbl':
    case 'fluid_nc':
    case 'grbl_hal':
    case 'laser_pecker':
    case 'xtool_d1':
    case 'xtool_m1':
    case 'xtool_v2':
    case 'marlin':
    case 'snapmaker':
    case 'smoothieware':
    case 'ruida':
    case 'lihuiyu':
    case 'jcz_galvo':
    case 'aliencell_wifi':
      return { mode: 'known_driver', driver: value };
    case 'generic_grbl_compatible':
      return { mode: 'generic_grbl_compatible' };
    default:
      return { mode: 'auto_detect' };
  }
}

function sameSelection(
  current: ControllerSelection,
  prompted: ExplicitControllerSelection,
): boolean {
  if (current.mode !== prompted.mode) return false;
  if (current.mode === 'known_driver' && prompted.mode === 'known_driver') {
    return current.driver === prompted.driver;
  }
  return true;
}

function decisionLabel(
  decision: ControllerMismatchDecision,
  detectedLabel: string,
  t: TFunction,
): string {
  switch (decision) {
    case 'use_detected':
      return t('controller_choice.use_detected', { controller: detectedLabel });
    case 'continue_selected_experimentally':
      return t('controller_choice.continue_experimental');
    case 'cancel':
      return t('common.cancel');
  }
}

export function ControllerChoiceControls({
  disabled = false,
  transportKind = 'serial',
}: {
  disabled?: boolean;
  transportKind?: Extract<TransportKind, 'serial' | 'tcp' | 'usb_packet'>;
}) {
  const { t } = useTranslation();
  const selection = useMachineStore((state) => state.controllerSelection);
  const challenge = useMachineStore((state) => state.controllerConnectionChallenge);
  const loading = useMachineStore((state) => state.loading);
  const setSelection = useMachineStore((state) => state.setControllerSelection);
  const continueConnection = useMachineStore((state) => state.continueControllerConnection);
  const resolution = challenge?.resolution;
  const detectedIdentity = challenge?.detected_identity;
  const detectedLabel =
    detectedIdentity?.firmware_identity ??
    detectedIdentity?.model ??
    t('controller_choice.unknown_controller');
  const detectedVersion = detectedIdentity?.firmware_version;

  const serialOptions = [
    { value: 'grbl', label: t('controller_choice.option_grbl') },
    { value: 'auto_detect', label: t('controller_choice.option_auto') },
    { value: 'fluid_nc', label: t('controller_choice.option_fluidnc') },
    { value: 'grbl_hal', label: t('controller_choice.option_grblhal') },
    { value: 'xtool_d1', label: t('controller_choice.option_xtool_d1') },
    { value: 'laser_pecker', label: t('controller_choice.option_laserpecker') },
    { value: 'marlin', label: t('controller_choice.option_marlin') },
    { value: 'snapmaker', label: t('controller_choice.option_snapmaker') },
    { value: 'smoothieware', label: t('controller_choice.option_smoothieware') },
    { value: 'ruida', label: t('controller_choice.option_ruida_usb') },
    { value: 'generic_grbl_compatible', label: t('controller_choice.option_generic') },
  ];
  const networkOptions = [
    { value: 'grbl', label: t('controller_choice.option_grbl') },
    { value: 'generic_grbl_compatible', label: t('controller_choice.option_generic') },
    { value: 'auto_detect', label: t('controller_choice.option_auto') },
    { value: 'fluid_nc', label: t('controller_choice.option_fluidnc') },
    { value: 'grbl_hal', label: t('controller_choice.option_grblhal') },
    { value: 'laser_pecker', label: t('controller_choice.option_laserpecker') },
    { value: 'xtool_d1', label: t('controller_choice.option_xtool_d1') },
    { value: 'xtool_m1', label: t('controller_choice.option_xtool_m1') },
    { value: 'xtool_v2', label: t('controller_choice.option_xtool_v2') },
    { value: 'ruida', label: t('controller_choice.option_ruida') },
    { value: 'aliencell_wifi', label: t('controller_choice.option_aliencell_wifi') },
  ];
  const usbOptions = [
    { value: 'lihuiyu', label: t('controller_choice.option_lihuiyu') },
    { value: 'jcz_galvo', label: t('controller_choice.option_jcz_galvo') },
  ];
  const options =
    transportKind === 'tcp'
      ? networkOptions
      : transportKind === 'usb_packet'
        ? usbOptions
        : serialOptions;

  useEffect(() => {
    const value = controllerSelectionValue(selection);
    const allowed =
      transportKind === 'tcp'
        ? [
            'auto_detect',
            'grbl',
            'generic_grbl_compatible',
            'fluid_nc',
            'grbl_hal',
            'laser_pecker',
            'xtool_m1',
            'xtool_d1',
            'xtool_v2',
            'ruida',
            'aliencell_wifi',
          ]
        : transportKind === 'usb_packet'
          ? ['lihuiyu', 'jcz_galvo']
          : [
              'auto_detect',
              'grbl',
              'fluid_nc',
              'grbl_hal',
              'laser_pecker',
              'xtool_d1',
              'marlin',
              'snapmaker',
              'smoothieware',
              'ruida',
              'generic_grbl_compatible',
            ];
    if (!allowed.includes(value)) {
      setSelection(
        transportKind === 'usb_packet'
          ? { mode: 'known_driver', driver: 'lihuiyu' }
          : { mode: 'auto_detect' },
      );
    }
  }, [selection, setSelection, transportKind]);

  const promptedSelection =
    resolution && resolution.outcome === 'mismatch_decision_required' ? resolution.selected : null;
  const selectionChanged =
    promptedSelection !== null && !sameSelection(selection, promptedSelection);
  const decisions =
    resolution && resolution.outcome === 'mismatch_decision_required' && !selectionChanged
      ? resolution.allowed_decisions
      : [];

  return (
    <div className="space-y-2" data-testid="controller-choice-controls">
      <Select
        label={t('controller_choice.controller')}
        value={controllerSelectionValue(selection)}
        options={options}
        onChange={(value) => setSelection(controllerSelectionFromValue(value))}
        disabled={disabled || loading}
        selectClassName="min-w-[12rem]"
      />
      {challenge && resolution && (
        <div
          className="space-y-2 rounded-bb-control border border-bb-warning-border bg-bb-warning-bg p-2.5"
          data-testid="controller-choice-challenge"
        >
          {detectedIdentity && (
            <div className="text-label font-medium text-bb-text">
              {t('controller_choice.detected', {
                controller: detectedLabel,
                version: detectedVersion ? ` ${detectedVersion}` : '',
              })}
            </div>
          )}
          <div className="text-label text-bb-warning-fg">
            {resolution.outcome === 'selection_required'
              ? t('controller_choice.selection_required')
              : resolution.outcome === 'mismatch_decision_required'
                ? t('controller_choice.mismatch')
                : resolution.outcome === 'blocked'
                  ? resolution.message
                  : t('controller_choice.choose_next_step')}
          </div>
          <div className="flex flex-wrap gap-1.5">
            {(resolution.outcome === 'selection_required' ||
              resolution.outcome === 'blocked' ||
              selectionChanged) && (
              <DialogButton
                tone="primary"
                disabled={loading}
                onClick={() => void continueConnection()}
              >
                {t('controller_choice.try_selection')}
              </DialogButton>
            )}
            {decisions.map((decision) => (
              <DialogButton
                key={decision}
                disabled={loading}
                onClick={() => void continueConnection(decision)}
              >
                {decisionLabel(decision, detectedLabel, t)}
              </DialogButton>
            ))}
            {decisions.length === 0 && resolution.outcome !== 'cancelled' && (
              <DialogButton
                disabled={loading}
                onClick={() => void continueConnection(CANCEL_DECISION)}
              >
                {t('common.cancel')}
              </DialogButton>
            )}
          </div>
        </div>
      )}
    </div>
  );
}

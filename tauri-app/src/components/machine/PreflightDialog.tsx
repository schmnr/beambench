import { localizeBackendMessage } from '../../i18n/errors';
import { useSpeedTimeUnit } from '../../hooks/useSpeedTimeUnit';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import type { PreflightReport } from '../../types/machine';
import type { StartFromMode } from '../../types/project';
import { useAppStore } from '../../stores/appStore';
import { formatLength, preflightDetailText } from '../../i18n/preflightText';
import { lengthUnitLabel } from '../../utils/lengthUnits';
import { speedMmMinToDisplay, speedUnitLabel } from '../../utils/speedUnits';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DIALOG_TONE, DialogButton, DialogFooter, DialogNotice } from '../shared/DialogPrimitives';
import { Button } from '../shared/Button';
import { MACHINE_STATE_BANNER_TONE_CLASS } from './MachineStateBanner';
import { STATE_TONE_TEXT_CLASS } from './stateColors';

/** About the size of the old dialog (at most 480 wide); the list scrolls inside. */
const INITIAL_WIDTH = 480;
const INITIAL_HEIGHT = 460;
const MIN_WIDTH = 320;
const MIN_HEIGHT = 240;

/** Outcome badge: green pass, amber warnings, red fail, the machine state colours. */
const OUTCOME_BADGE_CLASS: Record<PreflightReport['outcome'], string> = {
  pass: 'bg-bb-success text-bb-on-success',
  pass_with_warnings: 'bg-bb-warning text-bb-on-warning',
  fail: 'bg-bb-error text-bb-on-error',
};
const OUTCOME_LABEL_KEY: Record<PreflightReport['outcome'], string> = {
  pass: 'dialog.preflight.outcome_pass',
  pass_with_warnings: 'dialog.preflight.outcome_warnings',
  fail: 'dialog.preflight.outcome_fail',
};

interface PreflightDialogProps {
  report: PreflightReport;
  onClose: () => void;
  onApplyOverscan?: (value: number) => void;
  onReduceSpeed?: (value: number) => void;
  onContinue?: () => void;
  busy?: boolean;
  startFrom?: StartFromMode;
}

export function PreflightDialog({
  report,
  onClose,
  onApplyOverscan,
  onReduceSpeed,
  onContinue,
  busy = false,
  startFrom = 'absolute_coords',
}: PreflightDialogProps) {
  const { t } = useTranslation();
  const settings = useAppStore((s) => s.settings);
  const displayUnit = settings?.display_unit === 'inches' ? 'inches' : 'mm';
  const speedTimeUnit = useSpeedTimeUnit();
  const overscanAdvisory = report.advisories?.find((item) => item.code === 'raster_overscan');
  const recommendedSpeed = report.advisories
    ?.map((item) => item.recommended_speed_mm_min)
    .filter((value): value is number => value != null)
    .reduce((minimum, value) => Math.min(minimum, value), Number.POSITIVE_INFINITY);
  const localizeCategory = (category: string) =>
    t(`dialog.preflight.categories.${category}`, { defaultValue: category });
  const localizeDescription = (description: string) => {
    const keyByDescription: Record<string, string> = {
      'Session is in Ready state': 'session_ready',
      'Machine is idle': 'machine_idle',
      'No active alarm': 'no_alarm',
      'Plan has segments': 'plan_segments',
      'Plan fits within machine bed': 'plan_fits',
      'Raster motion (overscan and scanning offset) fits within machine bed': 'raster_motion_fits',
      'Laser mode enabled ($32=1)': 'laser_mode',
      'Homing is enabled': 'homing_enabled',
      'Relative placement was framed at the current position': 'relative_framed',
      'Planned motion fits the active machine profile': 'machine_workspace_fits',
      'Rotary configuration is safe to run': 'rotary_safe',
      'Controller supports job start': 'controller_supported',
      'Image detail fits the connected controller': 'image_detail_fits',
      'Plan generation': 'plan_generation',
      'Plan compiles for the connected Ruida target': 'ruida_compiles',
      'Plan compiles for Lihuiyu M2-compatible mode': 'lihuiyu_compiles',
      'Plan compiles for the JCZ galvo board': 'jcz_compiles',
    };
    const key = keyByDescription[description];
    return key ? t(`dialog.preflight.checks.${key}`, { defaultValue: description }) : description;
  };
  const localizeMessage = (message: string) => {
    const keyByMessage: Record<string, string> = {
      'Connected and ready': 'connected_ready',
      'Machine idle': 'machine_idle',
      'No alarm': 'no_alarm',
      'Raster motion within bed': 'raster_motion_within_bed',
      'Laser mode enabled': 'laser_mode_enabled',
      'Homing enabled': 'homing_enabled',
      'Frame completed for this exact project and placement': 'frame_completed',
      'This controller is not homed, so Beam Bench cannot verify physical bed edges. Frame the job after positioning the laser, then recheck before starting.':
        'frame_required',
    };
    const key = keyByMessage[message];
    return key ? t(`dialog.preflight.messages.${key}`, { defaultValue: message }) : localizeBackendMessage(message);
  };

  const warnings = report.outcome === 'pass_with_warnings';
  // Escape and a backdrop click close the check, never while a correction or
  // the start is in progress.
  const requestClose = busy ? undefined : onClose;
  const recommendedOverscan = warnings && onApplyOverscan ? overscanAdvisory?.recommended_overscan_mm : null;
  const canReduceSpeed = warnings && recommendedSpeed != null && Number.isFinite(recommendedSpeed) && !!onReduceSpeed;
  const canContinue = warnings && !!onContinue;

  return createPortal(
    <MovableResizableDialogFrame
      agentControls={{
        state: { report, recommendedOverscan, recommendedSpeed, busy, canContinue },
        actions: busy ? {} : {
          apply_overscan: recommendedOverscan != null ? () => onApplyOverscan?.(recommendedOverscan) : undefined,
          reduce_speed: canReduceSpeed ? () => onReduceSpeed?.(recommendedSpeed) : undefined,
        },
      }}
      title={t('dialog.preflight.title')}
      titleId="preflight-dialog-title"
      testId="preflight-dialog"
      initialWidth={INITIAL_WIDTH}
      initialHeight={INITIAL_HEIGHT}
      minWidth={MIN_WIDTH}
      minHeight={MIN_HEIGHT}
      onRequestClose={requestClose}
      closeOnBackdropClick
      headerActions={(
        <span className={`rounded-full px-2 py-0.5 text-hint font-medium ${OUTCOME_BADGE_CLASS[report.outcome]}`}>
          {t(OUTCOME_LABEL_KEY[report.outcome])}
        </span>
      )}
      footer={recommendedOverscan != null || canReduceSpeed || canContinue ? (
        <DialogFooter>
          {recommendedOverscan != null && (
            <DialogButton
              tone={DIALOG_TONE.secondary}
              disabled={busy}
              onClick={() => onApplyOverscan?.(recommendedOverscan)}
            >
              {t('dialog.preflight.apply_overscan', {
                value: formatLength(recommendedOverscan, displayUnit),
                unit: lengthUnitLabel(displayUnit),
              })}
            </DialogButton>
          )}
          {canReduceSpeed && (
            <DialogButton
              tone={DIALOG_TONE.secondary}
              disabled={busy}
              onClick={() => onReduceSpeed?.(recommendedSpeed)}
            >
              {t('dialog.preflight.reduce_speed', {
                value: Math.round(speedMmMinToDisplay(recommendedSpeed, displayUnit, speedTimeUnit) * 10) / 10,
                unit: speedUnitLabel(displayUnit, speedTimeUnit),
              })}
            </DialogButton>
          )}
          {/* Starting despite an advisory is a deliberate, amber choice; Close stays the teal default. */}
          {canContinue && (
            <>
              <Button tone="caution" disabled={busy} onClick={onContinue}>
                {t('dialog.preflight.continue_anyway')}
              </Button>
              <DialogButton tone={DIALOG_TONE.primary} disabled={busy} onClick={onClose}>
                {t('common.close')}
              </DialogButton>
            </>
          )}
        </DialogFooter>
      ) : undefined}
    >
      <div className="min-h-0 flex-1 space-y-1.5 overflow-y-auto px-[18px] pt-3 pb-2" data-testid="preflight-checks">
        {report.checks.map((check, index) => (
          <div
            key={index}
            data-check-passed={check.passed}
            className={`flex items-start gap-2 rounded-[8px] px-2.5 py-1.5 ${
              check.passed ? '' : MACHINE_STATE_BANNER_TONE_CLASS.alarm
            }`}
          >
            <span className={check.passed ? STATE_TONE_TEXT_CLASS.ready : STATE_TONE_TEXT_CLASS.alarm}>
              {/* eslint-disable-next-line i18next/no-literal-string */}
              {check.passed ? '✓' : '✗'}
            </span>
            <div className="min-w-0 flex-1">
              <div className="text-hint text-bb-text-muted">{localizeCategory(check.category)}</div>
              <div className="text-label text-bb-text">{localizeDescription(check.description)}</div>
              {check.message && (
                <div className="mt-0.5 text-hint italic text-bb-text-dim">
                  {check.detail
                    ? preflightDetailText(check.detail, check.passed, displayUnit, startFrom)
                    : localizeMessage(check.message)}
                </div>
              )}
            </div>
          </div>
        ))}
        {report.advisories?.map((advisory) => (
          <DialogNotice
            key={advisory.code}
            tone={DIALOG_TONE.warning}
            testId={`preflight-advisory-${advisory.code}`}
            icon={<span aria-hidden="true">!</span>}
          >
            <div className="font-medium">
              {t(`dialog.preflight.advisories.${advisory.code}.title`, {
                defaultValue: advisory.description,
              })}
            </div>
            <div className="mt-0.5 text-bb-text-muted">
              {t(`dialog.preflight.advisories.${advisory.code}.message`, {
                defaultValue: advisory.message,
              })}
            </div>
          </DialogNotice>
        ))}
      </div>
      {warnings && (
        <div className="shrink-0 px-[18px] pb-3 text-label text-bb-warning-fg">
          {t('dialog.preflight.advisory_choice')}
        </div>
      )}
    </MovableResizableDialogFrame>,
    document.body,
  );
}

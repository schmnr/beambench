import { draftControls } from '../../commands/dialogControl';
import { useEffect, useMemo, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { Check, Crosshair, LocateFixed, RotateCcw, TriangleAlert } from '../../icons';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { getSelectionBounds } from '../../commands/arrangeActions';
import type { PrintAndCutMode } from '../../services/printAndCutService';
import { useAppStore } from '../../stores/appStore';
import { useMachineStore } from '../../stores/machineStore';
import { usePrintAndCutStore } from '../../stores/printAndCutStore';
import { useProjectStore } from '../../stores/projectStore';
import type { Point2D, Workspace } from '../../types/project';
import {
  displayToMm,
  labelWithUnit,
  lengthStep,
  lengthUnitLabel,
  mmToDisplay,
  roundDisplayLength,
} from '../../utils/lengthUnits';
import {
  canvasToDisplayPoint,
  displayToCanvasPoint,
  reportedPosition,
} from '../../utils/workspaceCoordinates';
import { Button } from '../shared/Button';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { NumberInput } from '../shared/NumberInput';
import {
  DIALOG_TONE,
  DialogButton,
  DialogFooter,
  DialogSection,
} from '../shared/DialogPrimitives';
import { MACHINE_STATE_BANNER_TONE_CLASS } from '../machine/MachineStateBanner';

interface PrintAndCutDialogProps {
  onClose: () => void;
}

function coordinateSetters(prefix: string, set: React.Dispatch<React.SetStateAction<Record<1 | 2, { x: number; y: number }>>>) {
  return Object.fromEntries(([1, 2] as const).flatMap(slot => ['x', 'y'].map(axis => [
    prefix + slot + axis.toUpperCase(),
    (value: number) => set(current => ({ ...current, [slot]: { ...current[slot], [axis]: value } })),
  ])));
}

type WizardStep = 1 | 2 | 3;

const MODE_NO_SCALE: PrintAndCutMode = 'align_no_scale';
const MODE_WITH_SCALE: PrintAndCutMode = 'align_with_scale';

export function PrintAndCutDialog({ onClose }: PrintAndCutDialogProps) {
  const { t } = useTranslation();
  const project = useProjectStore((s) => s.project);
  const selectedObjectIds = useProjectStore((s) => s.selectedObjectIds);
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const liveReported = useMachineStore((s) => reportedPosition(s, 'work_position') !== null);
  const sessionState = useMachineStore((s) => s.sessionState);

  const state = usePrintAndCutStore((s) => s.state);
  const loading = usePrintAndCutStore((s) => s.loading);
  const fetchState = usePrintAndCutStore((s) => s.fetchState);
  const setTarget = usePrintAndCutStore((s) => s.setTarget);
  const captureMachinePosition = usePrintAndCutStore((s) => s.captureMachinePosition);
  const activate = usePrintAndCutStore((s) => s.activate);
  const clear = usePrintAndCutStore((s) => s.clear);

  const [step, setStep] = useState<WizardStep>(1);
  const [selectedMode, setSelectedMode] = useState<PrintAndCutMode>(
    state?.mode ?? 'align_no_scale',
  );
  const [localError, setLocalError] = useState<string | null>(null);

  const [targetDrafts, setTargetDrafts] = useState<Record<1 | 2, { x: number; y: number }>>({
    1: { x: 0, y: 0 },
    2: { x: 0, y: 0 },
  });
  const [machineDrafts, setMachineDrafts] = useState<Record<1 | 2, { x: number; y: number }>>({
    1: { x: 0, y: 0 },
    2: { x: 0, y: 0 },
  });

  useEffect(() => {
    void fetchState();
  }, [fetchState]);

  // Every project edit replaces the workspace object. Only a real change to the
  // bed may convert the coordinates again, or typed values would be lost.
  const { bed_width_mm, bed_height_mm, origin } = project?.workspace ?? {};
  const workspace = useMemo<Workspace | null>(() => (
    bed_width_mm === undefined || bed_height_mm === undefined || origin === undefined
      ? null
      : { bed_width_mm, bed_height_mm, origin }
  ), [bed_width_mm, bed_height_mm, origin]);
  const unit = lengthUnitLabel(displayUnit);

  const toDisplay = useMemo(() => {
    return (canvasPt: Point2D) => {
      const pt = workspace ? canvasToDisplayPoint(canvasPt, workspace) : canvasPt;
      return {
        x: roundDisplayLength(mmToDisplay(pt.x, displayUnit), displayUnit),
        y: roundDisplayLength(mmToDisplay(pt.y, displayUnit), displayUnit),
      };
    };
  }, [displayUnit, workspace]);

  const toCanvas = (displayPt: { x: number; y: number }): Point2D => {
    const mmPt = {
      x: displayToMm(displayPt.x, displayUnit),
      y: displayToMm(displayPt.y, displayUnit),
    };
    return workspace ? displayToCanvasPoint(mmPt, workspace) : mmPt;
  };

  useEffect(() => {
    if (!state?.design_target_1 && !state?.design_target_2 &&
      !state?.machine_position_1 && !state?.machine_position_2) {
      setTargetDrafts({ 1: { x: 0, y: 0 }, 2: { x: 0, y: 0 } });
      setMachineDrafts({ 1: { x: 0, y: 0 }, 2: { x: 0, y: 0 } });
      setStep(1);
      setSelectedMode(MODE_NO_SCALE);
      return;
    }
    setTargetDrafts((prev) => ({
      1: state.design_target_1 ? toDisplay(state.design_target_1) : prev[1],
      2: state.design_target_2 ? toDisplay(state.design_target_2) : prev[2],
    }));
    setMachineDrafts((prev) => ({
      1: state.machine_position_1 ? toDisplay(state.machine_position_1) : prev[1],
      2: state.machine_position_2 ? toDisplay(state.machine_position_2) : prev[2],
    }));
  }, [state, toDisplay]);

  // The saved mode changes only on activation or reset. Capturing a point must
  // not undo a choice made here first.
  const savedMode = state?.mode;
  useEffect(() => {
    if (savedMode) setSelectedMode(savedMode);
  }, [savedMode]);

  const selectionCenter = useMemo<Point2D | null>(() => {
    if (!project || selectedObjectIds.length === 0) return null;
    const bounds = getSelectionBounds(project, selectedObjectIds);
    if (!bounds) return null;
    return {
      x: (bounds.minX + bounds.maxX) / 2,
      y: (bounds.minY + bounds.maxY) / 2,
    };
  }, [project, selectedObjectIds]);

  const activePreview = useMemo(() => {
    if (!state) return null;
    return selectedMode === 'align_with_scale'
      ? state.preview_with_scale
      : state.preview_no_scale;
  }, [selectedMode, state]);

  const activePreviewError = useMemo(() => {
    if (!state) return null;
    if (selectedMode === 'align_with_scale') {
      return state.preview_with_scale_error;
    }
    return state.preview_no_scale ? null : state.preview_error;
  }, [selectedMode, state]);

  const allPointsSet = Boolean(
    state?.design_target_1
    && state?.design_target_2
    && state?.machine_position_1
    && state?.machine_position_2,
  );

  const handleUseSelectionCenter = async (slot: 1 | 2) => {
    if (!selectionCenter) return;
    setLocalError(null);
    try {
      await setTarget(slot, selectionCenter.x, selectionCenter.y);
    } catch (err) {
      setLocalError(localizeBackendMessage(backendErrorMessage(err)));
    }
  };

  const handleApplyManualTarget = async (slot: 1 | 2) => {
    setLocalError(null);
    const canvasPt = toCanvas(targetDrafts[slot]);
    try {
      await setTarget(slot, canvasPt.x, canvasPt.y);
    } catch (err) {
      setLocalError(localizeBackendMessage(backendErrorMessage(err)));
    }
  };

  const handleCaptureLive = async (slot: 1 | 2) => {
    setLocalError(null);
    try {
      await captureMachinePosition(slot, null, null);
    } catch (err) {
      setLocalError(localizeBackendMessage(backendErrorMessage(err)));
    }
  };

  const handleApplyManualMachine = async (slot: 1 | 2) => {
    setLocalError(null);
    const canvasPt = toCanvas(machineDrafts[slot]);
    try {
      await captureMachinePosition(slot, canvasPt.x, canvasPt.y);
    } catch (err) {
      setLocalError(localizeBackendMessage(backendErrorMessage(err)));
    }
  };

  const handleActivate = async () => {
    setLocalError(null);
    try {
      await activate(selectedMode);
    } catch (err) {
      setLocalError(localizeBackendMessage(backendErrorMessage(err)));
    }
  };

  const handleReset = async () => {
    setLocalError(null);
    try {
      await clear();
      setStep(1);
    } catch (err) {
      setLocalError(localizeBackendMessage(backendErrorMessage(err)));
    }
  };

  const renderTargetStep = (slot: 1 | 2) => {
    const savedTarget = slot === 1 ? state?.design_target_1 : state?.design_target_2;
    const savedMachine = slot === 1 ? state?.machine_position_1 : state?.machine_position_2;
    const stepTitle = slot === 1
      ? t('dialog.print_and_cut.step_1_title')
      : t('dialog.print_and_cut.step_2_title');
    const stepDesc = slot === 1
      ? t('dialog.print_and_cut.step_1_description')
      : t('dialog.print_and_cut.step_2_description');

    return (
      <div className="space-y-3" data-testid={`print-and-cut-step-${slot}`}>
        <DialogSection
          icon={<Crosshair size={14} />}
          title={stepTitle}
          description={stepDesc}
        >
          <div className="space-y-4">
            <div className="space-y-2">
              <div className="flex items-center justify-between gap-2">
                <span className="text-label font-medium text-bb-text">
                  {t('dialog.print_and_cut.design_target_heading')}
                </span>
                <span
                  data-testid={`print-and-cut-target-${slot}-status`}
                  className="text-hint text-bb-text-muted"
                >
                  {savedTarget
                    ? `${t('dialog.print_and_cut.set_badge')} (${toDisplay(savedTarget).x}, ${toDisplay(savedTarget).y} ${unit})`
                    : t('dialog.print_and_cut.not_set_badge')}
                </span>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  data-testid={`print-and-cut-use-selection-${slot}`}
                  tone="default"
                  disabled={!selectionCenter || loading || !project}
                  icon={<Crosshair size={13} aria-hidden />}
                  onClick={() => void handleUseSelectionCenter(slot)}
                >
                  {t('dialog.print_and_cut.use_selected_center')}
                </Button>
                <span className="text-hint text-bb-text-muted">
                  {t('dialog.print_and_cut.select_object_hint')}
                </span>
              </div>
              <div className="grid grid-cols-[1fr_1fr_auto] items-end gap-2">
                <NumberInput
                  label={labelWithUnit(t('dialog.print_and_cut.coord_x'), unit)}
                  value={targetDrafts[slot].x}
                  step={lengthStep(displayUnit, 1, 0.05)}
                  onChange={(value) =>
                    setTargetDrafts((prev) => ({
                      ...prev,
                      [slot]: { ...prev[slot], x: value },
                    }))
                  }
                />
                <NumberInput
                  label={labelWithUnit(t('dialog.print_and_cut.coord_y'), unit)}
                  value={targetDrafts[slot].y}
                  step={lengthStep(displayUnit, 1, 0.05)}
                  onChange={(value) =>
                    setTargetDrafts((prev) => ({
                      ...prev,
                      [slot]: { ...prev[slot], y: value },
                    }))
                  }
                />
                <Button
                  data-testid={`print-and-cut-apply-target-${slot}`}
                  tone="default"
                  disabled={loading || !project}
                  onClick={() => void handleApplyManualTarget(slot)}
                >
                  {t('dialog.print_and_cut.apply_coordinates')}
                </Button>
              </div>
            </div>

            <div className="border-t border-bb-border pt-3 space-y-2">
              <div className="flex items-center justify-between gap-2">
                <span className="text-label font-medium text-bb-text">
                  {t('dialog.print_and_cut.machine_position_heading')}
                </span>
                <span
                  data-testid={`print-and-cut-machine-${slot}-status`}
                  className="text-hint text-bb-text-muted"
                >
                  {savedMachine
                    ? `${t('dialog.print_and_cut.set_badge')} (${toDisplay(savedMachine).x}, ${toDisplay(savedMachine).y} ${unit})`
                    : t('dialog.print_and_cut.not_set_badge')}
                </span>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  data-testid={`print-and-cut-capture-live-${slot}`}
                  tone="default"
                  disabled={loading || !project || (sessionState !== 'ready' && !liveReported)}
                  icon={<LocateFixed size={13} aria-hidden />}
                  onClick={() => void handleCaptureLive(slot)}
                >
                  {t('dialog.print_and_cut.capture_live_position')}
                </Button>
                <span className="text-hint text-bb-text-muted">
                  {t('dialog.print_and_cut.manual_position_hint')}
                </span>
              </div>
              <div className="grid grid-cols-[1fr_1fr_auto] items-end gap-2">
                <NumberInput
                  label={labelWithUnit(t('dialog.print_and_cut.coord_x'), unit)}
                  value={machineDrafts[slot].x}
                  step={lengthStep(displayUnit, 1, 0.05)}
                  onChange={(value) =>
                    setMachineDrafts((prev) => ({
                      ...prev,
                      [slot]: { ...prev[slot], x: value },
                    }))
                  }
                />
                <NumberInput
                  label={labelWithUnit(t('dialog.print_and_cut.coord_y'), unit)}
                  value={machineDrafts[slot].y}
                  step={lengthStep(displayUnit, 1, 0.05)}
                  onChange={(value) =>
                    setMachineDrafts((prev) => ({
                      ...prev,
                      [slot]: { ...prev[slot], y: value },
                    }))
                  }
                />
                <Button
                  data-testid={`print-and-cut-apply-machine-${slot}`}
                  tone="default"
                  disabled={loading || !project}
                  onClick={() => void handleApplyManualMachine(slot)}
                >
                  {t('dialog.print_and_cut.apply_coordinates')}
                </Button>
              </div>
            </div>
          </div>
        </DialogSection>
      </div>
    );
  };

  const renderAlignStep = () => {
    const offsetDisplay = activePreview
      ? {
          x: roundDisplayLength(mmToDisplay(activePreview.translation_mm.x, displayUnit), displayUnit),
          y: roundDisplayLength(mmToDisplay(activePreview.translation_mm.y, displayUnit), displayUnit),
        }
      : null;
    const residualDisplay = activePreview
      ? roundDisplayLength(mmToDisplay(activePreview.residual_error_mm, displayUnit), displayUnit)
      : null;

    return (
      <div className="space-y-3" data-testid="print-and-cut-step-3">
        <DialogSection
          icon={<Check size={14} />}
          title={t('dialog.print_and_cut.step_3_title')}
          description={t('dialog.print_and_cut.step_3_description')}
        >
          <div className="space-y-3">
            <div className="space-y-1.5">
              <div className="text-label font-medium text-bb-text">
                {t('dialog.print_and_cut.mode_heading')}
              </div>
              <div className="grid grid-cols-2 gap-2">
                <Button
                  data-testid="print-and-cut-mode-no-scale"
                  tone={selectedMode === MODE_NO_SCALE ? 'primary' : 'default'}
                  fill
                  onClick={() => setSelectedMode(MODE_NO_SCALE)}
                >
                  {t('dialog.print_and_cut.mode_no_scale')}
                </Button>
                <Button
                  data-testid="print-and-cut-mode-with-scale"
                  tone={selectedMode === MODE_WITH_SCALE ? 'primary' : 'default'}
                  fill
                  onClick={() => setSelectedMode(MODE_WITH_SCALE)}
                >
                  {t('dialog.print_and_cut.mode_with_scale')}
                </Button>
              </div>
              <p className="m-0 text-hint text-bb-text-muted">
                {selectedMode === 'align_no_scale'
                  ? t('dialog.print_and_cut.mode_no_scale_desc')
                  : t('dialog.print_and_cut.mode_with_scale_desc')}
              </p>
            </div>

            <div className="border-t border-bb-border pt-3 space-y-2">
              <div className="text-label font-medium text-bb-text">
                {t('dialog.print_and_cut.preview_heading')}
              </div>
              {!allPointsSet ? (
                <p className="m-0 text-hint text-bb-text-muted">
                  {t('dialog.print_and_cut.missing_points_hint')}
                </p>
              ) : activePreviewError ? (
                <div
                  role="alert"
                  data-testid="print-and-cut-preview-error"
                  className="flex items-start gap-2 rounded-bb-card border border-bb-error/40 bg-bb-error/10 p-2.5 text-hint text-bb-error-fg"
                >
                  <TriangleAlert size={14} className="mt-0.5 shrink-0" aria-hidden />
                  <span>{activePreviewError}</span>
                </div>
              ) : activePreview && offsetDisplay !== null && residualDisplay !== null ? (
                <div
                  data-testid="print-and-cut-preview-metrics"
                  className="grid grid-cols-2 gap-2 rounded-bb-card border border-bb-border bg-bb-surface-2 p-2.5 text-label tabular-nums"
                >
                  <div>
                    <div className="text-hint text-bb-text-muted">
                      {t('dialog.print_and_cut.rotation_label')}
                    </div>
                    <div className="font-semibold text-bb-text">
                      {activePreview.rotation_deg.toFixed(2)}°
                    </div>
                  </div>
                  <div>
                    <div className="text-hint text-bb-text-muted">
                      {t('dialog.print_and_cut.scale_label')}
                    </div>
                    <div className="font-semibold text-bb-text">
                      {(activePreview.scale * 100).toFixed(2)}%
                    </div>
                  </div>
                  <div>
                    <div className="text-hint text-bb-text-muted">
                      {t('dialog.print_and_cut.offset_label')}
                    </div>
                    <div className="font-semibold text-bb-text">
                      {offsetDisplay.x}, {offsetDisplay.y} {unit}
                    </div>
                  </div>
                  <div>
                    <div className="text-hint text-bb-text-muted">
                      {t('dialog.print_and_cut.residual_label')}
                    </div>
                    <div className="font-semibold text-bb-text">
                      {residualDisplay} {unit}
                    </div>
                  </div>
                </div>
              ) : null}
            </div>

            {state?.active && (
              <div
                role="status"
                data-testid="print-and-cut-dialog-active-notice"
                className={`rounded-bb-card px-2.5 py-2 text-hint ${MACHINE_STATE_BANNER_TONE_CLASS.paused}`}
              >
                {t('dialog.print_and_cut.active_notice')}
              </div>
            )}
          </div>
        </DialogSection>
      </div>
    );
  };

  const controls = {
    ...draftControls(
      {
        step, mode: selectedMode, unit, state, localError, loading,
        target1X: targetDrafts[1].x, target1Y: targetDrafts[1].y,
        target2X: targetDrafts[2].x, target2Y: targetDrafts[2].y,
        machine1X: machineDrafts[1].x, machine1Y: machineDrafts[1].y,
        machine2X: machineDrafts[2].x, machine2Y: machineDrafts[2].y,
      },
      loading ? {} : {
        step: setStep, mode: setSelectedMode,
        ...coordinateSetters('target', setTargetDrafts), ...coordinateSetters('machine', setMachineDrafts),
      },
      allPointsSet && !activePreviewError && !loading ? handleActivate : undefined,
      { step: [1, 2, 3], mode: [MODE_NO_SCALE, MODE_WITH_SCALE] },
    ),
    actions: loading || !project ? {} : {
      reset: handleReset,
      selection_1: selectionCenter ? () => handleUseSelectionCenter(1) : undefined,
      selection_2: selectionCenter ? () => handleUseSelectionCenter(2) : undefined,
      target_1: () => handleApplyManualTarget(1), target_2: () => handleApplyManualTarget(2),
      machine_1: () => handleApplyManualMachine(1), machine_2: () => handleApplyManualMachine(2),
      capture_1: sessionState === 'ready' || liveReported ? () => handleCaptureLive(1) : undefined,
      capture_2: sessionState === 'ready' || liveReported ? () => handleCaptureLive(2) : undefined,
    },
  };
  return createPortal(
    <MovableResizableDialogFrame
      agentControls={controls}
      title={t('dialog.print_and_cut.title')}
      titleId="print-and-cut-dialog-title"
      testId="print-and-cut-dialog"
      initialWidth={540}
      initialHeight={520}
      minWidth={460}
      minHeight={440}
      onRequestClose={onClose}
      closeOnBackdropClick
      footer={(
        <DialogFooter
          leading={(
            <DialogButton
              data-testid="print-and-cut-reset-button"
              tone={DIALOG_TONE.secondary}
              icon={<RotateCcw size={13} aria-hidden />}
              disabled={loading}
              onClick={() => void handleReset()}
            >
              {t('dialog.print_and_cut.reset')}
            </DialogButton>
          )}
        >
          {step > 1 && (
            <DialogButton
              data-testid="print-and-cut-back-button"
              tone={DIALOG_TONE.secondary}
              onClick={() => setStep((s) => (s === 3 ? 2 : 1))}
            >
              {t('dialog.print_and_cut.back')}
            </DialogButton>
          )}
          {step < 3 ? (
            <DialogButton
              data-testid="print-and-cut-next-button"
              tone={DIALOG_TONE.primary}
              onClick={() => setStep((s) => (s === 1 ? 2 : 3))}
            >
              {t('dialog.print_and_cut.next')}
            </DialogButton>
          ) : (
            <DialogButton
              data-testid="print-and-cut-activate-button"
              tone={DIALOG_TONE.primary}
              disabled={!allPointsSet || Boolean(activePreviewError) || loading}
              onClick={() => void handleActivate()}
            >
              {t('dialog.print_and_cut.activate')}
            </DialogButton>
          )}
        </DialogFooter>
      )}
    >
      <div className="min-h-0 flex-1 overflow-y-auto bg-bb-bg/20 p-4 space-y-3">
        <div className="grid grid-cols-3 gap-1.5" role="tablist">
          {([1, 2, 3] as const).map((tabStep) => (
            <Button
              key={tabStep}
              data-testid={`print-and-cut-tab-${tabStep}`}
              tone={step === tabStep ? 'primary' : 'default'}
              fill
              onClick={() => setStep(tabStep)}
            >
              {tabStep === 1
                ? t('dialog.print_and_cut.step_1_tab')
                : tabStep === 2
                  ? t('dialog.print_and_cut.step_2_tab')
                  : t('dialog.print_and_cut.step_3_tab')}
            </Button>
          ))}
        </div>

        {localError && (
          <div
            role="alert"
            data-testid="print-and-cut-error"
            className="flex items-start gap-2 rounded-bb-card border border-bb-error/40 bg-bb-error/10 p-2.5 text-hint text-bb-error-fg"
          >
            <TriangleAlert size={14} className="mt-0.5 shrink-0" aria-hidden />
            <span>{localError}</span>
          </div>
        )}

        {step === 1 && renderTargetStep(1)}
        {step === 2 && renderTargetStep(2)}
        {step === 3 && renderAlignStep()}
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}

import { useEffect, useMemo, useRef, useState } from 'react';
import { wrapBackendError } from '../../i18n/errors';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';

import { GrblPauseNotice } from '../machine/ControllerStatus';
import { activeCapabilities, jobCanResume, supportsPause } from '../../utils/machineCapabilities';
import { unlockJobAudio } from '../../utils/jobSound';
import { bumpJobLifecycleGeneration, useMachineStore } from '../../stores/machineStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { useProjectStore } from '../../stores/projectStore';
import { materialService, type MaterialApplyWarning } from '../../services/materialService';
import {
  formatQualityTestError,
  formatQualityTestWarning,
  makeSeedCutEntry,
  qualityTestService,
  type QualityTestCanvasResponse,
  type QualityTestPreviewResponse,
} from '../../services/qualityTestService';
import type { CutEntry } from '../../types/project';
import type { MaterialPreset } from '../../types/material';
import {
  DEFAULT_QUALITY_TEST_SETTINGS,
  type MachineProfile,
  type QualityTestRequest,
  type QualityTestSettings,
  type QualityTestWarning,
} from '../../types/machine';
import type { Layer, Workspace } from '../../types/project';
import { hasUvSource } from '../../utils/galvoSource';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { TestCellPicker } from './TestCellPicker';
import { PreviewWindow } from './PreviewWindow';
import { Eye, FileDown, Frame, Layers3, Pause, Play, Square, TriangleAlert } from '../../icons';
import { DIALOG_TONE, DialogButton, DialogFooter, DialogNotice } from '../shared/DialogPrimitives';
import { Button } from '../shared/Button';
import { Select } from '../shared/Select';
import { QUALITY_TEST_LAYER_COLORS as QT_LAYER_PALETTE } from '../../canvas/constants';

/**
 * Synthesize stub `Layer` objects from a `PreviewData` so `PreviewWindow` can render the
 * generated geometry without needing the real synthetic project on the frontend. We don't have
 * the seeded `CutEntry` here, so each layer's primary entry is a placeholder Line.
 */
function buildStubLayersForPreview(preview: QualityTestPreviewResponse['preview']): Layer[] {
  const layers = preview.layers ?? [];
  return layers.map((pl, i) => {
    const vectorPaths = pl.vector_paths ?? [];
    const rasterRegions = pl.raster_regions ?? [];
    return {
      id: pl.layer_id,
      name: `qt/${i}`,
      entries: [
        {
          id: `qt-entry-${pl.layer_id}`,
          operation: rasterRegions.length > 0 ? 'fill' : 'line',
          speed_mm_min: vectorPaths[0]?.speed_mm_min ?? rasterRegions[0]?.speed_mm_min ?? 1000,
          power_percent: vectorPaths[0]?.power_percent ?? 50,
          raster_settings: null,
          vector_settings: null,
          air_assist: false,
          power_min_percent: 0,
          z_offset_mm: 0,
          gcode_prefix: '',
          gcode_suffix: '',
          output_enabled: true,
        } as unknown as Layer['entries'][number],
      ],
      enabled: true,
      order_index: i,
      color_tag: QT_LAYER_PALETTE[i % QT_LAYER_PALETTE.length],
      visible: true,
      is_tool_layer: false,
    };
  });
}

/**
 * Two-column field grid for the quality test dialogs. Cells and their label
 * text may shrink, so a long label (German "Geschwindigkeit (mm/min)") wraps
 * inside its own column instead of pushing its field over the next cell.
 */
export const QUALITY_TEST_FIELD_GRID =
  'grid grid-cols-2 gap-2 [&>*]:min-w-0 [&>*>span:first-child]:min-w-0 [&>*>span:first-child]:shrink';

export type QualityToolKind = 'material' | 'focus' | 'interval';

type QualityTestKey = keyof QualityTestSettings;
type QualityTestSettingsValue = QualityTestSettings[QualityTestKey];

/**
 * Persists per-dialog settings into the active machine profile, debounced. Each dialog calls this
 * with its own local state so changes flow back to disk without re-entering the project undo path.
 */
export function useQualityTestSettingsPersistence<K extends QualityTestKey>(
  field: K,
  settings: QualityTestSettings[K],
) {
  const { t } = useTranslation();
  const profiles = useMachineStore((s) => s.profiles);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const saveProfile = useMachineStore((s) => s.saveProfile);
  const push = useNotificationStore((s) => s.push);
  const lastSerialized = useRef<string | null>(null);

  useEffect(() => {
    const profile = profiles.find((p) => p.id === activeProfileId);
    if (!profile) return;
    const current = profile.quality_test_settings ?? DEFAULT_QUALITY_TEST_SETTINGS;
    const incomingJson = JSON.stringify(settings);
    if (lastSerialized.current === incomingJson) return;
    if (JSON.stringify(current[field]) === incomingJson) {
      lastSerialized.current = incomingJson;
      return;
    }
    const timer = window.setTimeout(() => {
      const next: MachineProfile = {
        ...profile,
        quality_test_settings: { ...current, [field]: settings },
      };
      lastSerialized.current = incomingJson;
      void saveProfile(next).catch((e) => {
        push(t('dialog.quality_test.persist_failed', { detail: String(e) }), 'warning');
      });
    }, 250);
    return () => window.clearTimeout(timer);
  }, [field, settings, profiles, activeProfileId, saveProfile, push, t]);
}

// Suppress unused-import warning for re-exported settings types in test files.
export type { QualityTestSettings, QualityTestSettingsValue };

interface QualityTestShellProps {
  onPresetApplied?: (entry: CutEntry) => void;
  controls?: import('../../commands/dialogControl').DialogControls;
  title: string;
  toolKind: QualityToolKind;
  buildRequest: () => QualityTestRequest;
  createOnCanvas?: () => QualityTestCanvasPromise;
  /** Optional pre-flight gate for every generated-output action. */
  outputActionsGateReason?: () => string | null;
  /** Optional pre-flight gate. Return a string to disable Frame/Start with this reason. */
  liveActionsGateReason?: () => string | null;
  children: React.ReactNode;
  onClose: () => void;
  /** Greys out the X while onClose would refuse to close. */
  closeDisabled?: boolean;
}
type QualityTestCanvasPromise = Promise<QualityTestCanvasResponse>;

/**
 * Shared shell for the three M3 quality-test dialogs (Material/Focus/Interval).
 *
 * Handles: preview/frame/start/save buttons, warnings banner, live-actions gating,
 * per-machine-profile persistence, and Escape-key dismissal. Tool-specific form fields
 * live inside `children`.
 */
export function QualityTestShell({
  onPresetApplied, controls,
  title,
  toolKind,
  buildRequest,
  createOnCanvas,
  outputActionsGateReason,
  liveActionsGateReason,
  children,
  onClose,
  closeDisabled,
}: QualityTestShellProps) {
  const { t } = useTranslation();
  const profiles = useMachineStore((s) => s.profiles);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const sessionState = useMachineStore((s) => s.sessionState);
  const machineStatus = useMachineStore((s) => s.machineStatus);
  const jobProgress = useMachineStore((s) => s.jobProgress);
  const pauseJob = useMachineStore((s) => s.pauseJob);
  const resumeJob = useMachineStore((s) => s.resumeJob);
  const cancelJob = useMachineStore((s) => s.cancelJob);
  const emergencyStop = useMachineStore((s) => s.emergencyStop);
  const canPause = useMachineStore(supportsPause);
  const applyBackendProjectUpdate = useProjectStore((s) => s.applyBackendProjectUpdate);
  const push = useNotificationStore((s) => s.push);

  const activeProfile = useMemo(
    () => profiles.find((p) => p.id === activeProfileId) ?? null,
    [profiles, activeProfileId],
  );

  const project = useProjectStore((s) => s.project);

  const picker = useMaterialPresetPicker(onPresetApplied);
  const editable = picker ? [...(controls?.editable ?? []), 'presetId'] : controls?.editable;
  const request = buildRequest();
  // A G3 test uses the selected machine field even with an empty project.
  const previewWorkspace: Workspace | null = request.kind === 'g3_focus' && activeProfile
    ? activeProfile : project?.workspace ?? null;
  const previewKey = JSON.stringify([activeProfileId, activeProfile?.galvo, activeProfile?.max_power_percent, request]);
  const [lastPreview, setLastPreview] = useState<{ key: string; response: QualityTestPreviewResponse } | null>(null);
  const previewResp = lastPreview?.key === previewKey ? lastPreview.response : null;
  const [showPreview, setShowPreview] = useState(false);
  const [busy, setBusy] = useState<
    null | 'preview' | 'frame' | 'start' | 'save' | 'canvas' | 'pause' | 'resume' | 'stop'
  >(null);
  const [errorText, setErrorText] = useState<string | null>(null);
  // A galvo takes no G-code. The laser frames with its positioning light until
  // told to finish, as in the Laser panel.
  const isGalvo = useMachineStore(s => activeCapabilities(s).galvo);
  const uvFrameBlocked = hasUvSource(activeProfile?.galvo);
  const isBsl = isGalvo && activeProfile?.firmware_type?.toLowerCase() === 'bsl';
  const [bslFraming, setBslFraming] = useState(false);
  // Closing the window must not leave the laser framing with no button to end it.
  const bslFramingRef = useRef(false);
  const stoppingFrame = useRef(false);
  useEffect(
    () => () => {
      if (bslFramingRef.current && !stoppingFrame.current) void emergencyStop().catch(() => {});
    },
    [emergencyStop],
  );

  const previewLayers = useMemo(
    () => previewResp?.layers?.map((layer, i) => ({
      ...layer, color_tag: QT_LAYER_PALETTE[i % QT_LAYER_PALETTE.length],
    })) ?? (previewResp ? buildStubLayersForPreview(previewResp.preview) : []),
    [previewResp],
  );

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);

  const outputGate = outputActionsGateReason?.() ?? null;
  // Frame/Start drive the physical machine, so they need a ready, idle
  // machine and an active profile regardless of the tool-specific gate.
  // Output actions (Preview, Save G-code) work offline and are not gated
  // here. This is shared by every quality-test dialog, so it lives in the
  // shell.
  const hasActiveProfile = (profiles ?? []).some((profile) => profile.id === activeProfileId);
  const machineGate: string | null =
    sessionState !== 'ready'
      ? t('dialog.quality_test.gate_not_ready')
      : !hasActiveProfile
        ? t('dialog.quality_test.gate_no_profile')
        : machineStatus?.run_state !== 'idle'
          ? t('dialog.quality_test.gate_not_idle')
          : null;
  const rotaryGate = isGalvo && activeProfile?.rotary_enabled
    ? t('dialog.quality_test.gate_rotary')
    : null;
  const liveGate = machineGate ?? rotaryGate ?? liveActionsGateReason?.() ?? outputGate;
  const boundsBlock = previewResp?.warnings.find((w) => w.kind === 'bounds_exceeded');
  const isRunning = jobProgress?.state === 'running';
  const isPaused = jobProgress?.state === 'paused';
  // A staged Ruida/Lihuiyu transfer reports Preparing: the job is live (Stop
  // must be reachable, especially on Lihuiyu where acknowledged packets may
  // already be executing) but not yet pausable.
  const isPreparing = jobProgress?.state === 'preparing';
  const isJobActive = isRunning || isPaused || isPreparing;
  const outputDisabled = outputGate !== null || busy !== null || bslFraming;
  const liveDisabled =
    liveGate !== null || boundsBlock !== undefined || busy !== null || isJobActive || bslFraming;
  const frameSize = request.kind === 'g3_focus'
    ? { initialWidth: 560, initialHeight: 600, minWidth: 480, minHeight: 380 }
    : toolKind === 'material'
      ? { initialWidth: 780, initialHeight: 640, minWidth: 620, minHeight: 460 }
      : { initialWidth: 560, initialHeight: 520, minWidth: 480, minHeight: 360 };

  const editingBlocked = picker?.loading || busy !== null || bslFraming || closeDisabled || (request.kind === 'g3_focus' && isJobActive);
  const runPreview = async (show = true) => {
    setErrorText(null);
    setBusy('preview');
    setLastPreview(null);
    setShowPreview(false);
    try {
      const response = await qualityTestService.preview(request);
      setLastPreview({ key: previewKey, response });
      setShowPreview(show);
    } catch (e) {
      setErrorText(formatQualityTestError(e as string));
    } finally {
      setBusy(null);
    }
  };

  const runFrame = async () => {
    setErrorText(null);
    setBusy('frame');
    const launchGeneration = bumpJobLifecycleGeneration();
    useMachineStore.setState({ activeJobPurpose: 'frame' });
    try {
      const progress = await qualityTestService.frame(buildRequest());
      const current = useMachineStore.getState();
      if (current.jobLifecycleGeneration === launchGeneration && current.activeJobPurpose === 'frame') {
        useMachineStore.setState({ jobProgress: progress });
      }
    } catch (e) {
      const current = useMachineStore.getState();
      if (current.jobLifecycleGeneration === launchGeneration && current.activeJobPurpose === 'frame') {
        useMachineStore.setState({ activeJobPurpose: null });
      }
      setErrorText(formatQualityTestError(e as string));
    } finally {
      setBusy(null);
    }
  };

  const runBslFrame = async () => {
    if (bslFramingRef.current) return;
    bslFramingRef.current = true;
    setErrorText(null);
    setBslFraming(true);
    try {
      await qualityTestService.bslFrame(buildRequest());
    } catch (e) {
      setErrorText(formatQualityTestError(e));
    } finally {
      bslFramingRef.current = false;
      setBslFraming(false);
    }
  };

  const finishBslFrame = async () => {
    if (!bslFramingRef.current || stoppingFrame.current) return;
    stoppingFrame.current = true;
    try {
      await emergencyStop(t('panels.machine.laser.framing_stopped'));
    } catch (e) {
      setErrorText(wrapBackendError(String(e)));
    } finally {
      stoppingFrame.current = false;
    }
  };

  const runStart = async () => {
    unlockJobAudio();
    setErrorText(null);
    setBusy('start');
    const launchGeneration = bumpJobLifecycleGeneration();
    // Quality tests are never counted production jobs, so clear any previous
    // activeJobPurpose rather than leaving 'job' or 'frame' in place.
    useMachineStore.setState({ activeJobPurpose: null });
    try {
      const progress = await qualityTestService.start(buildRequest());
      const current = useMachineStore.getState();
      if (current.jobLifecycleGeneration === launchGeneration && current.activeJobPurpose !== 'frame') {
        useMachineStore.setState({ jobProgress: progress });
      }
    } catch (e) {
      setErrorText(formatQualityTestError(e as string));
    } finally {
      setBusy(null);
    }
  };

  const runPause = async () => {
    setErrorText(null);
    setBusy('pause');
    try {
      await pauseJob();
      useMachineStore.setState((s) => ({
        jobProgress: s.jobProgress ? { ...s.jobProgress, state: 'paused' } : null,
      }));
    } catch (e) {
      setErrorText(wrapBackendError(String(e)));
    } finally {
      setBusy(null);
    }
  };

  const runResume = async () => {
    setErrorText(null);
    setBusy('resume');
    try {
      await resumeJob();
      if (jobProgress?.grbl_pause) {
        // Cycle start is a request. A door may still be restoring position.
        await useMachineStore.getState().refreshJobProgress();
        return;
      }
      useMachineStore.setState((s) => ({
        jobProgress: s.jobProgress ? { ...s.jobProgress, state: 'running' } : null,
      }));
    } catch (e) {
      setErrorText(wrapBackendError(String(e)));
    } finally {
      setBusy(null);
    }
  };

  const runStop = async () => {
    setErrorText(null);
    setBusy('stop');
    try {
      await cancelJob();
      useMachineStore.setState({ jobProgress: null });
    } catch (e) {
      setErrorText(wrapBackendError(String(e)));
    } finally {
      setBusy(null);
    }
  };

  const runSave = async () => {
    setErrorText(null);
    setBusy('save');
    try {
      const resp = await qualityTestService.exportGcode(buildRequest());
      if (resp) {
        push(t('dialog.quality_test.saved_gcode', { path: resp.path }), 'info');
      }
    } catch (e) {
      setErrorText(formatQualityTestError(e as string));
    } finally {
      setBusy(null);
    }
  };

  const runCreateOnCanvas = async () => {
    if (!createOnCanvas) return;
    setErrorText(null);
    setBusy('canvas');
    try {
      const resp = await createOnCanvas();
      await applyBackendProjectUpdate(resp.project, {
        selectedObjectIds: resp.createdObjectIds,
        selectedLayerId: resp.createdLayerIds[0] ?? null,
      });
      for (const warning of resp.warnings) {
        push(formatQualityTestWarning(warning), 'warning');
      }
      push(t('dialog.quality_test.created_on_canvas', { count: resp.createdObjectIds.length }), 'success');
    } catch (e) {
      setErrorText(formatQualityTestError(e as string));
    } finally {
      setBusy(null);
    }
  };

  return createPortal(
    <>
      <MovableResizableDialogFrame
        title={title}
        titleId={`quality-test-${toolKind}-title`}
        agentControls={{
          ...controls,
          state: {
            draft: controls?.state, preset: picker?.state, request, busy, liveGate, outputGate, errorText,
            stats: previewResp?.preview.stats, warnings: previewResp?.warnings,
            cells: previewResp?.cellLayerIds && {
              cellLayerIds: previewResp.cellLayerIds, cellColumns: previewResp.cellColumns, layers: previewResp.layers,
            },
          },
          change: editingBlocked ? undefined : picker ? (key, value) => key === 'presetId'
            ? picker.change(value) : controls?.change?.(key, value) : controls?.change,
          editable: editingBlocked ? [] : editable,
          choices: picker ? { ...controls?.choices, presetId: picker.ids } : controls?.choices,
          actions: editingBlocked ? {} : {
            ...controls?.actions, generate_preview: outputDisabled ? undefined : () => runPreview(false),
            show_preview: previewResp ? () => setShowPreview(true) : undefined,
          },
          apply: createOnCanvas && !editingBlocked ? runCreateOnCanvas : undefined,
        }}
        testId={request.kind === 'g3_focus' ? 'qt-g3-focus-dialog' : `qt-${toolKind}-dialog`}
        initialWidth={frameSize.initialWidth}
        initialHeight={frameSize.initialHeight}
        minWidth={frameSize.minWidth}
        minHeight={frameSize.minHeight}
        onRequestClose={onClose}
        closeDisabled={closeDisabled}
        footer={(
          <DialogFooter>
            <DialogButton
              icon={<Eye size={13} />}
              data-testid={`qt-${toolKind}-preview`}
              onClick={() => void runPreview()}
              disabled={outputDisabled}
            >
              {busy === 'preview' ? t('dialog.quality_test.generating') : t('dialog.quality_test.preview')}
            </DialogButton>
            {!isGalvo && (
              <DialogButton
                icon={<FileDown size={13} />}
                data-testid={`qt-${toolKind}-save`}
                onClick={() => void runSave()}
                disabled={outputDisabled}
              >
                {t('dialog.quality_test.save_gcode')}
              </DialogButton>
            )}
            {createOnCanvas && (
              <DialogButton
                icon={<Layers3 size={13} />}
                data-testid={`qt-${toolKind}-create-canvas`}
                onClick={() => void runCreateOnCanvas()}
                disabled={busy !== null || bslFraming}
              >
                {busy === 'canvas' ? t('dialog.quality_test.creating') : t('dialog.quality_test.create_on_canvas')}
              </DialogButton>
            )}
            {bslFraming ? (
              <DialogButton
                icon={<Square size={12} />}
                data-testid={`qt-${toolKind}-finish-frame`}
                onClick={finishBslFrame}
              >
                {t('panels.machine.laser.finish_framing')}
              </DialogButton>
            ) : (
              <DialogButton
                icon={<Frame size={13} />}
                data-testid={`qt-${toolKind}-frame`}
                onClick={() => void (isBsl ? runBslFrame() : runFrame())}
                disabled={uvFrameBlocked || liveDisabled}
              >
                {t('dialog.quality_test.frame')}
              </DialogButton>
            )}
            <GrblPauseNotice pause={jobProgress?.grbl_pause} />
            {isRunning ? (
              <>
                {canPause && (
                  <DialogButton
                    icon={<Pause size={13} />}
                    data-testid={`qt-${toolKind}-pause`}
                    onClick={() => void runPause()}
                    disabled={busy !== null}
                  >
                    {busy === 'pause' ? t('dialog.quality_test.pausing') : t('dialog.quality_test.pause')}
                  </DialogButton>
                )}
                <DialogButton
                  tone={DIALOG_TONE.danger}
                  icon={<Square size={12} />}
                  data-testid={`qt-${toolKind}-stop`}
                  onClick={() => void runStop()}
                  disabled={busy !== null}
                >
                  {busy === 'stop' ? t('dialog.quality_test.stopping') : t('dialog.quality_test.stop')}
                </DialogButton>
              </>
            ) : isPaused ? (
              <>
                {canPause && <DialogButton
                  tone={DIALOG_TONE.primary}
                  icon={<Play size={13} />}
                  data-testid={`qt-${toolKind}-resume`}
                  onClick={() => void runResume()}
                  disabled={busy !== null || !jobCanResume(jobProgress)}
                >
                  {busy === 'resume' ? t('dialog.quality_test.resuming') : t('dialog.quality_test.resume')}
                </DialogButton>}
                <DialogButton
                  tone={DIALOG_TONE.danger}
                  icon={<Square size={12} />}
                  data-testid={`qt-${toolKind}-stop`}
                  onClick={() => void runStop()}
                  disabled={busy !== null}
                >
                  {busy === 'stop' ? t('dialog.quality_test.stopping') : t('dialog.quality_test.stop')}
                </DialogButton>
              </>
            ) : isPreparing ? (
              <DialogButton
                tone={DIALOG_TONE.danger}
                icon={<Square size={12} />}
                data-testid={`qt-${toolKind}-stop`}
                onClick={() => void runStop()}
                disabled={busy !== null}
              >
                {busy === 'stop' ? t('dialog.quality_test.stopping') : t('dialog.quality_test.stop')}
              </DialogButton>
            ) : (
              <DialogButton
                tone={DIALOG_TONE.primary}
                icon={<Play size={13} />}
                data-testid={`qt-${toolKind}-start`}
                onClick={() => void runStart()}
                disabled={liveDisabled}
              >
                {busy === 'start' ? t('dialog.quality_test.starting') : t('dialog.quality_test.start')}
              </DialogButton>
            )}
          </DialogFooter>
        )}
      >
        <div className="min-h-0 flex-1 overflow-y-auto bg-bb-bg/20 px-4 py-3">
        {!activeProfile && (
          <div className="mb-3">
            <DialogNotice tone={DIALOG_TONE.warning} icon={<TriangleAlert size={14} />}>
              {t('dialog.quality_test.no_active_profile')}
            </DialogNotice>
          </div>
        )}
        <div className="mb-3 space-y-2 rounded-bb-panel border border-bb-border bg-bb-panel p-3">
          {picker?.element}
          {request.kind === 'g3_focus'
            ? <fieldset disabled={isJobActive || bslFraming || busy !== null} className="min-w-0 space-y-3">{children}</fieldset>
            : children}
        </div>

        {activeProfile?.galvo && toolKind !== 'focus' && (previewResp
          ? <TestCellPicker key={previewResp.preview.plan_id} profile={activeProfile} response={previewResp} />
          : <p className="mb-3 text-hint text-bb-text-muted">{t('marking.preview')}</p>)}

        {previewResp && previewResp.warnings.length > 0 && (
          <div className="mb-2">
            <DialogNotice tone={DIALOG_TONE.warning} icon={<TriangleAlert size={14} />}>
              <div className="space-y-1">
                {previewResp.warnings.map((w, i) => (
                  <div key={`${i}-${(w as QualityTestWarning).kind}`}>{formatQualityTestWarning(w)}</div>
                ))}
              </div>
            </DialogNotice>
          </div>
        )}
        {uvFrameBlocked && (
          <p role="status" className="text-hint text-bb-text-muted">{t('errors.uv_frame_disabled')}</p>
        )}
        {(outputGate || liveGate) && (
          <div className="mb-2">
            <DialogNotice testId={`qt-${toolKind}-live-gate`}>
              {t('dialog.quality_test.actions_disabled', {
                action: outputGate ? t('dialog.quality_test.quality_test_actions') : t('dialog.quality_test.frame_and_start'),
                reason: outputGate ?? liveGate,
              })}
            </DialogNotice>
          </div>
        )}
        {errorText && (
          <div className="mb-2"><DialogNotice tone={DIALOG_TONE.error} role="alert">{errorText}</DialogNotice></div>
        )}
        {previewResp && (
          <div className="mb-2">
            <DialogNotice
              testId={`qt-${toolKind}-preview-stats`}
              actions={(
                <Button tone="quiet" data-testid={`qt-${toolKind}-show-preview`} onClick={() => setShowPreview(true)}>
                  {t('dialog.quality_test.open_preview_window')}
                </Button>
              )}
            >
              {t('dialog.quality_test.preview_stats', {
                segments: previewResp.preview.stats.segment_count,
                distance: previewResp.preview.stats.total_distance_mm.toFixed(1),
                seconds: previewResp.preview.stats.estimated_duration_secs.toFixed(1),
              })}
            </DialogNotice>
          </div>
        )}
        </div>
      </MovableResizableDialogFrame>
      {showPreview && previewResp && (
        <PreviewWindow
          data={previewResp.preview}
          g3FocusTest={request.kind === 'g3_focus'}
          previewState="current"
          layers={previewLayers}
          workspace={previewWorkspace}
          onClose={() => setShowPreview(false)}
        />
      )}
    </>,
    document.body,
  );
}

/**
 * Material-preset chip rendered above each quality-test dialog's form. Routes through the
 * transient `apply_material_preset_to_seed` command so picks update dialog defaults without
 * touching the active project's layer or undo history.
 */
function useMaterialPresetPicker(onApplied?: (entry: CutEntry) => void) {
  const enabled = !!onApplied;
  const { t } = useTranslation();
  const push = useNotificationStore((s) => s.push);
  const profileId = useMachineStore(s => s.activeProfileId);
  const [presets, setPresets] = useState<MaterialPreset[]>([]);
  const [selected, setSelected] = useState<string>('');
  const [warnings, setWarnings] = useState<MaterialApplyWarning[]>([]);
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    if (!enabled) return;
    materialService
      .getPresets()
      .then((list) => setPresets(Array.isArray(list) ? list : []))
      .catch((e) => push(t('dialog.quality_test.load_presets_failed', { detail: String(e) }), 'warning'));
  }, [enabled, push, t]);

  if (!onApplied || presets.length === 0) return null;
  const handlePick = async (presetId: string) => {
    setSelected(presetId);
    setWarnings([]);
    if (!presetId) return;
    setLoading(true);
    try {
      const seed = makeSeedCutEntry('fill');
      const { entry, warnings: ws } = await qualityTestService.applyMaterialPresetToSeed(
        presetId,
        seed,
      );
      const machine = useMachineStore.getState();
      if (machine.activeProfileId !== profileId) {
        setSelected('');
        return 'Machine profile changed. Refresh workspace_state.';
      }
      const features = activeCapabilities(machine);
      if (!features.acceptsRecipe(entry.galvo)) {
        setSelected('');
        const message = t('dialog.quality_test.apply_preset_failed', {
          detail: [entry.galvo?.source_id, t('common.machine_unsupported')].filter(Boolean).join(' · '),
        });
        push(message, 'warning');
        return message;
      }
      setWarnings(ws);
      onApplied(entry);
    } catch (e) {
      setSelected('');
      const message = t('dialog.quality_test.apply_preset_failed', { detail: String(e) });
      push(message, 'warning');
      return message;
    } finally {
      setLoading(false);
    }
  };

  const element = (
    <div className="border-b border-bb-border pb-2 mb-2 space-y-1">
      <Select
        label={t('dialog.quality_test.seed_material_setting')}
        testId="qt-preset-picker"
        value={selected}
        disabled={loading}
        onChange={(value) => { void handlePick(value); }}
        options={[
          { value: '', label: t('dialog.quality_test.custom_no_preset') },
          ...presets.map((p) => {
            const source = p.entries?.[0]?.galvo?.source_id;
            return { value: p.id, label: `${p.material} · ${p.name}${source ? ` · ${source}` : ''}` };
          }),
        ]}
      />
      {warnings.length > 0 && (
        <DialogNotice tone={DIALOG_TONE.warning}>
          {warnings.map((w, i) => (
            <div key={i}>{w.message}</div>
          ))}
        </DialogNotice>
      )}
    </div>
  );
  const ids = ['', ...presets.map(p => p.id)];
  return {
    element, ids, loading,
    state: { presetId: selected, warnings, loading, presets: presets.map(({ id, material, name }) => ({ id, material, name })) },
    async change(value: unknown) {
      if (typeof value !== 'string' || !ids.includes(value)) throw new Error('Unknown material preset.');
      const error = await handlePick(value);
      if (error) throw new Error(error);
    },
  };
}

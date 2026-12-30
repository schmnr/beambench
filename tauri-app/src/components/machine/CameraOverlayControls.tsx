import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { AlignCamera, Check, FitToBed, Move, RefreshCw, Save, Search, X } from '../../icons';
import { CameraResetButton } from '../dialogs/CameraResetButton';
import { ToolButton } from '../shared/ToolButton';
import { useMachineStore } from '../../stores/machineStore';
import { selectAlignmentPreview, useCameraStore } from '../../stores/cameraStore';
import { useProjectStore } from '../../stores/projectStore';
import type { CameraFrameHandle } from '../../types/camera';
import { cameraFrameAssetUrl } from '../../services/cameraFrameAsset';
import { transformKeepingCameraCenter, drawCameraWorkArea, frameMatchesSavedMapping } from '../../canvas/cameraOverlay';
import { fitsCameraWorkArea, useCameraWorkArea } from './cameraWorkArea';
import { useCameraToneFilter } from './CameraToneFilter';
import { rangeTrackBackground } from '../shared/RangeInput';
import { NumberInput } from '../shared/NumberInput';
import { Toggle } from '../shared/Toggle';
import { useAppStore } from '../../stores/appStore';
import {
  displayToMm, labelWithUnit, lengthStep, lengthUnitLabel, mmToDisplay, roundDisplayLength,
} from '../../utils/lengthUnits';

interface CameraCaptureActionsProps {
  selector?: ReactNode;
  networkAction?: ReactNode;
  liveView?: ReactNode;
  controlsEnabled: boolean;
  onRescan: () => void;
  onCapture: () => void;
  /** False while the no-camera empty state carries the Rescan button. */
  showRescan?: boolean;
}

/** Looks for cameras again. */
export function RescanCamerasButton({ onRescan }: { onRescan: () => void }) {
  const { t } = useTranslation();
  const loading = useCameraStore((s) => s.loading || !!s.focusRun);
  return (
    <ToolButton label={t('panels.machine.camera.rescan_cameras')} icon={<Search size={16} aria-hidden />}
      onClick={onRescan} disabled={loading} />
  );
}

export function CameraCaptureActions({
  controlsEnabled,
  onRescan,
  onCapture,
  selector,
  networkAction,
  liveView,
  showRescan = true,
}: CameraCaptureActionsProps) {
  const { t } = useTranslation();
  const loading = useCameraStore((s) => s.loading);
  const focusing = useCameraStore((s) => !!s.focusRun);
  const captureStage = useCameraStore((s) => s.captureStage);
  const error = useCameraStore((s) => s.error);
  const hasPreviousFrame = useCameraStore((s) => Boolean(s.overlayState?.frame));
  const stageKey = captureStage === 'idle' || captureStage === 'success' || captureStage === 'error'
    ? null
    : `panels.machine.camera.capture_stage.${captureStage}`;

  return (
    <div className="space-y-1.5">
      <div className="flex flex-wrap items-center justify-center gap-1.5">
        {selector && <div className="min-w-0 flex-1">{selector}</div>}
        {showRescan && <RescanCamerasButton onRescan={onRescan} />}
        {networkAction}
        {liveView}
        <ToolButton
          label={t('panels.machine.camera.capture_new_image')}
          tone="primary"
          disabled={!controlsEnabled || focusing}
          busy={loading}
          onClick={onCapture}
          icon={<RefreshCw size={16} aria-hidden />}
        />
      </div>
      {loading && stageKey && <div role="status" className="text-hint text-bb-text-soft">{t(stageKey)}</div>}
      {captureStage === 'error' && error && hasPreviousFrame && (
        <div role="status" className="text-hint text-bb-warning-fg">
          {t('panels.machine.camera.capture_failed_preserved')}
        </div>
      )}
    </div>
  );
}

/** Width of the work area picture drawn for the still preview. */
const STILL_PREVIEW_WIDTH_PX = 640;

export function CameraStillPreview({ frame }: { frame: CameraFrameHandle | null | undefined }) {
  const { t, i18n } = useTranslation();
  const src = useMemo(() => {
    if (!frame) return null;
    return cameraFrameAssetUrl(frame.file_path, frame.handle_id);
  }, [frame]);
  // Drawn the way the canvas shows it, where the camera has a saved placement.
  const overlay = useCameraStore((s) => s.overlayState);
  const alignment = useCameraStore((s) => s.alignment);
  const calibration = useCameraStore((s) => s.calibration);
  const preview = useCameraStore(selectAlignmentPreview);
  const placement = useCameraWorkArea();
  const tone = useCameraToneFilter();
  const image = useRef<HTMLImageElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const [onWorkArea, setOnWorkArea] = useState(false);
  const drawWorkArea = useCallback(() => {
    const picture = image.current;
    const target = canvas.current;
    const savedAlignment = preview ?? overlay?.alignment ?? alignment;
    const savedCalibration = overlay?.calibration ?? calibration;
    const fits = placement
      && frame
      && fitsCameraWorkArea(placement, frame.width_px, frame.height_px)
      && frameMatchesSavedMapping(frame, savedAlignment, savedCalibration);
    const context = fits && picture && target ? target.getContext('2d') : null;
    if (!placement || !picture || !target || !context) {
      setOnWorkArea(false);
      return;
    }
    const pxPerMm = STILL_PREVIEW_WIDTH_PX / placement.bedWidthMm;
    target.width = STILL_PREVIEW_WIDTH_PX;
    target.height = Math.round(placement.bedHeightMm * pxPerMm);
    context.clearRect(0, 0, target.width, target.height);
    drawCameraWorkArea(context, picture, placement, pxPerMm);
    setOnWorkArea(true);
  }, [alignment, calibration, frame, overlay, placement, preview]);
  useEffect(() => {
    if (image.current?.complete && image.current.naturalWidth > 0) drawWorkArea();
    else setOnWorkArea(false);
  }, [drawWorkArea, src]);
  const capturedTime = useMemo(() => {
    if (!frame?.captured_at) return null;
    const capturedAt = new Date(frame.captured_at);
    if (Number.isNaN(capturedAt.getTime())) return null;
    return new Intl.DateTimeFormat(i18n.resolvedLanguage, {
      hour: 'numeric',
      minute: '2-digit',
      second: '2-digit',
    }).format(capturedAt);
  }, [frame?.captured_at, i18n.resolvedLanguage]);

  if (!frame || !src) return null;

  return (
    <div className="space-y-1">
      <div className="text-hint text-bb-text-muted">
        {t('panels.machine.camera.latest_capture', { width: frame.width_px, height: frame.height_px })}
        {capturedTime && (
          <span> · {t('panels.machine.camera.captured_at', { time: capturedTime })}</span>
        )}
      </div>
      <div className="h-32 overflow-hidden rounded-bb-control bg-bb-track shadow-[inset_0_0_0_1px_rgb(var(--bb-button-border))]">
        {tone.defs}
        <img
          ref={image}
          style={tone.style}
          src={src}
          alt={t('panels.machine.camera.latest_camera_capture_alt')}
          hidden={onWorkArea}
          onLoad={drawWorkArea}
          className="w-full h-full object-contain"
        />
        <canvas
          ref={canvas}
          style={tone.style}
          hidden={!onWorkArea}
          role="img"
          aria-label={onWorkArea ? t('panels.machine.camera.latest_camera_capture_alt') : undefined}
          className="w-full h-full object-contain"
        />
      </div>
    </div>
  );
}

/** The shared slider look (`bb-range`), sized to share a row with its label and value. */
const CAMERA_RANGE_CLASS = 'bb-range min-w-0 w-full disabled:cursor-not-allowed disabled:opacity-50';

export function CameraOverlayControls() {
  const { t } = useTranslation();
  const hasActiveProfile = useMachineStore((s) => s.activeProfileId !== null);
  const overlayVisible = useCameraStore((s) => s.overlayVisible);
  const overlayOpacity = useCameraStore((s) => s.overlayOpacity);
  const setOverlayVisible = useCameraStore((s) => s.setOverlayVisible);
  const setOverlayOpacity = useCameraStore((s) => s.setOverlayOpacity);
  const overlayTone = useCameraStore((s) => s.overlayTone);
  const setOverlayTone = useCameraStore((s) => s.setOverlayTone);

  return (
    <div className="space-y-2">
      <Toggle
        label={t('panels.machine.camera.overlay')}
        disabled={!hasActiveProfile}
        checked={hasActiveProfile && overlayVisible}
        onChange={setOverlayVisible}
      />
      <div className="grid grid-cols-[fit-content(38%)_minmax(0,1fr)_auto] gap-x-3 gap-y-1">
        <label className="col-span-full grid min-h-bb-control grid-cols-subgrid items-center text-label text-bb-text-muted">
          <span className="[overflow-wrap:anywhere]">{t('panels.machine.camera.opacity')}</span>
          <input type="range"
            min={0}
            max={1}
            step={0.05}
            disabled={!hasActiveProfile}
            value={overlayOpacity}
            onChange={(event) => setOverlayOpacity(Number(event.currentTarget.value))}
            className={CAMERA_RANGE_CLASS}
            style={{ background: rangeTrackBackground(overlayOpacity, 0, 1) }}
          />
          <span className="w-8 text-right tabular-nums text-bb-text-soft">{Math.round(overlayOpacity * 100)}%</span>
        </label>
        <label className="col-span-full grid min-h-bb-control grid-cols-subgrid items-center text-label text-bb-text-muted">
          <span className="[overflow-wrap:anywhere]">{t('panels.machine.camera.exposure')}</span>
          <input type="range"
            min={-1}
            max={1}
            step={0.05}
            disabled={!hasActiveProfile}
            value={overlayTone.exposure}
            onChange={(event) => setOverlayTone({ exposure: Number(event.currentTarget.value) })}
            onDoubleClick={() => setOverlayTone({ exposure: 0 })}
            className={CAMERA_RANGE_CLASS}
            style={{ background: rangeTrackBackground(overlayTone.exposure, -1, 1) }}
          />
          <span className="w-8 text-right tabular-nums text-bb-text-soft">{Math.round(overlayTone.exposure * 100)}</span>
        </label>
        <label className="col-span-full grid min-h-bb-control grid-cols-subgrid items-center text-label text-bb-text-muted">
          <span className="[overflow-wrap:anywhere]">{t('panels.machine.camera.shadows')}</span>
          <input type="range"
            min={0}
            max={1}
            step={0.05}
            disabled={!hasActiveProfile}
            value={overlayTone.shadows}
            onChange={(event) => setOverlayTone({ shadows: Number(event.currentTarget.value) })}
            onDoubleClick={() => setOverlayTone({ shadows: 0 })}
            className={CAMERA_RANGE_CLASS}
            style={{ background: rangeTrackBackground(overlayTone.shadows, 0, 1) }}
          />
          <span className="w-8 text-right tabular-nums text-bb-text-soft">{Math.round(overlayTone.shadows * 100)}</span>
        </label>
      </div>
      <MaterialThicknessField />
    </div>
  );
}

/**
 * How thick the material on the bed is. A camera lined up from a lasered
 * pattern redraws its picture for the top of the material, so the overlay
 * stays right on a box or a thick board without a new line-up.
 */
function MaterialThicknessField() {
  const { t } = useTranslation();
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const alignment = useCameraStore((s) => s.alignment ?? s.overlayState?.alignment ?? null);
  // The camera and machine profile the saved thickness belongs to.
  const owner = `${useCameraStore((s) => s.selectedCameraId)}:${useMachineStore((s) => s.activeProfileId)}`;
  const setMaterialThickness = useCameraStore((s) => s.setMaterialThickness);
  const preview = useCameraStore(selectAlignmentPreview);
  const savedMm = alignment?.pattern_fit?.surface_height_mm ?? 0;
  // The value being typed or stepped, until its save has landed. The stepper
  // arrows repeat quickly, so only the value they stop on is saved.
  const [pendingMm, setPendingMm] = useState<number | null>(null);
  const saveTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const waitingMm = useRef<number | null>(null);
  // The camera and profile the waiting value was typed for.
  const waitingOwner = useRef(owner);
  // The panel closing saves a value still waiting, so the edit is kept,
  // unless the camera or profile changed in the same moment: then it
  // belonged to the old one. Declared first: on closing, cleanups run in
  // this order.
  useEffect(() => () => {
    const mm = waitingMm.current;
    if (saveTimer.current) clearTimeout(saveTimer.current);
    if (mm !== null && waitingOwner.current === materialThicknessOwner()) {
      void setMaterialThickness(mm);
    }
  }, [setMaterialThickness]);
  // Another camera or profile: a value still waiting belonged to the old
  // one, so it must not be saved onto the new one.
  useEffect(() => () => {
    if (saveTimer.current) clearTimeout(saveTimer.current);
    saveTimer.current = null;
    waitingMm.current = null;
    setPendingMm(null);
  }, [owner]);

  // A laser that focuses by moving its head carries the camera with it, so
  // the top of the material stays where the pattern was. Nothing to type.
  if (preview || !alignment || (alignment.pattern_fit?.constant_working_distance ?? !!alignment.centered_bed_mm)) return null;
  if (!alignment.pattern_fit) return null;
  const shownMm = pendingMm ?? savedMm;

  const change = (value: number) => {
    const mm = displayToMm(value, displayUnit);
    if (saveTimer.current) clearTimeout(saveTimer.current);
    if (Math.abs(mm - savedMm) <= 1e-6) {
      waitingMm.current = null;
      setPendingMm(null);
      return;
    }
    setPendingMm(mm);
    waitingMm.current = mm;
    waitingOwner.current = owner;
    saveTimer.current = setTimeout(() => {
      saveTimer.current = null;
      waitingMm.current = null;
      if (owner !== materialThicknessOwner()) return;
      void setMaterialThickness(mm).finally(() => {
        // A newer value typed meanwhile stays until its own save lands.
        setPendingMm((current) => (current === mm ? null : current));
      });
    }, MATERIAL_THICKNESS_SAVE_DELAY_MS);
  };

  return (
    <div className="space-y-1">
      <NumberInput
        label={labelWithUnit(t('panels.machine.camera.material_thickness'), lengthUnitLabel(displayUnit))}
        value={roundDisplayLength(mmToDisplay(shownMm, displayUnit), displayUnit)}
        min={0}
        step={lengthStep(displayUnit)}
        wrapLabel
        commit="blur"
        onChange={change}
      />
      {savedMm > 0 && (
        <p className="text-hint text-bb-text-muted">{t('panels.machine.camera.material_thickness_estimate')}</p>
      )}
    </div>
  );
}

const MATERIAL_THICKNESS_SAVE_DELAY_MS = 300;

/** The selected camera and active profile right now, as one key. */
function materialThicknessOwner(): string {
  return `${useCameraStore.getState().selectedCameraId}:${useMachineStore.getState().activeProfileId}`;
}

export function CameraOverlayStatus() {
  const { t } = useTranslation();
  const overlayState = useCameraStore((s) => s.overlayState);
  const calibration = useCameraStore((s) => s.calibration);
  const alignment = useCameraStore((s) => s.alignment);
  const draftOverlayTransform = useCameraStore((s) => s.draftOverlayTransform);
  const overlayAdjustMode = useCameraStore((s) => s.overlayAdjustMode);
  const overlayDraftDirty = useCameraStore((s) => s.overlayDraftDirty);

  const preview = useCameraStore(selectAlignmentPreview);
  const savedAlignment = alignment ?? overlayState?.alignment ?? null;
  const savedMapping = calibration ?? overlayState?.calibration ?? null;
  const frame = overlayState?.frame ?? null;
  const savedMappingApplies = Boolean(
    frame
    && overlayState?.overlay_ready !== false
    && frameMatchesSavedMapping(frame, savedAlignment, savedMapping),
  );
  const displayedAlignment = preview ?? savedAlignment;
  const activeAlignment = preview ?? (savedMappingApplies ? savedAlignment : null);
  const activeMapping = savedMappingApplies ? savedMapping : null;
  // The preview already carries the resolution and capture time. Only call out
  // overlay state when it changes how to interpret the picture or needs action.
  const overlayStatus = preview || overlayDraftDirty
    ? t('panels.machine.camera.status.unsaved_changes')
    : overlayAdjustMode
      ? t('panels.machine.camera.status.adjusting_overlay')
      : !frame || activeAlignment || activeMapping
        ? null
        : draftOverlayTransform
          ? t('panels.machine.camera.status.preview_fitted_to_bed')
          : t('panels.machine.camera.status.no_alignment');
  const alignmentText = displayedAlignment?.source === 'manual_adjust'
    ? t('panels.machine.camera.alignment.manual')
    : displayedAlignment && `${Math.round(displayedAlignment.quality_score * 100)}%`;

  return <>
    {alignmentText && (
      <span className="tabular-nums">{t('panels.machine.camera.alignment_status', { alignment: alignmentText })}</span>
    )}
    {savedMapping && (
      <span className="tabular-nums">
        {t('dialog.camera_calibration.title')}: {Math.round(savedMapping.quality_score * 100)}%
      </span>
    )}
    {overlayStatus && (
      <span role="status" className="basis-full text-bb-warning-fg">
        {t('panels.machine.camera.overlay_status', { status: overlayStatus })}
      </span>
    )}
  </>;
}

export function CameraOverlaySetupControls({ controlsEnabled, onAlign }: {
  controlsEnabled: boolean;
  onAlign: () => void;
}) {
  const { t } = useTranslation();
  const project = useProjectStore((s) => s.project);
  const overlayState = useCameraStore((s) => s.overlayState);
  const calibration = useCameraStore((s) => s.calibration);
  const alignment = useCameraStore((s) => s.alignment);
  const draftOverlayTransform = useCameraStore((s) => s.draftOverlayTransform);
  const overlayAdjustMode = useCameraStore((s) => s.overlayAdjustMode);
  const overlayDraftDirty = useCameraStore((s) => s.overlayDraftDirty);
  const beginOverlayAdjust = useCameraStore((s) => s.beginOverlayAdjust);
  const exitOverlayAdjust = useCameraStore((s) => s.exitOverlayAdjust);
  const fitDraftOverlayToWorkspace = useCameraStore((s) => s.fitDraftOverlayToWorkspace);
  const saveDraftAlignment = useCameraStore((s) => s.saveDraftAlignment);
  const discardDraftOverlay = useCameraStore((s) => s.discardDraftOverlay);

  const frame = overlayState?.frame ?? null;
  const savedMapping = calibration ?? overlayState?.calibration ?? null;
  const savedAlignment = alignment ?? overlayState?.alignment ?? null;
  const savedMappingApplies = Boolean(
    frame
    && overlayState?.overlay_ready !== false
    && frameMatchesSavedMapping(frame, savedAlignment, savedMapping),
  );
  const hasSavedTransform = savedMappingApplies && (savedAlignment !== null || savedMapping !== null);
  const workspace = project?.workspace ?? null;
  const preview = useCameraStore(selectAlignmentPreview);
  const hasDraft = draftOverlayTransform !== null;
  const enabled = controlsEnabled && !preview;
  const canAdjust = enabled && !!frame && (hasDraft || hasSavedTransform || !!workspace);
  const canFit = enabled && !!frame && !!workspace;
  const canSave = enabled && !!draftOverlayTransform && (!hasSavedTransform || overlayDraftDirty);
  const showDiscard = !hasSavedTransform && hasDraft;

  return (
    <div data-camera-actions tabIndex={-1} role="group" aria-label={t('panels.machine.camera.advanced_actions')}
      className="flex flex-wrap items-center justify-center gap-1.5">
      <ToolButton
        label={overlayAdjustMode ? t('panels.machine.camera.done_adjusting') : t('panels.machine.camera.adjust_overlay')}
        icon={overlayAdjustMode ? <Check size={16} aria-hidden /> : <Move size={16} aria-hidden />}
        tone={overlayAdjustMode ? 'tint' : undefined}
        disabled={!canAdjust}
        onClick={() => overlayAdjustMode ? exitOverlayAdjust() : beginOverlayAdjust(workspace)}
      />
      {overlayAdjustMode && draftOverlayTransform && frame && (
        <NumberInput
          label={labelWithUnit(t('workshop.rotate_image'), '°')}
          value={draftOverlayTransform.rotation_deg}
          step={0.1}
          disabled={!enabled}
          onChange={rotation_deg => {
            const current = useCameraStore.getState();
            const draft = current.draftOverlayTransform;
            if (!draft || !current.overlayAdjustMode || current.overlayState?.frame?.handle_id !== frame.handle_id) return;
            const warp = savedMappingApplies ? savedAlignment?.image_warp : null;
            useCameraStore.getState().setDraftOverlayTransform(transformKeepingCameraCenter(
              warp?.output_width_px ?? frame.width_px, warp?.output_height_px ?? frame.height_px,
              draft, { scale: draft.scale, rotation_deg },
            ));
          }}
        />
      )}
      <ToolButton label={t('panels.machine.camera.fit_to_bed')} icon={<FitToBed size={16} aria-hidden />}
        disabled={!canFit} onClick={() => fitDraftOverlayToWorkspace(workspace)} />
      <ToolButton label={t('panels.machine.camera.save_alignment')} icon={<Save size={16} aria-hidden />}
        tone="primary" disabled={!canSave} onClick={() => void saveDraftAlignment()} />
      {showDiscard && (
        <ToolButton label={t('panels.machine.camera.discard_preview')} icon={<X size={16} aria-hidden />}
          disabled={!enabled} onClick={discardDraftOverlay} />
      )}
      <ToolButton label={t('panels.machine.camera.align_camera')} icon={<AlignCamera size={16} aria-hidden />}
        hint={enabled && !frame ? t('panels.machine.camera.capture_before_alignment') : undefined}
        tone={canSave ? undefined : 'primary'} disabled={!enabled || !frame} onClick={onAlign} />
      <span className="mx-1 h-4 w-px bg-bb-border" aria-hidden />
      {calibration && !alignment && <CameraResetButton type="calibration" disabled={!enabled} />}
      <CameraResetButton type="alignment" disabled={!enabled} />
    </div>
  );
}

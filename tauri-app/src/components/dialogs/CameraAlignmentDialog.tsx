import { draftControls, inRange, pointControls } from '../../commands/dialogControl';
import { CameraResetButton } from './CameraResetButton';
import { ToolButton } from '../shared/ToolButton';
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { useCameraStore } from '../../stores/cameraStore';
import { useProjectStore } from '../../stores/projectStore';
import { useMachineStore } from '../../stores/machineStore';
import { useAppStore } from '../../stores/appStore';
import { PatternPhoto } from './PatternPhoto';
import type { AlignmentPoint, CameraAlignment, CameraFrameHandle, PatternSolution, PatternPixel } from '../../types/camera';
import type { Point2D, Project, Workspace } from '../../types/project';
import { mapCameraPixelThroughWarp, mapCameraPixelToWorkspace } from '../../canvas/cameraOverlay';
import { cameraFrameAssetUrl } from '../../services/cameraFrameAsset';
import { canvasToMachinePoint, machineToCanvasPoint } from '../../utils/workspaceCoordinates';
import { Toggle } from '../shared/Toggle';
import { NumberInput } from '../shared/NumberInput';
import { Button } from '../shared/Button';
import { SegmentedControl } from '../shared/SegmentedControl';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DIALOG_TONE, DialogNotice, DialogSectionHeader } from '../shared/DialogPrimitives';
import { Plus, Save, Trash2, Square } from '../../icons';
import { mmToDisplay, displayToMm, roundDisplayLength, lengthStep, lengthUnitLabel, labelWithUnit } from '../../utils/lengthUnits';
import { machineService } from '../../services/machineService';
import { cameraService } from '../../services/cameraService';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { withFocusCamera } from '../machine/bslUi';

/** About the size of the old dialog (up to 920 wide, 88% of the screen tall); the body scrolls. */
const INITIAL_WIDTH = 920;
const INITIAL_HEIGHT = 760;
const MIN_WIDTH = 560;
const MIN_HEIGHT = 420;

interface CameraAlignmentDialogProps {
  onClose: () => void;
}

interface CameraAlignmentDraft {
  points: AlignmentPoint[];
  activePointIndex: number;
  pickedPointIndexes: number[];
}

const alignmentDrafts = new Map<string, CameraAlignmentDraft>();

/**
 * A placed pattern waiting to be lined up, per machine and camera. The dialog
 * is closed to burn the pattern, so this outlives it until a result is saved.
 */
interface PatternProgress {
  width: number;
  height: number;
  /** The picture of the board taken before the burn, if one was taken. */
  beforeFrameId: string | null;
}

const patternProgress = new Map<string, PatternProgress>();

/** Older camera services used the zoom target to signal manual picking. */
function canMarkRings(solution: Extract<PatternSolution, { found: number }>) {
  return solution.can_mark ?? Boolean(solution.centre);
}

/** How the camera is lined up: from a lasered pattern, by clicking points, or on the laser by itself. */
type LineUpMode = 'pattern' | 'points' | 'auto';

/** The modes offered, with their label keys: the pattern first, automatic only on a galvo laser. */
function lineUpModes(canAutoAlign: boolean): [LineUpMode, string][] {
  const modes: [LineUpMode, string][] = [
    ['pattern', 'dialog.camera_alignment.mode_pattern'],
    ['points', 'dialog.camera_alignment.mode_points'],
  ];
  if (canAutoAlign) modes.push(['auto', 'dialog.camera_alignment.auto_button']);
  return modes;
}

/** The lens a result corrects: measured from a pattern, or the factory lens. */
function lensDescriptionKey(alignment: CameraAlignment) {
  if (alignment.pattern_fit?.factory_lens) return 'dialog.camera_alignment.factory_lens';
  const kind = alignment.pattern_fit?.lens.kind;
  if (kind === 'fisheye') return 'dialog.camera_alignment.lens_pattern_fisheye';
  if (kind === 'pinhole') return 'dialog.camera_alignment.lens_pattern_standard';
  return alignment.image_warp?.pinhole_lens ? 'dialog.camera_alignment.factory_lens' : null;
}

export function resetCameraAlignmentDraftsForTests() {
  alignmentDrafts.clear();
  patternProgress.clear();
}

/** The generic insets rarely land on the outer rings. Use the actual
 * centres when the placed pattern still forms an axis-aligned grid. */
function patternGrid(project: Project | null, workspace: Workspace | null) {
  if (!project || !workspace) return null;
  const layers = project.layers.filter((layer) => layer.camera_pattern);
  if (layers.length !== 1) return null;
  const { pitch_mm: pitch, cols, rows } = layers[0].camera_pattern!;
  // Concentric rings can differ by a tiny amount after a move. Match by
  // distance so a rounding boundary cannot split a single grid cell.
  const coordinate = (axis: number[], value: number) => {
    const match = axis.find((v) => Math.abs(v - value) <= 0.002);
    if (match !== undefined) return match;
    axis.push(value);
    return value;
  };
  const xs: number[] = [];
  const ys: number[] = [];
  const cells = new Set<string>();
  for (const obj of project.objects) {
    if (obj.layer_id !== layers[0].id || obj.data.type === 'group') continue;
    if (obj.data.type !== 'shape' || obj.data.kind !== 'ellipse') return null;
    const { min, max } = obj.bounds;
    // Object transforms act around the centre. Only translation moves it.
    const x = coordinate(xs, (min.x + max.x) / 2 + obj.transform.tx);
    const y = coordinate(ys, (min.y + max.y) / 2 + obj.transform.ty);
    cells.add(`${x},${y}`);
  }
  if (cells.size !== rows * cols || cells.size !== xs.length * ys.length) return null;
  if (xs.length !== cols && xs.length !== rows) return null;
  const axis = (values: number[], field: number, drawing: number) => {
    const sorted = values.map((v) => v + (field - drawing) / 2).sort((a, b) => a - b);
    if (sorted.length < 3 || sorted.length % 2 === 0 || sorted.some((v, i) =>
      v < 0 || v > field || Math.abs(v - sorted[0] - i * pitch) > 0.002)) return null;
    return sorted;
  };
  const x = axis(xs, workspace.bed_width_mm, project.workspace.bed_width_mm);
  const y = axis(ys, workspace.bed_height_mm, project.workspace.bed_height_mm);
  return x && y ? { x, y } : null;
}

function defaultPoints(
  frameWidth: number,
  frameHeight: number,
  workspace: Workspace | null,
  pointCount: 4 | 9,
): AlignmentPoint[] {
  const bedWidth = workspace?.bed_width_mm ?? 100;
  const bedHeight = workspace?.bed_height_mm ?? 100;
  const grid = patternGrid(useProjectStore.getState().project, workspace);
  const ratios = pointCount === 9 ? [0.1, 0.5, 0.9] : [0.08, 0.92];
  const at = (axis: number[], i: number) => axis[i * (axis.length - 1) / (ratios.length - 1)];
  const pairs = ratios.flatMap((yRatio, row) => ratios.map((xRatio, col) => ({
    camera: { x: frameWidth * xRatio, y: frameHeight * yRatio },
    canvas: grid ? { x: at(grid.x, col), y: at(grid.y, row) } : { x: bedWidth * xRatio, y: bedHeight * yRatio },
  })));
  return pairs.map(({ camera, canvas }) => {
    const machine = workspace ? canvasToMachinePoint(canvas, workspace) : canvas;
    return {
      camera_x: camera.x,
      camera_y: camera.y,
      workspace_x_mm: machine.x,
      workspace_y_mm: machine.y,
    };
  });
}

export function CameraAlignmentDialog({ onClose }: CameraAlignmentDialogProps) {
  const { t } = useTranslation();
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const alignment = useCameraStore((s) => s.alignment);
  const overlayState = useCameraStore((s) => s.overlayState);
  const solveAlignment = useCameraStore((s) => s.solveAlignment);
  const saveAlignment = useCameraStore((s) => s.saveAlignment);
  const projectWorkspace = useProjectStore((s) => s.project?.workspace);
  const activeProfile = useMachineStore((s) => s.profiles.find((p) => p.id === s.activeProfileId));
  const physicalBed = activeProfile?.firmware_type === 'bsl' && !activeProfile.rotary_enabled;
  const workspace = physicalBed ? activeProfile : projectWorkspace ?? activeProfile ?? null;
  const frame = overlayState?.frame ?? null;
  const frameWidth = frame?.width_px ?? 100;
  const frameHeight = frame?.height_px ?? 100;
  const frameUrl = frame ? cameraFrameAssetUrl(frame.file_path, frame.handle_id) : null;
  const draftKey = frame && overlayState?.selected_camera_id
    ? [activeProfile?.id, overlayState.selected_camera_id, frame.handle_id,
      workspace?.bed_width_mm, workspace?.bed_height_mm, workspace?.origin].join(':')
    : null;
  const restoredDraft = draftKey ? alignmentDrafts.get(draftKey) : null;

  const [points, setPoints] = useState<AlignmentPoint[]>(() =>
    restoredDraft?.points ?? defaultPoints(frameWidth, frameHeight, workspace, 9));
  const [activePointIndex, setActivePointIndex] = useState(restoredDraft?.activePointIndex ?? 0);
  const [pickedPointIndexes, setPickedPointIndexes] = useState<Set<number>>(
    () => new Set(restoredDraft?.pickedPointIndexes ?? []),
  );
  const [draftWasRestored] = useState(Boolean(restoredDraft));
  const [draftDirty, setDraftDirty] = useState(Boolean(restoredDraft));
  const [solvedAlignment, setSolvedAlignment] = useState<CameraAlignment | null>(restoredDraft ? null : alignment);
  const [solvedFrameId, setSolvedFrameId] = useState<string | null>(null);
  const [autoAligning, setAutoAligning] = useState(false);
  const [autoError, setAutoError] = useState<string | null>(null);
  const [mode, setMode] = useState<LineUpMode>(restoredDraft ? 'points' : 'pattern');
  const selectedCameraId = useCameraStore((s) => s.selectedCameraId);
  const patternKey = `${activeProfile?.id ?? ''}:${selectedCameraId ?? ''}`;
  const [savedPattern] = useState(() => patternProgress.get(patternKey) ?? null);
  // Pattern sizes are kept in mm; the fields show the user's units. A galvo
  // starts at its field, anything else at the whole work area.
  const [patternSize, setPatternSize] = useState(() => {
    if (savedPattern) return { width: savedPattern.width, height: savedPattern.height };
    const area = projectWorkspace ?? activeProfile ?? null;
    const field = activeProfile?.galvo ? activeProfile : null;
    return {
      width: Math.min(field?.bed_width_mm ?? Infinity, area?.bed_width_mm ?? 100),
      height: Math.min(field?.bed_height_mm ?? Infinity, area?.bed_height_mm ?? 100),
    };
  });
  const [patternBusy, setPatternBusy] = useState(false);
  const [patternLiningUp, setPatternLiningUp] = useState(false);
  // Something to fix before the burn that placing found, such as Start From.
  const [patternNotice, setPatternNotice] = useState<string | null>(null);
  const [patternPlaced, setPatternPlaced] = useState(Boolean(savedPattern));
  // A pattern layer already on the canvas (placed before a restart, say) can
  // be lined up too, without a before picture.
  const patternOnCanvas = useProjectStore((s) => s.project?.layers.some((layer) => layer.camera_pattern) ?? false);
  const lineUpReady = patternPlaced || patternOnCanvas;
  const [beforeFrameId, setBeforeFrameId] = useState<string | null>(savedPattern?.beforeFrameId ?? null);
  const [review, setReview] = useState<{ frame: CameraFrameHandle; solution: PatternSolution } | null>(null);
  const patternResult = review && 'alignment' in review.solution ? review.solution.alignment : null;
  // Verification always uses the actual board surface. Only Save asks
  // the backend to redraw for the bare bed, keeping the measured pose.
  const [boardMm, setBoardMm] = useState(0);
  const [mountOverride, setMountOverride] = useState(alignment?.pattern_fit?.constant_working_distance);
  const constantDistance = mountOverride ?? patternResult?.pattern_fit?.constant_working_distance
    ?? Boolean(patternResult?.centered_bed_mm);
  const validThickness = constantDistance || (Number.isFinite(boardMm) && boardMm >= 0);
  const recovery = review && 'found' in review.solution ? review.solution : null;
  const canMark = recovery && canMarkRings(recovery);
  const [marks, setMarks] = useState<PatternPixel[] | null>(null);
  const [justPlaced, setJustPlaced] = useState(false);
  const phases = ['prepare', 'burn', 'capture', 'verify'];
  const step = patternResult ? 3 : !lineUpReady ? 0 : justPlaced ? 1 : 2;
  const [patternError, setPatternError] = useState<string | null>(null);
  // Bumped whenever a shown result is put away, so a line-up still running then is dropped.
  const patternRun = useRef(0);
  // A second click on Save while the first is still saving does nothing.
  const patternSaving = useRef(false);
  // Shown on the buttons: nothing else starts while the save is under way.
  const [patternSavingNow, setPatternSavingNow] = useState(false);
  const showMeasuredArea = useCameraStore((s) => s.showMeasuredArea);
  const preview = mode === 'pattern' ? patternResult : mode === 'points' ? solvedAlignment : null;
  const previewFrameId = mode === 'pattern' ? review?.frame.handle_id : solvedFrameId;
  useEffect(() => {
    if (!preview || !previewFrameId || previewFrameId !== frame?.handle_id) return;
    useCameraStore.setState({ alignmentPreview: { frameId: previewFrameId, alignment: preview } });
    return () => useCameraStore.setState({ alignmentPreview: null });
  }, [preview, previewFrameId, frame?.handle_id]);

  const manualAlignment = solvedAlignment?.source === 'manual_adjust';
  const imageViewport = useRef<HTMLDivElement>(null);
  const [zoomCenter, setZoomCenter] = useState<Point2D | null>(null);
  useLayoutEffect(() => {
    const viewport = imageViewport.current;
    if (viewport && zoomCenter) {
      viewport.scrollLeft = zoomCenter.x - viewport.clientWidth / 2;
      viewport.scrollTop = zoomCenter.y - viewport.clientHeight / 2;
    }
  }, [zoomCenter]);
  const [check, setCheck] = useState<{
    alignment: CameraAlignment;
    frameId: string;
    pixel: Point2D | null;
  } | null>(null);
  const canCheck = workspace && solvedAlignment && frame
    && (solvedAlignment.image_width_px == null || solvedAlignment.image_width_px === frameWidth)
    && (solvedAlignment.image_height_px == null || solvedAlignment.image_height_px === frameHeight);
  const activeCheck = canCheck && check?.alignment === solvedAlignment && check.frameId === frame.handle_id
    ? check : null;
  const checkPixel = activeCheck?.pixel;
  const warp = activeCheck?.alignment.image_warp;
  const overlayPoint = checkPixel && warp
    ? mapCameraPixelThroughWarp(checkPixel, frameWidth, frameHeight, warp) : checkPixel;
  const canvasPoint = activeCheck && overlayPoint
    ? mapCameraPixelToWorkspace(overlayPoint, activeCheck.alignment.transform) : null;
  // A legacy alignment was solved in drawing coordinates. Its original bed
  // dimensions were never recorded. Keep its existing readout until remeasured.
  const checkWorkspace = activeCheck?.alignment.centered_bed_mm && workspace
    ? {
      ...workspace,
      bed_width_mm: activeCheck.alignment.centered_bed_mm[0],
      bed_height_mm: activeCheck.alignment.centered_bed_mm[1],
    }
    : projectWorkspace ?? workspace;
  const bedPoint = checkWorkspace && canvasPoint ? canvasToMachinePoint(canvasPoint, checkWorkspace) : canvasPoint;

  useEffect(() => {
    if (!draftKey || !draftDirty) return;
    alignmentDrafts.set(draftKey, {
      points,
      activePointIndex,
      pickedPointIndexes: [...pickedPointIndexes],
    });
  }, [activePointIndex, draftDirty, draftKey, pickedPointIndexes, points]);

  const applyPointLayout = (pointCount: 4 | 9) => {
    setPoints(defaultPoints(frameWidth, frameHeight, workspace, pointCount));
    setActivePointIndex(0);
    setPickedPointIndexes(new Set());
    setDraftDirty(true);
    setSolvedAlignment(null);
  };

  const updatePoint = (index: number, patch: Partial<AlignmentPoint>) => {
    setSolvedAlignment(null);
    setDraftDirty(true);
    if ('camera_x' in patch || 'camera_y' in patch) {
      setPickedPointIndexes((current) => new Set(current).add(index));
    }
    setPoints((current) =>
      current.map((point, pointIndex) =>
        pointIndex === index ? { ...point, ...patch } : point,
      ),
    );
  };

  const addPoint = () => {
    setSolvedAlignment(null);
    setDraftDirty(true);
    setPoints((current) => [
      ...current,
      { camera_x: 0, camera_y: 0, workspace_x_mm: 0, workspace_y_mm: 0 },
    ]);
  };

  const removePoint = (index: number) => {
    setSolvedAlignment(null);
    setDraftDirty(true);
    setPoints((current) => current.filter((_, pointIndex) => pointIndex !== index));
    setPickedPointIndexes(new Set());
    setActivePointIndex((current) => Math.min(current, points.length - 2));
  };

  const pickImagePoint = (event: MouseEvent<HTMLButtonElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;
    const cameraX = ((event.clientX - rect.left) / rect.width) * frameWidth;
    const cameraY = ((event.clientY - rect.top) / rect.height) * frameHeight;
    if (cameraX < 0 || cameraX > frameWidth || cameraY < 0 || cameraY > frameHeight) return;
    if (activeCheck) {
      setCheck({ ...activeCheck, pixel: { x: cameraX, y: cameraY } });
      return;
    }
    updatePoint(activePointIndex, { camera_x: cameraX, camera_y: cameraY });
    setActivePointIndex((current) => Math.min(current + 1, points.length - 1));
  };

  const validationIssues = useMemo(() => {
    const issues: string[] = [];
    if (frame && pickedPointIndexes.size < points.length) {
      issues.push(t('dialog.camera_alignment.validation.pick_all', {
        picked: pickedPointIndexes.size,
        total: points.length,
      }));
    }

    const cameraKeys = points.map((point) => `${point.camera_x.toFixed(2)}:${point.camera_y.toFixed(2)}`);
    if (new Set(cameraKeys).size !== cameraKeys.length) {
      issues.push(t('dialog.camera_alignment.validation.duplicate_camera'));
    }
    const workspaceKeys = points.map((point) =>
      `${point.workspace_x_mm.toFixed(3)}:${point.workspace_y_mm.toFixed(3)}`);
    if (new Set(workspaceKeys).size !== workspaceKeys.length) {
      issues.push(t('dialog.camera_alignment.validation.duplicate_workspace'));
    }

    const cameraXs = points.map((point) => point.camera_x);
    const cameraYs = points.map((point) => point.camera_y);
    const cameraSpreadX = Math.max(...cameraXs) - Math.min(...cameraXs);
    const cameraSpreadY = Math.max(...cameraYs) - Math.min(...cameraYs);
    if (frame && (
      cameraSpreadX < frameWidth * 0.15
      || cameraSpreadY < frameHeight * 0.15
    )) {
      issues.push(t('dialog.camera_alignment.validation.weak_camera_spread'));
    }

    const workspaceXs = points.map((point) => point.workspace_x_mm);
    const workspaceYs = points.map((point) => point.workspace_y_mm);
    const workspaceSpreadX = Math.max(...workspaceXs) - Math.min(...workspaceXs);
    const workspaceSpreadY = Math.max(...workspaceYs) - Math.min(...workspaceYs);
    if (workspace && (
      workspaceSpreadX < workspace.bed_width_mm * 0.15
      || workspaceSpreadY < workspace.bed_height_mm * 0.15
    )) {
      issues.push(t('dialog.camera_alignment.validation.weak_workspace_spread'));
    }

    if (workspace && points.some((point) => (
      point.workspace_x_mm < 0
      || point.workspace_y_mm < 0
      || point.workspace_x_mm > workspace.bed_width_mm
      || point.workspace_y_mm > workspace.bed_height_mm
    ))) {
      issues.push(t('dialog.camera_alignment.validation.outside_workspace'));
    }
    return issues;
  }, [frame, frameHeight, frameWidth, pickedPointIndexes, points, t, workspace]);

  const handleInputKeyDown = (event: KeyboardEvent<HTMLInputElement>, pointIndex: number) => {
    if (event.key !== 'Enter') return;
    event.preventDefault();
    event.stopPropagation();
    const dialog = event.currentTarget.closest('[role="dialog"]');
    const inputs = dialog
      ? [...dialog.querySelectorAll<HTMLInputElement>('input[type="number"]')]
      : [];
    const currentIndex = inputs.indexOf(event.currentTarget);
    const nextInput = currentIndex >= 0 ? inputs[currentIndex + 1] : null;
    if (nextInput) {
      nextInput.focus();
      nextInput.select();
      setActivePointIndex(Math.min(Math.floor((currentIndex + 1) / 4), points.length - 1));
    } else {
      event.currentTarget.blur();
      setActivePointIndex(pointIndex);
    }
  };

  const handleSolve = async () => {
    const solvePoints = workspace
      ? points.map((point) => {
          const canvasPoint = machineToCanvasPoint(
            { x: point.workspace_x_mm, y: point.workspace_y_mm },
            workspace,
          );
          return {
            ...point,
            workspace_x_mm: canvasPoint.x,
            workspace_y_mm: canvasPoint.y,
          };
        })
      : points;
    const input = { points: solvePoints };
    const next = physicalBed ? await solveAlignment(input, true) : await solveAlignment(input);
    setSolvedFrameId(frame?.handle_id ?? null);
    setSolvedAlignment(next);
  };

  // The laser frames an outline and finds it in its own camera, so no points
  // are clicked. The result is saved, and a new picture shows it.
  const canAutoAlign = physicalBed;
  // The mirrors are moving while it runs, so the dialog stays until it ends.
  const close = () => {
    if (autoAligning || patternSaving.current) return;
    clearPatternResult();
    onClose();
  };
  const handleAutoAlign = async () => {
    if (autoAligning) return;
    setAutoAligning(true);
    setAutoError(null);
    try {
      const measured = await withFocusCamera(() => machineService.alignBslCamera());
      const camera = useCameraStore.getState();
      await camera.adoptSavedAlignment(measured);
      if (draftKey) alignmentDrafts.delete(draftKey);
      onClose();
      void camera.captureFrame(projectWorkspace);
    } catch (error) {
      setAutoError(localizeBackendMessage(backendErrorMessage(error)));
    } finally {
      setAutoAligning(false);
    }
  };

  /** Hide a pattern result and its outline on the canvas. */
  const clearPatternResult = () => {
    patternRun.current += 1;
    setPatternBusy(false);
    setPatternLiningUp(false);
    setReview(null);
    setMarks(null);
    setPatternError(null);
    showMeasuredArea(null);
  };
  // A result still shown goes with the dialog; the outline left after Save stays a while.
  useEffect(() => () => {
    patternRun.current += 1;
    const camera = useCameraStore.getState();
    if (!camera.measuredAreaLingers) camera.showMeasuredArea(null);
  }, []);

  const chooseMode = (next: LineUpMode) => {
    if (next === mode || patternBusy || autoAligning || patternSaving.current) return;
    clearPatternResult();
    if (next === 'points' && !draftDirty && patternOnCanvas) {
      setPoints(defaultPoints(frameWidth, frameHeight, workspace, 9));
    }
    setMode(next);
  };

  /** Take a camera picture through the usual capture; or null if none was taken. */
  const takePicture = async () => {
    const camera = useCameraStore.getState();
    const previous = camera.overlayState?.frame?.handle_id ?? null;
    await camera.captureFrame(projectWorkspace);
    const frame = useCameraStore.getState().overlayState?.frame;
    return frame && frame.handle_id !== previous ? frame : null;
  };

  const handlePlacePattern = async () => {
    if (patternBusy) return;
    clearPatternResult();
    setPatternNotice(null);
    const run = patternRun.current;
    setPatternBusy(true);
    try {
      const placed = await cameraService.placePattern(
        patternSize.width,
        patternSize.height,
        useCameraStore.getState().selectedCameraId,
      );
      await useProjectStore.getState().applyBackendProjectUpdate(placed.project, { selectedLayerId: placed.layer_id });
      const progress: PatternProgress = { ...patternSize, beforeFrameId: null };
      patternProgress.set(patternKey, progress);
      if (run !== patternRun.current) return;
      setPatternPlaced(true);
      setJustPlaced(true);
      setPatternNotice(placed.notice ?? null);
      setBeforeFrameId(null);
      // The "before" picture, of the board before anything is burned on it.
      const before = await takePicture();
      if (run !== patternRun.current) return;
      progress.beforeFrameId = before?.handle_id ?? null;
      setBeforeFrameId(progress.beforeFrameId);
    } catch (error) {
      if (run === patternRun.current) setPatternError(localizeBackendMessage(backendErrorMessage(error)));
    } finally {
      if (run === patternRun.current) setPatternBusy(false);
    }
  };

  const handlePatternLineUp = async (picks?: [PatternPixel, PatternPixel, PatternPixel]) => {
    if (patternBusy || patternSaving.current) return;
    if (!picks) clearPatternResult();
    setJustPlaced(false);
    setPatternError(null);
    const run = patternRun.current;
    setPatternBusy(true);
    setPatternLiningUp(true);
    try {
      const after = picks ? review?.frame : await takePicture();
      if (run !== patternRun.current) return;
      if (!after) {
        const captureError = useCameraStore.getState().error;
        if (captureError) setPatternError(localizeBackendMessage(captureError));
        return;
      }
      const solution = await cameraService.solvePatternAlignment(
        after.handle_id, beforeFrameId, selectedCameraId, ...(picks ? [picks] : []),
      );
      if (run !== patternRun.current) return;
      setReview({ frame: after, solution });
      if ('alignment' in solution) {
        setMarks(null);
        showMeasuredArea(solution.alignment);
      } else if (picks) {
        setMarks(canMarkRings(solution) ? [] : null);
        setPatternError(t('dialog.camera_alignment.mark_mismatch'));
      }
    } catch (error) {
      if (run === patternRun.current) setPatternError(localizeBackendMessage(backendErrorMessage(error)));
    } finally {
      if (run === patternRun.current) {
        setPatternBusy(false);
        setPatternLiningUp(false);
      }
    }
  };

  const handleSavePattern = async () => {
    if (!patternResult || patternSaving.current || !validThickness) return;
    const fit = patternResult.pattern_fit;
    if (!fit) return;
    const saved = {
      ...patternResult,
      pattern_fit: {
        ...fit,
        ...(mountOverride === undefined ? {} : { constant_working_distance: mountOverride }),
        ...(!constantDistance && boardMm > 0 ? { calibration_thickness_mm: boardMm } : {}),
      },
    };
    patternSaving.current = true;
    setPatternSavingNow(true);
    try {
      try {
        await saveAlignment(saved);
      } catch {
        // Store already surfaced the error; keep the result for another try.
        return;
      }
      patternProgress.delete(patternKey);
      // The pattern has done its job: take it off the canvas so it is not
      // burned with the next design. It is one undo step, like any layer removal.
      const project = useProjectStore.getState();
      for (const layer of project.project?.layers.filter((l) => l.camera_pattern) ?? []) {
        await project.removeLayer(layer.id);
      }
      clearPatternResult();
      // Show the measured area on the canvas, where it can be seen, for a while.
      useCameraStore.getState().lingerMeasuredArea(saved);
      onClose();
    } finally {
      patternSaving.current = false;
      setPatternSavingNow(false);
    }
  };

  const formatLength = (mm: number) =>
    `${mmToDisplay(mm, displayUnit).toFixed(displayUnit === 'inches' ? 4 : 2)} ${lengthUnitLabel(displayUnit)}`;

  const handleSave = async () => {
    if (!solvedAlignment) return;
    try {
      await saveAlignment(solvedAlignment);
      if (draftKey) alignmentDrafts.delete(draftKey);
      onClose();
    } catch {
      // Store already surfaced the error; keep the dialog open for retry/inspection.
    }
  };

  const handleReset = () => {
    if (draftKey) alignmentDrafts.delete(draftKey);
    setPoints(defaultPoints(frameWidth, frameHeight, workspace, points.length === 4 ? 4 : 9));
    setPickedPointIndexes(new Set());
    setActivePointIndex(0);
    setDraftDirty(false);
    setSolvedAlignment(null);
  };

  const activePoint = points[activePointIndex] ?? points[0];
  const bedWidth = workspace?.bed_width_mm ?? 100;
  const bedHeight = workspace?.bed_height_mm ?? 100;
  const canSolve = points.length >= 4 && validationIssues.length === 0;
  const table = pointControls(points, updatePoint, addPoint, removePoint);
  const marking = mode === 'pattern' && canMark && marks !== null;
  const [markX, setMarkX] = useState(0);
  const [markY, setMarkY] = useState(0);
  const blocked = autoAligning || patternSavingNow || patternBusy;
  const general = draftControls(
    { mode, ...patternSize, boardMm, constantDistance, markX, markY },
    blocked ? {} : {
      mode: chooseMode,
      ...(marking && {
        markX: x => setMarkX(inRange(x, 0, (review?.frame.width_px ?? frameWidth) - 1)),
        markY: y => setMarkY(inRange(y, 0, (review?.frame.height_px ?? frameHeight) - 1)),
      }),
      ...(mode === 'pattern' && {
        width: width => setPatternSize({ ...patternSize, width }),
        height: height => setPatternSize({ ...patternSize, height }),
        boardMm: v => setBoardMm(Math.max(0, v)), constantDistance: setMountOverride,
      }),
    }, undefined, { mode: lineUpModes(canAutoAlign).map(([option]) => option) },
  );
  const manual = mode === 'points' && !blocked;
  const alignmentControls = {
    ...general,
    state: { mode, ...patternSize, boardMm, constantDistance, points, validationIssues, solvedAlignment,
      patternResult, patternError, patternNotice, lineUpReady, frameWidth, frameHeight, autoError, blocked,
      beforeFrameId, reviewFrameId: review?.frame.handle_id, recovery, marks, markX, markY,
      activePointIndex, pickedPointIndexes: [...pickedPointIndexes] },
    editable: [...(general.editable ?? []), ...(manual ? table.editable ?? [] : [])],
    change: (key: string, value: unknown) => manual && table.editable?.includes(key)
      ? table.change?.(key, value) : general.change?.(key, value),
    actions: blocked ? {} : {
      ...(manual && table.actions),
      layout_4: manual ? () => applyPointLayout(4) : undefined,
      layout_9: manual ? () => applyPointLayout(9) : undefined,
      mark_rings: mode === 'pattern' && canMark ? () => { setMarks([]); setPatternError(null); } : undefined,
      add_mark: marking && marks && marks.length < 3 ? () => {
        setMarks([...marks, [markX, markY]]);
        setPatternError(null);
      } : undefined,
      undo_mark: marking && marks?.length ? () => setMarks(marks.slice(0, -1)) : undefined,
      solve_marks: marking && marks?.length === 3 ? () => handlePatternLineUp([marks[0], marks[1], marks[2]]) : undefined,
      solve: manual && canSolve ? handleSolve : undefined,
      line_up: mode === 'pattern' && lineUpReady ? () => handlePatternLineUp() : undefined,
      place_pattern: mode === 'pattern' ? handlePlacePattern : undefined,
      save_pattern: mode === 'pattern' && patternResult && validThickness ? handleSavePattern : undefined,
    },
    apply: manual && solvedAlignment ? handleSave : undefined,
  };

  const qualityTone = solvedAlignment && solvedAlignment.quality_score >= 0.9
    ? DIALOG_TONE.success
    : solvedAlignment && solvedAlignment.quality_score >= 0.7 ? DIALOG_TONE.warning : DIALOG_TONE.error;
  const alignmentDetails = solvedAlignment && <>
    {lensDescriptionKey(solvedAlignment) && <div>{t(lensDescriptionKey(solvedAlignment)!)}</div>}
    <div>{t('dialog.camera_alignment.scale', { value: solvedAlignment.transform.scale.toFixed(5) })}</div>
    <div>{t('dialog.camera_alignment.rotation', { value: solvedAlignment.transform.rotation_deg.toFixed(3) })}</div>
    <div>
      {t('dialog.camera_alignment.translation', {
        x: solvedAlignment.transform.translation_x.toFixed(3),
        y: solvedAlignment.transform.translation_y.toFixed(3),
      })}
    </div>
  </>;

  // Escape never closed this dialog, so the frame keeps it that way; the
  // backdrop and Close go through close(), which waits while a galvo laser aligns
  // itself or a pattern result saves.
  return createPortal(
    <MovableResizableDialogFrame
      agentControls={alignmentControls}
      title={t('dialog.camera_alignment.title')}
      titleId="camera-alignment-dialog-title"
      testId="camera-alignment-dialog"
      initialWidth={INITIAL_WIDTH}
      initialHeight={INITIAL_HEIGHT}
      minWidth={MIN_WIDTH}
      minHeight={MIN_HEIGHT}
      onRequestClose={close}
      closeDisabled={autoAligning || patternSavingNow}
      closeOnBackdropClick
      closeOnEscape={false}
    >
      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto px-[18px] py-3 text-label">
        <div className="flex">
          <SegmentedControl
            label={t('dialog.camera_alignment.mode_label')}
            value={mode}
            options={lineUpModes(canAutoAlign).map(([value, labelKey]) => ({ value, label: t(labelKey) }))}
            onChange={chooseMode}
            disabled={autoAligning || patternSavingNow || patternBusy}
          />
        </div>

        {mode === 'pattern' && (
          <section className="overflow-hidden rounded-bb-panel bg-bb-panel shadow-bb-panel">
            {/* Step header: the flow's name, then its steps with the current one marked. */}
            <DialogSectionHeader
              title={t('dialog.camera_alignment.mode_pattern')}
              description={(
                <ol className="flex flex-wrap gap-x-4 gap-y-1">
                  {phases.map((phase, index) => (
                    <li key={phase} aria-current={index === step ? 'step' : undefined}
                      className={index === step ? 'font-semibold text-bb-accent' : 'text-bb-text-muted'}>
                      {index + 1}. {t(`dialog.camera_alignment.step_${phase}`)}
                    </li>
                  ))}
                </ol>
              )}
            />
            <div className="space-y-3 p-3">
            {!review && !patternLiningUp && (
              <details key={String(lineUpReady)} open={!lineUpReady} className="space-y-2 text-bb-text-muted">
                <summary className={lineUpReady ? 'cursor-pointer' : 'hidden'}>{t('dialog.camera_alignment.pattern_place')}</summary>
                <p className="text-bb-text-muted">{t('dialog.camera_alignment.pattern_size_help')}</p>
                <p className="text-bb-text">{t('dialog.camera_alignment.pattern_focus')}</p>
                <div className="flex flex-wrap items-end gap-3">
                  <NumberInput
                    label={labelWithUnit(t('dialog.camera_alignment.pattern_width'), lengthUnitLabel(displayUnit))}
                    value={roundDisplayLength(mmToDisplay(patternSize.width, displayUnit), displayUnit)}
                    onChange={(value) => setPatternSize((size) => ({ ...size, width: displayToMm(value, displayUnit) }))}
                    min={0}
                    step={lengthStep(displayUnit, 10, 0.5)}
                    disabled={patternBusy}
                  />
                  <NumberInput
                    label={labelWithUnit(t('dialog.camera_alignment.pattern_height'), lengthUnitLabel(displayUnit))}
                    value={roundDisplayLength(mmToDisplay(patternSize.height, displayUnit), displayUnit)}
                    onChange={(value) => setPatternSize((size) => ({ ...size, height: displayToMm(value, displayUnit) }))}
                    min={0}
                    step={lengthStep(displayUnit, 10, 0.5)}
                    disabled={patternBusy}
                  />
                  <Button
                    tone={lineUpReady ? 'default' : 'primary'}
                    disabled={patternBusy}
                    onClick={() => void handlePlacePattern()}
                  >
                    {t('dialog.camera_alignment.pattern_place')}
                  </Button>
                </div>
              </details>
            )}
            {lineUpReady && !review && !patternLiningUp && (
              <>
                {justPlaced && <p className="text-bb-text">{t('dialog.camera_alignment.pattern_placed')}</p>}
                {patternNotice && (
                  <DialogNotice tone={DIALOG_TONE.info} role="none">
                    {patternNotice}
                  </DialogNotice>
                )}
                <p className="text-bb-text">{t(justPlaced ? 'dialog.camera_alignment.after_burn' : 'dialog.camera_alignment.pattern_ready')}</p>
              </>
            )}
            {lineUpReady && !patternResult && !patternLiningUp && !marks && (
              <>
                {recovery && (
                  <DialogNotice tone={DIALOG_TONE.warning} role="alert">
                    {t('dialog.camera_alignment.mark_missing', { found: recovery.found, total: recovery.total })}
                  </DialogNotice>
                )}
                {canAutoAlign && !justPlaced && <p className="text-bb-text">{t('dialog.camera_alignment.pattern_bsl')}</p>}
                <div className="flex flex-wrap gap-2">
                  {justPlaced && (
                    <Button tone="primary" disabled={patternBusy} onClick={close}>
                      {t('common.close')}
                    </Button>
                  )}
                  <Button tone={justPlaced ? 'default' : 'primary'} disabled={patternBusy} onClick={() => void handlePatternLineUp()}>
                    {t(recovery ? 'dialog.camera_alignment.pattern_again' : 'dialog.camera_alignment.pattern_line_up')}
                  </Button>
                  {canMark && (
                    <Button onClick={() => { setMarks([]); setPatternError(null); }}>
                      {t('dialog.camera_alignment.mark_manually')}
                    </Button>
                  )}
                </div>
              </>
            )}
            {review && recovery && marks && (
              <>
                <PatternPhoto frame={review.frame} pixels={marks} centre={recovery.centre ?? undefined} busy={patternBusy}
                  onPick={(p) => { setMarks((prev) => prev && prev.length < 3 ? [...prev, p] : prev); setPatternError(null); }} />
                <div className="flex flex-wrap gap-2">
                  <Button tone="primary"
                    disabled={patternBusy || marks.length !== 3} onClick={() => void handlePatternLineUp([marks[0], marks[1], marks[2]])}>
                    {t('dialog.camera_alignment.solve')}
                  </Button>
                  <Button disabled={patternBusy || !marks.length} onClick={() => setMarks(marks.slice(0, -1))}>
                    {t('menus.edit.undo')}
                  </Button>
                  <Button disabled={patternBusy} onClick={() => { setMarks(null); setPatternError(null); }}>
                    {t('common.cancel')}
                  </Button>
                </div>
              </>
            )}
            {patternLiningUp && (
              <p role="status" className="text-bb-text">{t('dialog.camera_alignment.pattern_lining_up')}</p>
            )}
            {patternError && (
              <DialogNotice tone={DIALOG_TONE.warning} role="alert">
                {patternError}
              </DialogNotice>
            )}
            {review && 'pixels' in review.solution && (
              <div className="space-y-2 text-bb-text">
                <p>{t('dialog.camera_alignment.pattern_verify')}</p>
                <PatternPhoto frame={review.frame} pixels={review.solution.pixels} />
              </div>
            )}
            {patternResult?.pattern_fit && (
              <DialogNotice tone={DIALOG_TONE.success} role="none">
                <div className="space-y-1">
                  <p className="font-medium">
                    {t('dialog.camera_alignment.pattern_result', {
                      rings: patternResult.pattern_fit.point_count,
                      typical: formatLength(patternResult.pattern_fit.typical_error_mm),
                      worst: formatLength(patternResult.pattern_fit.worst_error_mm),
                    })}
                  </p>
                  <p>{t('dialog.camera_alignment.pattern_estimated')}</p>
                  {lensDescriptionKey(patternResult) && <p>{t(lensDescriptionKey(patternResult)!)}</p>}
                  <div className="max-w-xl space-y-1 py-1">
                    <Toggle
                      label={t('dialog.camera_alignment.constant_distance')}
                      checked={constantDistance}
                      onChange={setMountOverride}
                      disabled={patternSavingNow}
                    />
                    {!constantDistance && (
                      <>
                        <NumberInput
                          label={labelWithUnit(t('dialog.camera_alignment.board_thickness'), lengthUnitLabel(displayUnit))}
                          value={roundDisplayLength(mmToDisplay(boardMm, displayUnit), displayUnit)}
                          onChange={(value) => setBoardMm(displayToMm(value, displayUnit))}
                          min={0}
                          step={lengthStep(displayUnit, 0.1, 0.01)}
                          disabled={patternSavingNow}
                        />
                        <p className="text-hint text-bb-text-muted">{t('dialog.camera_alignment.board_zero')}</p>
                      </>
                    )}
                  </div>
                  <div className="flex flex-wrap gap-2 pt-1">
                    <Button tone="primary" disabled={patternSavingNow || !validThickness} onClick={() => void handleSavePattern()}>
                      {t('common.save')}
                    </Button>
                    <Button disabled={patternBusy || patternSavingNow} onClick={() => void handlePatternLineUp()}>
                      {t('dialog.camera_alignment.pattern_again')}
                    </Button>
                  </div>
                </div>
              </DialogNotice>
            )}
            </div>
          </section>
        )}

        {mode === 'auto' && canAutoAlign && (
          <section className="overflow-hidden rounded-bb-panel bg-bb-panel shadow-bb-panel">
            <DialogSectionHeader
              title={t('dialog.camera_alignment.auto_title')}
              description={t('dialog.camera_alignment.auto_help')}
              actions={autoAligning ? (
                // Red edge, as the Laser Control Stop: it stops the machine.
                <Button
                  tone="danger"
                  icon={<Square size={14} weight="fill" aria-hidden />}
                  onClick={() => void useMachineStore.getState().emergencyStop()}
                >
                  {t('panels.machine.laser.stop')}
                </Button>
              ) : (
                <Button tone="primary" onClick={() => void handleAutoAlign()}>
                  {t('dialog.camera_alignment.auto_button')}
                </Button>
              )}
            />
            {(autoAligning || autoError) && (
              <div className="space-y-2 p-3">
                {autoAligning && <p role="status" className="text-bb-text">{t('dialog.camera_alignment.auto_running')}</p>}
                {autoError && <DialogNotice tone={DIALOG_TONE.warning} role="alert">{autoError}</DialogNotice>}
              </div>
            )}
          </section>
        )}

        {mode === 'points' && <>
        <p className="text-bb-text-muted">
          {t('dialog.camera_alignment.help')}
        </p>

        {draftWasRestored && (
          <DialogNotice tone={DIALOG_TONE.info} role="none">
            {t('dialog.camera_alignment.draft_restored')}
          </DialogNotice>
        )}

        <div className="flex items-center justify-between gap-3">
          <div className="font-medium text-bb-text">
            {t('dialog.camera_alignment.progress', {
              current: activePointIndex + 1,
              total: points.length,
            })}
          </div>
          <div className="text-bb-text-muted">
            {t('dialog.camera_alignment.picked_progress', {
              picked: pickedPointIndexes.size,
              total: points.length,
            })}
          </div>
        </div>

        <div className="flex flex-wrap gap-2" role="group" aria-label={t('dialog.camera_alignment.layout')}>
          <Button onClick={() => applyPointLayout(4)}>
            {t('dialog.camera_alignment.quick_points')}
          </Button>
          <Button tone="primary" onClick={() => applyPointLayout(9)}>
            {t('dialog.camera_alignment.wide_angle_points')}
          </Button>
        </div>

        {frameUrl && activePoint && (
          <div className={`grid grid-cols-1 gap-3 ${activeCheck ? '' : 'md:grid-cols-[minmax(0,1fr)_15rem]'}`}>
            <div className="min-w-0">
              <div className="mb-1 space-y-1 text-bb-text-muted">
                <Button
                  aria-pressed={Boolean(zoomCenter)}
                  onClick={() => setZoomCenter(zoomCenter ? null : checkPixel ?? { x: activePoint.camera_x, y: activePoint.camera_y })}
                >
                  {t('dialog.camera_alignment.actual_pixels')}
                </Button>
                {canCheck && (
                  <label className="flex items-center gap-2 text-bb-text">
                    <input type="checkbox"
                      checked={Boolean(activeCheck)}
                      onChange={(event) => setCheck(event.target.checked
                        ? { alignment: solvedAlignment, frameId: frame.handle_id, pixel: null }
                        : null)}
                    />
                    {t('dialog.camera_alignment.check_position')}
                  </label>
                )}
                <div>
                  {activeCheck
                    ? t('dialog.camera_alignment.check_instruction')
                    : t('dialog.camera_alignment.click_instruction', { index: activePointIndex + 1 })}
                </div>
              </div>
              <div ref={imageViewport} className="max-h-72 overflow-auto">
                <button type="button" onClick={pickImagePoint}
                  className={`relative mx-auto block overflow-hidden rounded-bb-control outline outline-1 outline-bb-control-border bg-bb-bg cursor-crosshair ${zoomCenter ? 'max-w-none' : 'max-w-full'}`}
                  aria-label={activeCheck ? t('dialog.camera_alignment.check_position') : t('dialog.camera_alignment.point', { index: activePointIndex + 1 })}
                >
                  <img
                    src={frameUrl}
                    alt=""
                    draggable={false}
                    className={zoomCenter ? 'block max-w-none' : 'block max-h-72 max-w-full w-auto h-auto'}
                    style={zoomCenter ? { width: frameWidth, height: frameHeight } : undefined}
                  />
                  {checkPixel && (
                    <span
                      aria-hidden="true"
                      className="pointer-events-none absolute h-3 w-3 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white ring-1 ring-black"
                      style={{ left: `${100 * checkPixel.x / frameWidth}%`, top: `${100 * checkPixel.y / frameHeight}%` }}
                    />
                  )}
                  {!activeCheck && points.map((point, index) => pickedPointIndexes.has(index) && (
                    <span
                      key={index}
                      className={`absolute flex h-5 w-5 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full border-2 text-hint font-semibold pointer-events-none ${index === activePointIndex ? 'border-bb-accent bg-bb-bg text-bb-accent' : 'border-bb-success bg-bb-success text-bb-on-success'}`}
                      style={{
                        left: `${Math.max(0, Math.min(100, (point.camera_x / frameWidth) * 100))}%`,
                        top: `${Math.max(0, Math.min(100, (point.camera_y / frameHeight) * 100))}%`,
                      }}
                    >
                      {index + 1}
                    </span>
                  ))}
                </button>
              </div>
              {checkPixel && (
                <output className="mt-1 block text-bb-text" aria-live="polite">
                  {t('dialog.camera_alignment.active_coordinate', {
                    x: bedPoint ? roundDisplayLength(mmToDisplay(bedPoint.x, displayUnit), displayUnit) : '—',
                    y: bedPoint ? roundDisplayLength(mmToDisplay(bedPoint.y, displayUnit), displayUnit) : '—',
                    unit: lengthUnitLabel(displayUnit),
                  })}
                </output>
              )}
            </div>

            {!activeCheck && <div>
              <div className="mb-1 text-bb-text-muted">
                {t('dialog.camera_alignment.bed_reference')}
              </div>
              {/* 4:3 by padding, which old WebKit lays out like aspect-ratio. */}
              <div className="relative h-0 rounded-bb-control border border-bb-control-border bg-bb-bg pb-[75%]">
                {points.map((point, index) => {
                  const canvasPt = workspace
                    ? machineToCanvasPoint({ x: point.workspace_x_mm, y: point.workspace_y_mm }, workspace)
                    : { x: point.workspace_x_mm, y: point.workspace_y_mm };
                  const left = Math.max(0, Math.min(100, (canvasPt.x / bedWidth) * 100));
                  const top = Math.max(0, Math.min(100, (canvasPt.y / bedHeight) * 100));
                  return (
                    <button key={index} type="button"
                      className={`absolute flex h-5 w-5 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full border-2 text-hint font-semibold ${index === activePointIndex ? 'border-bb-accent bg-bb-bg text-bb-accent' : pickedPointIndexes.has(index) ? 'border-bb-success bg-bb-success text-bb-on-success' : 'border-bb-control-border bg-bb-surface text-bb-text'}`}
                      style={{ left: `${left}%`, top: `${top}%` }}
                      onClick={() => setActivePointIndex(index)}
                      aria-label={t('dialog.camera_alignment.select_bed_point', { index: index + 1 })}
                    >
                      {index + 1}
                    </button>
                  );
                })}
              </div>
              <div className="mt-2 text-bb-text-muted">
                {t('dialog.camera_alignment.active_coordinate', {
                  x: roundDisplayLength(mmToDisplay(activePoint.workspace_x_mm, displayUnit), displayUnit),
                  y: roundDisplayLength(mmToDisplay(activePoint.workspace_y_mm, displayUnit), displayUnit),
                  unit: lengthUnitLabel(displayUnit),
                })}
              </div>
            </div>}
          </div>
        )}

        {!activeCheck && validationIssues.length > 0 && (
          <DialogNotice tone={DIALOG_TONE.warning} role="none">
            <div className="font-medium">{t('dialog.camera_alignment.check_points')}</div>
            <ul className="mt-1 list-disc space-y-0.5 pl-4">
              {validationIssues.map((issue) => <li key={issue}>{issue}</li>)}
            </ul>
          </DialogNotice>
        )}

        <div className="space-y-2">
          {points.map((point, index) => (
            <div
              key={index}
              data-alignment-point-index={index}
              className={`rounded-bb-control border p-2 ${index === activePointIndex ? 'border-bb-accent bg-bb-accent/5' : 'border-bb-border'}`}
            >
              <div className="mb-1 flex items-center justify-between">
                <label className="flex items-center gap-2 font-medium text-bb-text">
                  <input type="radio"
                    name="camera-alignment-point"
                    checked={index === activePointIndex}
                    onChange={() => setActivePointIndex(index)}
                  />
                  {t('dialog.camera_alignment.point', { index: index + 1 })}
                </label>
                {points.length > 3 && (
                  <ToolButton label={t('dialog.camera_alignment.remove')} icon={<Trash2 size={16} aria-hidden />}
                    tone="quiet" onClick={() => removePoint(index)} />
                )}
              </div>
              <div className="grid grid-cols-2 gap-x-4 gap-y-1">
                <NumberInput label={t('dialog.camera_alignment.camera_x')} value={point.camera_x} onChange={(value) => updatePoint(index, { camera_x: value })} onKeyDown={(event) => handleInputKeyDown(event, index)} step={0.1} />
                <NumberInput label={t('dialog.camera_alignment.camera_y')} value={point.camera_y} onChange={(value) => updatePoint(index, { camera_y: value })} onKeyDown={(event) => handleInputKeyDown(event, index)} step={0.1} />
                <NumberInput label={labelWithUnit(t('dialog.camera_alignment.workspace_x'), lengthUnitLabel(displayUnit))} value={roundDisplayLength(mmToDisplay(point.workspace_x_mm, displayUnit), displayUnit)} onChange={(value) => updatePoint(index, { workspace_x_mm: displayToMm(value, displayUnit) })} onKeyDown={(event) => handleInputKeyDown(event, index)} step={lengthStep(displayUnit, 0.1, 0.005)} />
                <NumberInput label={labelWithUnit(t('dialog.camera_alignment.workspace_y'), lengthUnitLabel(displayUnit))} value={roundDisplayLength(mmToDisplay(point.workspace_y_mm, displayUnit), displayUnit)} onChange={(value) => updatePoint(index, { workspace_y_mm: displayToMm(value, displayUnit) })} onKeyDown={(event) => handleInputKeyDown(event, index)} step={lengthStep(displayUnit, 0.1, 0.005)} />
              </div>
            </div>
          ))}
        </div>

        <div data-camera-actions tabIndex={-1} role="group" aria-label={t('panels.machine.camera.advanced_actions')}
          className="flex flex-wrap items-center justify-center gap-1.5">
          <ToolButton label={t('dialog.camera_alignment.add_point')} icon={<Plus size={16} aria-hidden />}
            onClick={addPoint} />
          <Button tone="primary" disabled={!canSolve} onClick={() => void handleSolve()}>
            {t('dialog.camera_alignment.solve')}
          </Button>
          <ToolButton label={t('dialog.camera_alignment.save_alignment')} icon={<Save size={16} aria-hidden />}
            disabled={!solvedAlignment} onClick={() => void handleSave()} />
          <CameraResetButton type="alignment" label={t('dialog.camera_alignment.reset_saved')} onReset={handleReset} />
        </div>

        {solvedAlignment && (manualAlignment ? (
          <div className="space-y-0.5 rounded-bb-panel bg-bb-panel p-3 text-bb-text-muted shadow-bb-panel">
            <div className="mb-1 font-medium">
              {t('panels.machine.camera.alignment_status', { alignment: t('panels.machine.camera.alignment.manual') })}
            </div>
            {alignmentDetails}
          </div>
        ) : (
          <DialogNotice tone={qualityTone} role="none">
            <div className="mb-1 font-medium">
              {t(solvedAlignment.quality_score >= 0.9
                ? 'dialog.camera_alignment.quality_good'
                : solvedAlignment.quality_score >= 0.7
                  ? 'dialog.camera_alignment.quality_review'
                  : 'dialog.camera_alignment.quality_retry')}
            </div>
            <div>{t('dialog.camera_alignment.quality', { value: (solvedAlignment.quality_score * 100).toFixed(1) })}</div>
            <div>{t('dialog.camera_alignment.rmse', { value: solvedAlignment.rmse_mm.toFixed(3) })}</div>
            {alignmentDetails}
          </DialogNotice>
        ))}
        </>}
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}

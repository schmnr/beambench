import { draftControls } from '../../commands/dialogControl';
import { useMemo, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import {
  Crosshair,
  LocateFixed,
  Lock,
  Pentagon,
  Plus,
  RotateCcw,
  Square,
  Trash2,
  TriangleAlert,
} from '../../icons';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import {
  pinPointService,
  type PinPointCoord,
  type PinPointMode,
} from '../../services/pinPointService';
import { useAppStore } from '../../stores/appStore';
import { useMachineStore } from '../../stores/machineStore';
import { useProjectStore } from '../../stores/projectStore';
import type { Point2D } from '../../types/project';
import { useActiveMachineIsGalvo } from '../../utils/galvoUi';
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
import {
  DIALOG_TONE,
  DialogButton,
  DialogFooter,
  DialogSection,
} from '../shared/DialogPrimitives';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { IconButton } from '../shared/IconButton';
import { NumberInput } from '../shared/NumberInput';

interface PinPointPositioningDialogProps {
  onClose: () => void;
}

const MIN_RECT_EXTENT_MM = 1.0;
const MIN_POLYGON_VERTICES = 3;
const MAX_POLYGON_VERTICES = 24;
const MIN_POLYGON_AREA_MM2 = 1.0;

function computePolygonAreaMm2(points: PinPointCoord[]): number {
  if (points.length < 3) return 0;
  let sum = 0;
  for (let i = 0; i < points.length; i += 1) {
    const a = points[i];
    const b = points[(i + 1) % points.length];
    sum += a.x_mm * b.y_mm - b.x_mm * a.y_mm;
  }
  return 0.5 * Math.abs(sum);
}

export function PinPointPositioningDialog(props: PinPointPositioningDialogProps) {
  const profileId = useMachineStore((s) => s.activeProfileId);
  const project = useProjectStore((s) => s.project);
  const bed = project?.workspace;
  const key = JSON.stringify([
    project?.metadata.project_id, profileId, bed?.bed_width_mm, bed?.bed_height_mm, bed?.origin,
  ]);
  // Discard both captured points and pending captures in the old coordinate frame.
  return <PinPointEditor key={key} {...props} />;
}

function PinPointEditor({ onClose }: PinPointPositioningDialogProps) {
  const { t } = useTranslation();
  const project = useProjectStore((s) => s.project);
  const loadProject = useProjectStore((s) => s.loadProject);
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const liveReported = useMachineStore((s) => reportedPosition(s, 'work_position') !== null);
  const sessionState = useMachineStore((s) => s.sessionState);
  const capabilities = useMachineStore((s) => s.capabilities);
  const galvo = useActiveMachineIsGalvo();

  const [mode, setMode] = useState<PinPointMode>('rectangle');
  const [points, setPoints] = useState<PinPointCoord[]>([]);
  const [manualDraft, setManualDraft] = useState<{ x: number; y: number }>({ x: 0, y: 0 });
  const [lockObject, setLockObject] = useState(true);
  const [busy, setBusy] = useState(false);
  const [localError, setLocalError] = useState<string | null>(null);

  const workspace = project?.workspace ?? null;
  const bedWidthMm = workspace?.bed_width_mm ?? 400;
  const bedHeightMm = workspace?.bed_height_mm ?? 400;
  const unit = lengthUnitLabel(displayUnit);

  const maxPoints = mode === 'rectangle' ? 2 : MAX_POLYGON_VERTICES;
  const atPointLimit = points.length >= maxPoints;

  const canCaptureLive = Boolean(project)
    && !busy
    && !atPointLimit
    && (liveReported || (sessionState === 'ready' && Boolean(capabilities?.reports_absolute_position)));

  const toDisplay = useMemo(() => {
    return (canvasPt: Point2D) => {
      const pt = workspace ? canvasToDisplayPoint(canvasPt, workspace, galvo) : canvasPt;
      return {
        x: roundDisplayLength(mmToDisplay(pt.x, displayUnit), displayUnit),
        y: roundDisplayLength(mmToDisplay(pt.y, displayUnit), displayUnit),
      };
    };
  }, [displayUnit, galvo, workspace]);

  const toCanvas = (displayPt: { x: number; y: number }): Point2D => {
    const mmPt = {
      x: displayToMm(displayPt.x, displayUnit),
      y: displayToMm(displayPt.y, displayUnit),
    };
    return workspace ? displayToCanvasPoint(mmPt, workspace, galvo) : mmPt;
  };

  const geometrySummary = useMemo(() => {
    if (points.length === 0) {
      return {
        minX: 0,
        minY: 0,
        maxX: 0,
        maxY: 0,
        widthMm: 0,
        heightMm: 0,
        areaMm2: 0,
        valid: false,
        hint: mode === 'rectangle'
          ? t('dialog.pin_point.hint_rect_need_points')
          : t('dialog.pin_point.hint_poly_need_points'),
      };
    }

    let minX = Infinity;
    let maxX = -Infinity;
    let minY = Infinity;
    let maxY = -Infinity;
    for (const pt of points) {
      minX = Math.min(minX, pt.x_mm);
      maxX = Math.max(maxX, pt.x_mm);
      minY = Math.min(minY, pt.y_mm);
      maxY = Math.max(maxY, pt.y_mm);
    }
    const widthMm = maxX - minX;
    const heightMm = maxY - minY;

    if (mode === 'rectangle') {
      if (points.length < 2) {
        return {
          minX,
          minY,
          maxX,
          maxY,
          widthMm,
          heightMm,
          areaMm2: 0,
          valid: false,
          hint: t('dialog.pin_point.hint_rect_one_more'),
        };
      }
      if (points.length > 2) {
        return {
          minX,
          minY,
          maxX,
          maxY,
          widthMm,
          heightMm,
          areaMm2: 0,
          valid: false,
          hint: t('dialog.pin_point.hint_rect_too_many'),
        };
      }
      if (widthMm < MIN_RECT_EXTENT_MM || heightMm < MIN_RECT_EXTENT_MM) {
        return {
          minX,
          minY,
          maxX,
          maxY,
          widthMm,
          heightMm,
          areaMm2: 0,
          valid: false,
          hint: t('dialog.pin_point.hint_rect_degenerate'),
        };
      }
      return {
        minX,
        minY,
        maxX,
        maxY,
        widthMm,
        heightMm,
        areaMm2: widthMm * heightMm,
        valid: true,
        hint: null,
      };
    }

    if (points.length < MIN_POLYGON_VERTICES) {
      return {
        minX,
        minY,
        maxX,
        maxY,
        widthMm,
        heightMm,
        areaMm2: 0,
        valid: false,
        hint: t('dialog.pin_point.hint_poly_remaining', {
          count: MIN_POLYGON_VERTICES - points.length,
        }),
      };
    }
    const areaMm2 = computePolygonAreaMm2(points);
    if (areaMm2 < MIN_POLYGON_AREA_MM2) {
      return {
        minX,
        minY,
        maxX,
        maxY,
        widthMm,
        heightMm,
        areaMm2,
        valid: false,
        hint: t('dialog.pin_point.hint_poly_degenerate'),
      };
    }
    return {
      minX,
      minY,
      maxX,
      maxY,
      widthMm,
      heightMm,
      areaMm2,
      valid: true,
      hint: null,
    };
  }, [mode, points, t]);

  const handleCaptureLive = async () => {
    if (!canCaptureLive) return;
    setLocalError(null);
    setBusy(true);
    try {
      const captured = await pinPointService.capturePosition(null, null);
      setPoints((prev) => [...prev, captured]);
    } catch (err) {
      setLocalError(localizeBackendMessage(backendErrorMessage(err)));
    } finally {
      setBusy(false);
    }
  };

  const handleAddManual = async () => {
    if (!project || busy || atPointLimit) return;
    setLocalError(null);
    setBusy(true);
    try {
      const canvasPt = toCanvas(manualDraft);
      const validated = await pinPointService.capturePosition(canvasPt.x, canvasPt.y);
      setPoints((prev) => [...prev, validated]);
    } catch (err) {
      setLocalError(localizeBackendMessage(backendErrorMessage(err)));
    } finally {
      setBusy(false);
    }
  };

  const handleRemovePoint = (index: number) => {
    setLocalError(null);
    setPoints((prev) => prev.filter((_, idx) => idx !== index));
  };

  const handleClear = () => {
    setLocalError(null);
    setPoints([]);
  };

  const handlePlaceOutline = async () => {
    if (!project || busy || !geometrySummary.valid) return;
    setLocalError(null);
    setBusy(true);
    try {
      await pinPointService.applyBoundary(
        mode,
        points.map((pt) => [pt.x_mm, pt.y_mm]),
        null,
        lockObject,
      );
      await loadProject({ invalidatePreview: true });
      onClose();
    } catch (err) {
      setLocalError(localizeBackendMessage(backendErrorMessage(err)));
    } finally {
      setBusy(false);
    }
  };

  const bboxDisplayW = roundDisplayLength(mmToDisplay(geometrySummary.widthMm, displayUnit), displayUnit);
  const bboxDisplayH = roundDisplayLength(mmToDisplay(geometrySummary.heightMm, displayUnit), displayUnit);

  // SVG schematic layout: fit bed proportionally inside a 220x160 viewport with padding.
  const svgWidth = 220;
  const svgHeight = 160;
  const svgPad = 14;
  const availW = svgWidth - svgPad * 2;
  const availH = svgHeight - svgPad * 2;
  const scale = Math.min(availW / Math.max(bedWidthMm, 1), availH / Math.max(bedHeightMm, 1));
  const bedDrawW = bedWidthMm * scale;
  const bedDrawH = bedHeightMm * scale;
  const bedOffX = (svgWidth - bedDrawW) / 2;
  const bedOffY = (svgHeight - bedDrawH) / 2;
  const toSvgX = (xMm: number) => bedOffX + xMm * scale;
  const toSvgY = (yMm: number) => bedOffY + yMm * scale;

  const controls = {
    ...draftControls(
      { mode, ...manualDraft, unit, points, lockObject, busy, localError },
      busy ? {} : {
        mode: value => { setLocalError(null); setMode(value); },
        x: x => setManualDraft({ ...manualDraft, x }),
        y: y => setManualDraft({ ...manualDraft, y }),
        lockObject: setLockObject,
      },
      project && geometrySummary.valid && !busy ? handlePlaceOutline : undefined,
      { mode: ['rectangle', 'polygon'] },
    ),
    actions: busy ? {} : {
      capture: canCaptureLive ? handleCaptureLive : undefined,
      add: project && !atPointLimit ? handleAddManual : undefined,
      clear: points.length ? handleClear : undefined,
      ...Object.fromEntries(points.map((_, i) => ['remove_' + i, () => handleRemovePoint(i)])),
    },
  };
  return createPortal(
    <MovableResizableDialogFrame
      agentControls={controls}
      title={t('dialog.pin_point.title')}
      titleId="pin-point-dialog-title"
      testId="pin-point-dialog"
      initialWidth={620}
      initialHeight={580}
      minWidth={520}
      minHeight={480}
      onRequestClose={onClose}
      closeOnBackdropClick
      footer={(
        <DialogFooter
          leading={(
            <DialogButton
              data-testid="pin-point-clear-button"
              tone={DIALOG_TONE.secondary}
              icon={<RotateCcw size={13} aria-hidden />}
              disabled={points.length === 0 || busy}
              onClick={handleClear}
            >
              {t('dialog.pin_point.clear_points')}
            </DialogButton>
          )}
        >
          <DialogButton
            data-testid="pin-point-cancel-button"
            tone={DIALOG_TONE.secondary}
            disabled={busy}
            onClick={onClose}
          >
            {t('common.cancel')}
          </DialogButton>
          <DialogButton
            data-testid="pin-point-place-button"
            tone={DIALOG_TONE.primary}
            disabled={!project || !geometrySummary.valid || busy}
            onClick={() => void handlePlaceOutline()}
          >
            {t('dialog.pin_point.place_outline')}
          </DialogButton>
        </DialogFooter>
      )}
    >
      <div className="min-h-0 flex-1 overflow-y-auto bg-bb-bg/20 p-4 space-y-3">
        {localError && (
          <div
            role="alert"
            data-testid="pin-point-error"
            className="flex items-start gap-2 rounded-bb-card border border-bb-error/40 bg-bb-error/10 p-2.5 text-hint text-bb-error-fg"
          >
            <TriangleAlert size={14} className="mt-0.5 shrink-0" aria-hidden />
            <span>{localError}</span>
          </div>
        )}

        <DialogSection
          icon={<Crosshair size={14} />}
          title={t('dialog.pin_point.mode_heading')}
          description={t('dialog.pin_point.description')}
        >
          <div className="space-y-2">
            <div className="grid grid-cols-2 gap-2">
              <Button
                data-testid="pin-point-mode-rectangle"
                tone={mode === 'rectangle' ? 'primary' : 'default'}
                fill
                icon={<Square size={13} aria-hidden />}
                onClick={() => {
                  setLocalError(null);
                  setMode('rectangle');
                }}
              >
                {t('dialog.pin_point.mode_rectangle')}
              </Button>
              <Button
                data-testid="pin-point-mode-polygon"
                tone={mode === 'polygon' ? 'primary' : 'default'}
                fill
                icon={<Pentagon size={13} aria-hidden />}
                onClick={() => {
                  setLocalError(null);
                  setMode('polygon');
                }}
              >
                {t('dialog.pin_point.mode_polygon')}
              </Button>
            </div>
            <p className="m-0 text-hint text-bb-text-muted">
              {mode === 'rectangle'
                ? t('dialog.pin_point.mode_rectangle_desc')
                : t('dialog.pin_point.mode_polygon_desc')}
            </p>
          </div>
        </DialogSection>

        <DialogSection
          icon={<LocateFixed size={14} />}
          title={t('dialog.pin_point.capture_heading')}
        >
          <div className="space-y-3">
            <div className="flex flex-wrap items-center gap-2">
              <Button
                data-testid="pin-point-capture-live"
                tone="default"
                disabled={!canCaptureLive}
                icon={<LocateFixed size={13} aria-hidden />}
                onClick={() => void handleCaptureLive()}
              >
                {t('dialog.pin_point.capture_current_position')}
              </Button>
              <span className="text-hint text-bb-text-muted">
                {t('dialog.pin_point.live_capture_hint')}
              </span>
            </div>

            <div className="grid grid-cols-[1fr_1fr_auto] items-end gap-2">
              <NumberInput
                label={labelWithUnit(t('dialog.pin_point.coord_x'), unit)}
                value={manualDraft.x}
                step={lengthStep(displayUnit, 1, 0.05)}
                onChange={(value) => setManualDraft((prev) => ({ ...prev, x: value }))}
              />
              <NumberInput
                label={labelWithUnit(t('dialog.pin_point.coord_y'), unit)}
                value={manualDraft.y}
                step={lengthStep(displayUnit, 1, 0.05)}
                onChange={(value) => setManualDraft((prev) => ({ ...prev, y: value }))}
              />
              <Button
                data-testid="pin-point-add-manual"
                tone="default"
                disabled={!project || busy || atPointLimit}
                icon={<Plus size={13} aria-hidden />}
                onClick={() => void handleAddManual()}
              >
                {t('dialog.pin_point.add_point')}
              </Button>
            </div>
          </div>
        </DialogSection>

        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <DialogSection
            title={t('dialog.pin_point.points_heading', {
              count: points.length,
              max: maxPoints,
            })}
          >
            {points.length === 0 ? (
              <p
                data-testid="pin-point-empty-list"
                className="m-0 py-4 text-center text-hint text-bb-text-muted"
              >
                {t('dialog.pin_point.no_points_yet')}
              </p>
            ) : (
              <ul
                data-testid="pin-point-points-list"
                className="m-0 list-none space-y-1 p-0 max-h-40 overflow-y-auto"
              >
                {points.map((pt, idx) => {
                  const disp = toDisplay({ x: pt.x_mm, y: pt.y_mm });
                  return (
                    <li
                      key={`${idx}-${pt.x_mm}-${pt.y_mm}`}
                      data-testid={`pin-point-row-${idx}`}
                      className="flex items-center justify-between gap-2 rounded-bb-control border border-bb-border bg-bb-surface-2 px-2 py-1 text-label tabular-nums"
                    >
                      <div className="flex items-center gap-2 min-w-0">
                        <span className="font-semibold text-bb-text-muted">#{idx + 1}</span>
                        <span className="truncate text-bb-text">
                          {disp.x}, {disp.y} {unit}
                        </span>
                        <span className="rounded-bb-control px-1.5 py-0.5 text-hint bg-bb-surface text-bb-text-muted">
                          {pt.source === 'live'
                            ? t('dialog.pin_point.source_live')
                            : t('dialog.pin_point.source_manual')}
                        </span>
                      </div>
                      <IconButton
                        size="xs"
                        icon={<Trash2 size={12} aria-hidden />}
                        testId={`pin-point-remove-${idx}`}
                        label={t('dialog.pin_point.remove_point', { index: idx + 1 })}
                        onClick={() => handleRemovePoint(idx)}
                      />
                    </li>
                  );
                })}
              </ul>
            )}
          </DialogSection>

          <DialogSection title={t('dialog.pin_point.preview_heading')}>
            <div className="space-y-2">
              <div className="flex items-center justify-center rounded-bb-card border border-bb-border bg-bb-bg/60 p-1">
                <svg
                  data-testid="pin-point-preview-svg"
                  width={svgWidth}
                  height={svgHeight}
                  viewBox={`0 0 ${svgWidth} ${svgHeight}`}
                  className="block max-w-full"
                >
                  {/* Bed frame */}
                  <rect
                    x={bedOffX}
                    y={bedOffY}
                    width={bedDrawW}
                    height={bedDrawH}
                    fill="none"
                    stroke="currentColor"
                    strokeOpacity={0.35}
                    strokeWidth={1.25}
                  />

                  {/* Rectangle preview */}
                  {mode === 'rectangle' && points.length === 2 && (
                    <rect
                      data-testid="pin-point-preview-rect"
                      x={toSvgX(geometrySummary.minX)}
                      y={toSvgY(geometrySummary.minY)}
                      width={Math.max(geometrySummary.widthMm * scale, 0.5)}
                      height={Math.max(geometrySummary.heightMm * scale, 0.5)}
                      fill="#00D4FF"
                      fillOpacity={0.14}
                      stroke="#00D4FF"
                      strokeWidth={1.5}
                      strokeDasharray="4 2"
                    />
                  )}

                  {/* Polygon preview */}
                  {mode === 'polygon' && points.length >= 3 && (
                    <polygon
                      data-testid="pin-point-preview-polygon"
                      points={points
                        .map((pt) => `${toSvgX(pt.x_mm).toFixed(2)},${toSvgY(pt.y_mm).toFixed(2)}`)
                        .join(' ')}
                      fill="#00D4FF"
                      fillOpacity={0.14}
                      stroke="#00D4FF"
                      strokeWidth={1.5}
                      strokeDasharray="4 2"
                    />
                  )}

                  {/* Open segment preview while collecting first 2 polygon vertices */}
                  {mode === 'polygon' && points.length === 2 && (
                    <line
                      x1={toSvgX(points[0].x_mm)}
                      y1={toSvgY(points[0].y_mm)}
                      x2={toSvgX(points[1].x_mm)}
                      y2={toSvgY(points[1].y_mm)}
                      stroke="#00D4FF"
                      strokeWidth={1.5}
                      strokeDasharray="3 2"
                    />
                  )}

                  {/* Captured vertex markers */}
                  {points.map((pt, idx) => (
                    <g key={`marker-${idx}-${pt.x_mm}-${pt.y_mm}`}>
                      <circle
                        cx={toSvgX(pt.x_mm)}
                        cy={toSvgY(pt.y_mm)}
                        r={3}
                        fill="#00D4FF"
                        stroke="#0B1220"
                        strokeWidth={1}
                      />
                    </g>
                  ))}
                </svg>
              </div>

              <div className="flex items-center justify-between gap-2 text-hint tabular-nums">
                <span className="text-bb-text-muted">{t('dialog.pin_point.bounds_label')}</span>
                <span data-testid="pin-point-preview-bbox" className="font-semibold text-bb-text">
                  {points.length >= 2
                    ? `${bboxDisplayW} × ${bboxDisplayH} ${unit}`
                    : '—'}
                </span>
              </div>

              {geometrySummary.hint && (
                <p
                  data-testid="pin-point-geometry-hint"
                  className="m-0 text-hint text-bb-text-muted"
                >
                  {geometrySummary.hint}
                </p>
              )}
            </div>
          </DialogSection>
        </div>

        <label className="flex items-center gap-2 rounded-bb-card border border-bb-border bg-bb-surface-2 px-3 py-2 text-label text-bb-text cursor-pointer select-none">
          <input type="checkbox"
            data-testid="pin-point-lock-checkbox"
            checked={lockObject}
            onChange={(e) => setLockObject(e.target.checked)}
          />
          <Lock size={13} className="text-bb-text-muted" aria-hidden />
          <span>{t('dialog.pin_point.lock_boundary')}</span>
        </label>
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}

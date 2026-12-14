import { useState, useEffect, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { useProjectStore } from '../../stores/projectStore';
import { bumpSettingsMutationSeq, useAppStore } from '../../stores/appStore';
import { appService } from '../../services/appService';
import { Focus, Link2, Lock, RotateCw, Search, Unlink2, Unlock } from '../../icons';
import { NumberStepper } from '../shared/NumberStepper';
import { IconButton } from '../shared/IconButton';
import { Button } from '../shared/Button';
import { Tooltip } from '../shared/Tooltip';
import { SegmentedControl } from '../shared/SegmentedControl';
import { NinePointPicker } from '../shared/NinePointPicker';
import { APP_COMMANDS } from '../../commands/appCommandIds';
import type { AnchorPoint, TransformLocks } from '../../types/project';
import { useNotificationStore } from '../../stores/notificationStore';
import {
  isTransformLocked,
  effectiveTransformLocks,
  DEFAULT_TRANSFORM_LOCKS,
  notifyTransformLocked,
  notifyObjectLocked,
} from '../../utils/transformLocks';
import { canvasToDisplayPoint, displayToCanvasPoint } from '../../utils/workspaceCoordinates';
import { useActiveMachineIsGalvo } from '../../utils/galvoUi';
import { mmToDisplay, displayToMm, roundDisplayLength } from '../../utils/lengthUnits';
import {
  anchorPoints,
  getAnchorOffset,
  textAnchorPoint,
  anchorLabelKeys,
  useBufferedNumericField,
} from '../shared/transformFields';
import { computeVisualBoundsWorld, getCombinedBounds } from '../../canvas/alignment';
import { getCanvasViewportSize } from '../../canvas/canvasViewportRegistry';
import { zoomToFitBounds } from '../../canvas/ViewportTransform';
import { useUiStore } from '../../stores/uiStore';
import { usePanelHost } from '../../panels';

const DISPLAY_UNIT_MM = 'mm' as const;
const DISPLAY_UNIT_INCHES = 'inches' as const;
type DisplayUnit = typeof DISPLAY_UNIT_MM | typeof DISPLAY_UNIT_INCHES;
const UNIT_LABEL_INCHES = 'in';
const TOAST_ERROR = 'error' as const;
const MOVE_LOCK_KEY: keyof TransformLocks = 'move_enabled';
const SIZE_LOCK_KEY: keyof TransformLocks = 'size_enabled';
const ROTATE_LOCK_KEY: keyof TransformLocks = 'rotate_enabled';
const SHEAR_LOCK_KEY: keyof TransformLocks = 'shear_enabled';
const fieldClass =
  'w-full min-w-0 bg-transparent px-0 text-right text-label tabular-nums text-bb-text focus:outline-none';
/** Mockup `.tf`: `1fr 22px 1fr`, the middle column widened to hold two 24 px locks (scale row). */
const ROW_CLASS = 'grid grid-cols-[minmax(0,1fr)_48px_minmax(0,1fr)] items-center gap-[5px]';
const LOCK_ICON_SIZE = 14;
const HEADER_ICON_SIZE = 16;

/** Mockup `.field`: the axis letter, the right-aligned value and the unit in one box. */
function FieldBox({
  label,
  suffix,
  children,
}: {
  label: React.ReactNode;
  suffix?: string;
  children: React.ReactNode;
}) {
  return (
    <label className="flex h-bb-control min-w-0 items-center gap-1 rounded-bb-control border border-bb-control-border bg-bb-input pl-2 pr-1.5 transition-colors hover:border-bb-text-muted focus-within:border-bb-accent">
      <span className="flex min-w-[0.875rem] shrink-0 items-center text-hint font-semibold text-bb-text-soft">{label}</span>
      {children}
      {suffix && <span className="shrink-0 pl-0.5 text-hint text-bb-text-muted">{suffix}</span>}
    </label>
  );
}

/** A per-object lock between two fields: a named toggle, its name never changes. */
function LockButton({
  label,
  locked,
  onClick,
  disabled = false,
  lockedIcon,
  unlockedIcon,
}: {
  label: string;
  locked: boolean;
  onClick: () => void;
  disabled?: boolean;
  lockedIcon?: React.ReactNode;
  unlockedIcon?: React.ReactNode;
}) {
  return (
    <IconButton
      size="header"
      label={label}
      pressed={locked}
      disabled={disabled}
      onClick={onClick}
      icon={locked
        ? (lockedIcon ?? <Lock size={LOCK_ICON_SIZE} />)
        : (unlockedIcon ?? <Unlock size={LOCK_ICON_SIZE} />)}
    />
  );
}

/**
 * Arrow keys on the reference point and the unit switch move within them; the
 * window-level handler would otherwise also nudge the selection on the canvas.
 */
function keepArrowKeysHere(event: React.KeyboardEvent) {
  if (event.key.startsWith('Arrow')) event.stopPropagation();
}

/**
 * Sectioned Transform block for the Properties panel: X/Y position, W/H size
 * with aspect lock, scale %, rotation, anchor grid, and unit toggle.
 *
 * The math and guard behavior mirrors PropertiesToolbar's numeric section;
 * that toolbar is scheduled for retirement, at which point this becomes the
 * only copy.
 */
export function TransformSection() {
  const { orientation } = usePanelHost();
  const { t } = useTranslation();
  const project = useProjectStore((s) => s.project);
  // A galvo counts X and Y from the middle of its field, like its rulers.
  const centered = useActiveMachineIsGalvo();
  const selectedObjectIds = useProjectStore((s) => s.selectedObjectIds);
  const updateObject = useProjectStore((s) => s.updateObject);
  const updateObjectBoundsBatch = useProjectStore((s) => s.updateObjectBoundsBatch);
  const rotateObjects = useProjectStore((s) => s.rotateObjects);
  const nudgeObjects = useProjectStore((s) => s.nudgeObjects);
  const moveObjectsTo = useProjectStore((s) => s.moveObjectsTo);
  const updateObjectTransformState = useProjectStore((s) => s.updateObjectTransformState);
  const zoomToFit = useUiStore((s) => s.zoomToFit);

  const settings = useAppStore((s) => s.settings);
  const displayUnit = (settings?.display_unit === DISPLAY_UNIT_INCHES
    ? DISPLAY_UNIT_INCHES
    : DISPLAY_UNIT_MM) as DisplayUnit;
  const unitLabel = displayUnit === DISPLAY_UNIT_MM ? DISPLAY_UNIT_MM : UNIT_LABEL_INCHES;
  const posStep = displayUnit === DISPLAY_UNIT_INCHES ? 0.005 : 0.1;
  const sizeMin = displayUnit === DISPLAY_UNIT_INCHES ? 0.001 : 0.01;

  const persistedAnchor = settings?.transform_anchor ?? 'top_left';
  const updateSettings = useAppStore((s) => s.updateSettings);
  // Show the clicked reference point straight away. Waiting for the settings
  // write to round-trip left the highlight and the derived X/Y/W/H readouts
  // lagging behind every click.
  const pendingAnchor = useUiStore((s) => s.pendingTransformAnchor);
  const setPendingAnchor = useUiStore((s) => s.setPendingTransformAnchor);
  const anchor = pendingAnchor ?? persistedAnchor;
  useEffect(() => {
    if (pendingAnchor !== null && persistedAnchor === pendingAnchor) {
      setPendingAnchor(null);
    }
  }, [pendingAnchor, persistedAnchor, setPendingAnchor]);
  const setAnchor = (nextAnchor: AnchorPoint) => {
    if (nextAnchor === anchor) return;
    setPendingAnchor(nextAnchor);
    void updateSettings({ transform_anchor: nextAnchor }).catch((error: unknown) => {
      // Fall back to whatever is actually stored, so the highlight never
      // claims a reference point that was not saved.
      setPendingAnchor(null);
      useNotificationStore.getState().push(
        error instanceof Error ? error.message : String(error),
        TOAST_ERROR,
      );
    });
  };
  const [scaleXPercent, setScaleXPercent] = useState(100);
  const [scaleYPercent, setScaleYPercent] = useState(100);

  const hasSelection = selectedObjectIds.length > 0;
  const multiSel = selectedObjectIds.length > 1;
  const selectedObjects = hasSelection
    ? project?.objects.filter((o) => selectedObjectIds.includes(o.id)) ?? []
    : [];
  const obj = selectedObjects.length > 0 ? selectedObjects[0] : undefined;

  const selBounds = (() => {
    if (selectedObjects.length === 0) return undefined;
    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
    for (const o of selectedObjects) {
      minX = Math.min(minX, o.bounds.min.x);
      minY = Math.min(minY, o.bounds.min.y);
      maxX = Math.max(maxX, o.bounds.max.x);
      maxY = Math.max(maxY, o.bounds.max.y);
    }
    return { min: { x: minX, y: minY }, max: { x: maxX, y: maxY } };
  })();

  const b = selBounds;
  const w = b ? b.max.x - b.min.x : 0;
  const h = b ? b.max.y - b.min.y : 0;
  const visualBounds = selectedObjects.length > 0
    ? getCombinedBounds(selectedObjects.map((object) => computeVisualBoundsWorld(object, project?.objects)))
    : undefined;
  const visualW = visualBounds ? visualBounds.max.x - visualBounds.min.x : 0;
  const visualH = visualBounds ? visualBounds.max.y - visualBounds.min.y : 0;
  const { ax, ay } = getAnchorOffset(anchor, w, h);
  const txtAnchor = !multiSel && obj ? textAnchorPoint(obj) : undefined;
  const canvasAnchorPoint = txtAnchor ?? (b ? { x: b.min.x + ax, y: b.min.y + ay } : { x: 0, y: 0 });
  const displayPoint = project ? canvasToDisplayPoint(canvasAnchorPoint, project.workspace, centered) : canvasAnchorPoint;
  const displayX = displayPoint.x;
  const displayY = displayPoint.y;
  const rotationDeg = !multiSel && obj
    ? Math.round(Math.atan2(obj.transform.b, obj.transform.a) * (180 / Math.PI) * 10) / 10
    : 0;

  const locks = effectiveTransformLocks(selectedObjects);
  const lockAspect = selectedObjects.length > 0
    && selectedObjects.every((object) => object.lock_aspect_ratio);
  const selectionKey = selectedObjectIds.join(',');
  const textGeometryKey = selectedObjects.map((object) => {
    if (object.data.type !== 'text') return object.id;
    const data = object.data;
    return [
      object.id,
      data.content,
      data.font_family,
      data.font_size_mm,
      data.bold,
      data.italic,
      data.upper_case,
      data.h_spacing,
      data.v_spacing,
      data.layout_mode,
      data.on_path,
      data.path_offset,
      data.distort,
      data.rtl,
      data.bend_radius,
      data.transform_style,
      data.transform_curve,
      data.circle_placement,
      data.max_width,
      data.squeeze,
      data.welded,
      data.guide_path_id,
    ].join(':');
  }).join('|');
  const scaleBaselineKey = `${selectionKey}|${textGeometryKey}`;
  const scaleBaselineRef = useRef({ selectionKey: scaleBaselineKey, width: w, height: h });
  if (scaleBaselineRef.current.selectionKey !== scaleBaselineKey) {
    scaleBaselineRef.current = { selectionKey: scaleBaselineKey, width: w, height: h };
  }

  useEffect(() => {
    const baseline = scaleBaselineRef.current;
    if (baseline.selectionKey !== scaleBaselineKey) return;
    setScaleXPercent(baseline.width > 0 ? Math.round((w / baseline.width) * 1000) / 10 : 100);
    setScaleYPercent(baseline.height > 0 ? Math.round((h / baseline.height) * 1000) / 10 : 100);
  }, [scaleBaselineKey, w, h]);

  const col = anchorPoints.indexOf(anchor) % 3;
  const row = Math.floor(anchorPoints.indexOf(anchor) / 3);

  const guardLocked = (): boolean => {
    if (selectedObjects.some((o) => o.locked)) { notifyObjectLocked(); return true; }
    return false;
  };

  const toggleTransformLock = (key: keyof TransformLocks) => {
    void updateObjectTransformState(selectedObjectIds, {
      transformLockKey: key,
      transformEnabled: !locks[key],
    });
  };

  const allLocksLocked = selectedObjects.length > 0 && selectedObjects.every((object) => {
    const objectLocks = object.transform_locks ?? DEFAULT_TRANSFORM_LOCKS;
    return Object.values(objectLocks).every((enabled) => enabled === false)
      && object.lock_aspect_ratio;
  });
  const allTransformsLockLabel = allLocksLocked
    ? t('toolbars.transform_toggles.unlock_all')
    : t('toolbars.transform_toggles.lock_all');
  const toggleAllTransformLocks = () => {
    const shouldLock = !allLocksLocked;
    const enabled = !shouldLock;
    void updateObjectTransformState(selectedObjectIds, {
      transformLocks: {
        move_enabled: enabled,
        size_enabled: enabled,
        rotate_enabled: enabled,
        shear_enabled: enabled,
      },
      lockAspectRatio: shouldLock,
    });
  };

  const toggleLockAspect = () => {
    void updateObjectTransformState(selectedObjectIds, { lockAspectRatio: !lockAspect });
  };

  const visualSizeAfterRawScale = (scaleX: number, scaleY: number) => {
    if (!b || selectedObjects.length === 0) return { width: visualW, height: visualH };
    const anchorX = b.min.x + (col / 2) * w;
    const anchorY = b.min.y + (row / 2) * h;
    const scaledObjects = selectedObjects.map((object) => ({
      ...object,
      bounds: {
        min: {
          x: anchorX + (object.bounds.min.x - anchorX) * scaleX,
          y: anchorY + (object.bounds.min.y - anchorY) * scaleY,
        },
        max: {
          x: anchorX + (object.bounds.max.x - anchorX) * scaleX,
          y: anchorY + (object.bounds.max.y - anchorY) * scaleY,
        },
      },
    }));
    const scaledBounds = getCombinedBounds(
      scaledObjects.map((object) => computeVisualBoundsWorld(object, scaledObjects)),
    );
    return {
      width: scaledBounds.max.x - scaledBounds.min.x,
      height: scaledBounds.max.y - scaledBounds.min.y,
    };
  };

  const rawScaleForVisualSize = (axis: 'width' | 'height', target: number) => {
    const currentVisualSize = axis === 'width' ? visualW : visualH;
    const currentRawSize = axis === 'width' ? w : h;
    if (currentVisualSize <= 0 || currentRawSize <= 0) return 1;
    if (lockAspect) return Math.max(target / currentVisualSize, 0.0001);
    const hasIdentityLinearTransforms = selectedObjects.every((object) =>
      object.transform.a === 1
      && object.transform.b === 0
      && object.transform.c === 0
      && object.transform.d === 1,
    );
    if (hasIdentityLinearTransforms) return Math.max(target / currentRawSize, 0.0001);

    const probeScale = 1.01;
    const probeSize = axis === 'width'
      ? visualSizeAfterRawScale(probeScale, 1).width
      : visualSizeAfterRawScale(1, probeScale).height;
    const response = (probeSize - currentVisualSize) / (probeScale - 1);
    if (Math.abs(response) < 1e-9) return Math.max(target / currentVisualSize, 0.0001);
    return Math.max(1 + (target - currentVisualSize) / response, 0.0001);
  };

  const handleXChange = (newDisplayX: number) => {
    if (!b) return;
    if (guardLocked()) return;
    if (isTransformLocked(locks, 'position')) { notifyTransformLocked('position'); return; }
    const newX = displayToMm(newDisplayX, displayUnit);
    const nextCanvasPoint = project
      ? displayToCanvasPoint({ x: newX, y: displayY }, project.workspace, centered)
      : { x: newX, y: displayY };
    const dx = nextCanvasPoint.x - canvasAnchorPoint.x;
    if (multiSel || obj?.data.type === 'group') {
      void nudgeObjects(selectedObjectIds, dx, 0);
    } else if (obj) {
      void updateObject(obj.id, {
        bounds: { min: { x: b.min.x + dx, y: b.min.y }, max: { x: b.max.x + dx, y: b.max.y } },
      });
    }
  };

  const handleYChange = (newDisplayY: number) => {
    if (!b) return;
    if (guardLocked()) return;
    if (isTransformLocked(locks, 'position')) { notifyTransformLocked('position'); return; }
    const newY = displayToMm(newDisplayY, displayUnit);
    const nextCanvasPoint = project
      ? displayToCanvasPoint({ x: displayX, y: newY }, project.workspace, centered)
      : { x: displayX, y: newY };
    const dy = nextCanvasPoint.y - canvasAnchorPoint.y;
    if (multiSel || obj?.data.type === 'group') {
      void nudgeObjects(selectedObjectIds, 0, dy);
    } else if (obj) {
      void updateObject(obj.id, {
        bounds: { min: { x: b.min.x, y: b.min.y + dy }, max: { x: b.max.x, y: b.max.y + dy } },
      });
    }
  };

  const scaleSelection = (sx: number, sy: number) => {
    if (!b || selectedObjects.length === 0) return;
    const anchorX = b.min.x + (col / 2) * w;
    const anchorY = b.min.y + (row / 2) * h;
    const entries = selectedObjects.map((o) => {
      const ob = o.bounds;
      const oMinX = anchorX + (ob.min.x - anchorX) * sx;
      const oMaxX = anchorX + (ob.max.x - anchorX) * sx;
      const oMinY = anchorY + (ob.min.y - anchorY) * sy;
      const oMaxY = anchorY + (ob.max.y - anchorY) * sy;
      return {
        id: o.id,
        bounds: { min: { x: oMinX, y: oMinY }, max: { x: oMaxX, y: oMaxY } },
      };
    });
    void updateObjectBoundsBatch(entries);
  };

  const handleWChange = (newDisplayW: number) => {
    const targetVisualW = displayToMm(newDisplayW, displayUnit);
    if (!b || targetVisualW <= 0) return;
    if (guardLocked()) return;
    if (isTransformLocked(locks, 'scale')) { notifyTransformLocked('scale'); return; }
    const scale = rawScaleForVisualSize('width', targetVisualW);
    const newW = w * scale;
    const newH = lockAspect ? h * scale : h;
    if (multiSel) {
      scaleSelection(newW / w, lockAspect ? newH / h : 1);
    } else if (obj) {
      const anchorX = b.min.x + (col / 2) * w;
      const anchorY = b.min.y + (lockAspect ? (row / 2) * h : ay);
      const newMinX = anchorX - (col / 2) * newW;
      const newMinY = lockAspect ? anchorY - (row / 2) * newH : b.min.y;
      void updateObject(obj.id, {
        bounds: { min: { x: newMinX, y: newMinY }, max: { x: newMinX + newW, y: newMinY + newH } },
      });
    }
  };

  const handleHChange = (newDisplayH: number) => {
    const targetVisualH = displayToMm(newDisplayH, displayUnit);
    if (!b || targetVisualH <= 0) return;
    if (guardLocked()) return;
    if (isTransformLocked(locks, 'scale')) { notifyTransformLocked('scale'); return; }
    const scale = rawScaleForVisualSize('height', targetVisualH);
    const newH = h * scale;
    const newW = lockAspect ? w * scale : w;
    if (multiSel) {
      scaleSelection(lockAspect ? newW / w : 1, newH / h);
    } else if (obj) {
      const anchorX = b.min.x + (lockAspect ? (col / 2) * w : ax);
      const anchorY = b.min.y + (row / 2) * h;
      const newMinX = lockAspect ? anchorX - (col / 2) * newW : b.min.x;
      const newMinY = anchorY - (row / 2) * newH;
      void updateObject(obj.id, {
        bounds: { min: { x: newMinX, y: newMinY }, max: { x: newMinX + newW, y: newMinY + newH } },
      });
    }
  };

  const handleScaleXChange = (pct: number) => {
    if (!b || pct <= 0) return;
    if (guardLocked()) return;
    if (isTransformLocked(locks, 'scale')) { notifyTransformLocked('scale'); return; }
    setScaleXPercent(pct);
    if (lockAspect) setScaleYPercent(pct);
    const factor = pct / scaleXPercent;
    if (multiSel) {
      scaleSelection(factor, lockAspect ? factor : 1);
    } else if (obj) {
      const newW = w * factor;
      const newH = lockAspect ? h * factor : h;
      const anchorX = b.min.x + (col / 2) * w;
      const anchorY = b.min.y + (row / 2) * h;
      const newMinX = anchorX - (col / 2) * newW;
      const newMinY = lockAspect ? anchorY - (row / 2) * newH : b.min.y;
      void updateObject(obj.id, {
        bounds: { min: { x: newMinX, y: newMinY }, max: { x: newMinX + newW, y: newMinY + newH } },
      });
    }
  };

  const handleScaleYChange = (pct: number) => {
    if (!b || pct <= 0) return;
    if (guardLocked()) return;
    if (isTransformLocked(locks, 'scale')) { notifyTransformLocked('scale'); return; }
    setScaleYPercent(pct);
    if (lockAspect) setScaleXPercent(pct);
    const factor = pct / scaleYPercent;
    if (multiSel) {
      scaleSelection(lockAspect ? factor : 1, factor);
    } else if (obj) {
      const newW = lockAspect ? w * factor : w;
      const newH = h * factor;
      const anchorX = b.min.x + (col / 2) * w;
      const anchorY = b.min.y + (row / 2) * h;
      const newMinX = lockAspect ? anchorX - (col / 2) * newW : b.min.x;
      const newMinY = anchorY - (row / 2) * newH;
      void updateObject(obj.id, {
        bounds: { min: { x: newMinX, y: newMinY }, max: { x: newMinX + newW, y: newMinY + newH } },
      });
    }
  };

  const handleRotateChange = (deg: number) => {
    if (guardLocked()) return;
    if (isTransformLocked(locks, 'rotation')) { notifyTransformLocked('rotation'); return; }
    void rotateObjects(selectedObjectIds, deg - rotationDeg);
  };

  const handleCenterOnPage = () => {
    if (!project || !b) return;
    if (guardLocked()) return;
    if (isTransformLocked(locks, 'position')) { notifyTransformLocked('position'); return; }
    const targetX = (project.workspace.bed_width_mm - w) / 2;
    const targetY = (project.workspace.bed_height_mm - h) / 2;
    void moveObjectsTo(selectedObjectIds, targetX, targetY);
  };

  const handleFitSelection = () => {
    if (!visualBounds) return;
    const viewport = getCanvasViewportSize();
    if (!viewport) return;
    const result = zoomToFitBounds(visualBounds, viewport.width, viewport.height);
    zoomToFit(result.offset, result.zoom);
  };

  const setUnit = (newUnit: DisplayUnit) => {
    if (newUnit === displayUnit) return;
    const cur = useAppStore.getState().settings;
    if (!cur) return;
    const oldUnit = cur.display_unit;
    bumpSettingsMutationSeq();
    useAppStore.setState({ settings: { ...cur, display_unit: newUnit } });
    void appService.updateSettings({ display_unit: newUnit }).catch(() => {
      bumpSettingsMutationSeq();
      useAppStore.setState({ settings: { ...useAppStore.getState().settings!, display_unit: oldUnit } });
      useNotificationStore.getState().push(t('toolbars.properties.error_save_display_unit'), TOAST_ERROR);
    });
  };

  const disabled = !hasSelection || !obj;

  const fieldResetKey = `${selectionKey}|${displayUnit}`;
  const xField = useBufferedNumericField(
    disabled ? '' : roundDisplayLength(mmToDisplay(displayX, displayUnit), displayUnit),
    handleXChange,
    fieldResetKey,
  );
  const yField = useBufferedNumericField(
    disabled ? '' : roundDisplayLength(mmToDisplay(displayY, displayUnit), displayUnit),
    handleYChange,
    fieldResetKey,
  );
  const wField = useBufferedNumericField(
    disabled ? '' : roundDisplayLength(mmToDisplay(visualW, displayUnit), displayUnit),
    handleWChange,
    fieldResetKey,
  );
  const hField = useBufferedNumericField(
    disabled ? '' : roundDisplayLength(mmToDisplay(visualH, displayUnit), displayUnit),
    handleHChange,
    fieldResetKey,
  );
  const scaleXField = useBufferedNumericField(disabled ? '' : scaleXPercent, handleScaleXChange, fieldResetKey);
  const scaleYField = useBufferedNumericField(disabled ? '' : scaleYPercent, handleScaleYChange, fieldResetKey);
  const rotationField = useBufferedNumericField(disabled ? '' : rotationDeg, handleRotateChange, fieldResetKey);

  if (!hasSelection) return null;

  const wide = orientation === 'wide';
  const anchorLabels = Object.fromEntries(
    anchorPoints.map((point) => [point, t(anchorLabelKeys[point])]),
  ) as Record<AnchorPoint, string>;
  const shearLabel = t('toolbars.transform_toggles.shear');
  const shearLocked = locks.shear_enabled === false;

  return (
    <div
      className={wide ? 'bb-bottom-transform' : 'flex flex-col gap-[5px] border-b border-bb-border pb-2.5'}
      data-testid="transform-section"
    >
      {/* Heading row: title, actions, reference point, unit switch */}
      <div
        className={`flex min-h-[22px] flex-wrap items-center gap-x-2 gap-y-1 ${wide ? '' : 'mb-0.5'}`}
        data-testid="transform-title-bar"
      >
        <span className="mr-auto text-title text-bb-text">
          {t('panels.properties.transform')}
        </span>
        <div className="flex items-center gap-px">
          <IconButton
            size="header"
            icon={<Focus size={HEADER_ICON_SIZE} />}
            label={t('toolbars.main.center_on_page')}
            commandId={APP_COMMANDS.ARRANGE_MOVE_TO_PAGE_CENTER}
            disabled={disabled || selectedObjects.some((object) => object.locked)}
            onClick={handleCenterOnPage}
          />
          <IconButton
            size="header"
            icon={<Search size={HEADER_ICON_SIZE} />}
            label={t('toolbars.main.fit_selection')}
            disabled={disabled}
            onClick={handleFitSelection}
          />
          {/* The name says the next action, so the state shows by look only (no aria-pressed). */}
          <IconButton
            size="header"
            icon={allLocksLocked ? <Lock size={HEADER_ICON_SIZE} /> : <Unlock size={HEADER_ICON_SIZE} />}
            label={allTransformsLockLabel}
            active={allLocksLocked}
            disabled={disabled}
            onClick={toggleAllTransformLocks}
          />
        </div>
        <div className="flex items-center gap-2" onKeyDown={keepArrowKeysHere}>
          <NinePointPicker
            size="compact"
            value={anchor}
            onChange={setAnchor}
            disabled={disabled}
            labels={{ group: t('toolbars.properties.reference_point'), anchors: anchorLabels }}
          />
          <SegmentedControl<DisplayUnit>
            size="sm"
            label={t('dialog.settings.display_unit')}
            value={displayUnit}
            onChange={setUnit}
            options={[
              { value: DISPLAY_UNIT_MM, label: DISPLAY_UNIT_MM },
              { value: DISPLAY_UNIT_INCHES, label: UNIT_LABEL_INCHES },
            ]}
          />
        </div>
      </div>

      {/* X / move lock / Y */}
      <div className={ROW_CLASS}>
        <FieldBox label="X" suffix={unitLabel}>
          <NumberStepper {...xField} step={posStep} disabled={disabled} className={fieldClass} containerClassName="min-w-0 flex-1" />
        </FieldBox>
        <div className="flex items-center justify-center">
          <LockButton
            label={t('toolbars.transform_toggles.move')}
            locked={locks.move_enabled === false}
            onClick={() => toggleTransformLock(MOVE_LOCK_KEY)}
          />
        </div>
        <FieldBox label="Y" suffix={unitLabel}>
          <NumberStepper {...yField} step={posStep} disabled={disabled} className={fieldClass} containerClassName="min-w-0 flex-1" />
        </FieldBox>
      </div>

      {/* W / proportional lock / H */}
      <div className={ROW_CLASS}>
        <FieldBox label="W" suffix={unitLabel}>
          <NumberStepper {...wField} step={posStep} min={sizeMin} disabled={disabled} className={fieldClass} containerClassName="min-w-0 flex-1" />
        </FieldBox>
        <div className="flex items-center justify-center">
          <LockButton
            label={t('toolbars.properties.lock_aspect_ratio')}
            locked={lockAspect}
            onClick={toggleLockAspect}
            disabled={disabled}
          />
        </div>
        <FieldBox label="H" suffix={unitLabel}>
          <NumberStepper {...hField} step={posStep} min={sizeMin} disabled={disabled} className={fieldClass} containerClassName="min-w-0 flex-1" />
        </FieldBox>
      </div>

      {/* SX / aspect link and size lock / SY */}
      <div className={ROW_CLASS}>
        <FieldBox label="SX" suffix="%">
          <NumberStepper {...scaleXField} step={1} min={1} disabled={disabled} className={fieldClass} containerClassName="min-w-0 flex-1" />
        </FieldBox>
        <div className="flex items-center justify-center">
          <LockButton
            label={`${t('toolbars.properties.lock_aspect_ratio')} (SX / SY)`}
            locked={lockAspect}
            onClick={toggleLockAspect}
            disabled={disabled}
            lockedIcon={<Link2 size={LOCK_ICON_SIZE} />}
            unlockedIcon={<Unlink2 size={LOCK_ICON_SIZE} />}
          />
          <LockButton
            label={t('toolbars.transform_toggles.size')}
            locked={locks.size_enabled === false}
            onClick={() => toggleTransformLock(SIZE_LOCK_KEY)}
          />
        </div>
        <FieldBox label="SY" suffix="%">
          <NumberStepper {...scaleYField} step={1} min={1} disabled={disabled} className={fieldClass} containerClassName="min-w-0 flex-1" />
        </FieldBox>
      </div>

      {/* Rotation / rotate lock / shear lock (canvas only) */}
      <div className={ROW_CLASS}>
        <FieldBox label={<RotateCw size={13} aria-hidden={true} />} suffix="°">
          <NumberStepper
            {...rotationField}
            aria-label={t('toolbars.properties.rotation')}
            step={1}
            disabled={disabled}
            className={fieldClass}
            containerClassName="min-w-0 flex-1"
          />
        </FieldBox>
        <div className="flex items-center justify-center">
          <LockButton
            label={t('toolbars.transform_toggles.rotate')}
            locked={locks.rotate_enabled === false}
            onClick={() => toggleTransformLock(ROTATE_LOCK_KEY)}
          />
        </div>
        <Tooltip label={shearLabel}>
          <Button
            tone={shearLocked ? 'tint' : 'quiet'}
            aria-pressed={shearLocked}
            icon={shearLocked ? <Lock size={LOCK_ICON_SIZE} /> : <Unlock size={LOCK_ICON_SIZE} />}
            className="justify-self-end"
            onClick={() => toggleTransformLock(SHEAR_LOCK_KEY)}
          >
            {shearLabel}
          </Button>
        </Tooltip>
      </div>
    </div>
  );
}

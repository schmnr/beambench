import { agentClosingOptions } from '../../commands/dialogControl';
import { draftControls, inRange } from '../../commands/dialogControl';
import { useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { projectService } from '../../services/projectService';
import { useProjectStore } from '../../stores/projectStore';
import { usePreviewStore } from '../../stores/previewStore';
import { useUndoStore } from '../../stores/undoStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { useAppStore } from '../../stores/appStore';
import { wrapBackendError } from '../../i18n/errors';
import { mmToDisplay, roundDisplayLength, lengthUnitLabel } from '../../utils/lengthUnits';
import { rangeTrackBackground } from '../shared/RangeInput';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DialogButton, DialogFooter, DIALOG_TONE } from '../shared/DialogPrimitives';

/** About the size of the old dialog; the body scrolls if it is made smaller. */
const INITIAL_WIDTH = 380;
const INITIAL_HEIGHT = 340;
const MIN_WIDTH = 340;
const MIN_HEIGHT = 260;

interface CloseSelectedPathsWithToleranceDialogProps {
  objectIds: string[];
  onClose: () => void;
}

type CloseMode = 'move_ends_together' | 'join_with_line';

// The slider operates in millimeters internally (the backend expects mm);
// only the labels are converted to the user's display unit.
const SLIDER_MIN_MM = 0.01;
const SLIDER_MAX_MM = 5;
const SLIDER_STEP_MM = 0.01;

export function CloseSelectedPathsWithToleranceDialog({
  objectIds,
  onClose,
}: CloseSelectedPathsWithToleranceDialogProps) {
  const { t } = useTranslation();
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const [distanceThreshold, setDistanceThreshold] = useState(0.5);
  const [mode, setMode] = useState<CloseMode>('move_ends_together');
  const [status, setStatus] = useState({
    openShapesFound: 0,
    shapesClosed: 0,
    remainingOpen: 0,
  });
  const [busy, setBusy] = useState(false);
  const sliderRef = useRef<HTMLInputElement>(null);

  // The frame focuses its backdrop; this dialog has always opened on its
  // first control (the threshold slider).
  useEffect(() => {
    sliderRef.current?.focus();
  }, []);

  const thresholdLabel = useMemo(() => {
    const display = mmToDisplay(distanceThreshold, displayUnit);
    const text = display.toFixed(displayUnit === 'inches' ? 4 : 2);
    return `${text} ${lengthUnitLabel(displayUnit)}`;
  }, [distanceThreshold, displayUnit]);

  useEffect(() => {
    let cancelled = false;
    const timer = window.setTimeout(() => {
      void projectService.countOpenPathsWithTolerance(objectIds, distanceThreshold, mode)
        .then((result) => {
          if (!cancelled) setStatus(result);
        })
        .catch((error) => {
          if (!cancelled) useNotificationStore.getState().push(wrapBackendError(String(error)), 'error');
        });
    }, 150);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [objectIds, distanceThreshold, mode]);

  const handleApply = async () => {
    setBusy(true);
    try {
      const result = await projectService.closeSelectedPathsWithTolerance(
        objectIds,
        distanceThreshold,
        mode,
      );
      setStatus(result);
      await useProjectStore.getState().loadProject({ invalidatePreview: true });
      usePreviewStore.getState().invalidate();
      await useUndoStore.getState().refresh();
    } catch (error) {
      useNotificationStore.getState().push(wrapBackendError(String(error)), 'error');
    } finally {
      setBusy(false);
    }
  };

  return createPortal(
    <MovableResizableDialogFrame
      agentControls={draftControls({ distanceThreshold, mode, status }, busy ? {} : { distanceThreshold: value => setDistanceThreshold(inRange(value, SLIDER_MIN_MM, SLIDER_MAX_MM)), mode: setMode }, busy ? undefined : handleApply, { mode: agentClosingOptions })}
      title={t('dialog.close_paths.title')}
      titleId="close-selected-paths-title"
      testId="close-selected-paths-dialog"
      initialWidth={INITIAL_WIDTH}
      initialHeight={INITIAL_HEIGHT}
      minWidth={MIN_WIDTH}
      minHeight={MIN_HEIGHT}
      onRequestClose={onClose}
      closeOnBackdropClick
      // Escape has never closed this dialog; only the backdrop and Cancel do.
      closeOnEscape={false}
      footer={(
        <DialogFooter>
          <DialogButton tone={DIALOG_TONE.secondary} onClick={onClose}>
            {t('common.cancel')}
          </DialogButton>
          <DialogButton tone={DIALOG_TONE.primary} onClick={() => void handleApply()} disabled={busy}>
            {t('common.apply')}
          </DialogButton>
        </DialogFooter>
      )}
    >
      <div className="min-h-0 flex-1 overflow-y-auto px-[18px] py-3">
        <label className="mb-1 block text-label text-bb-text-muted" htmlFor="distance-threshold">
          {t('dialog.close_paths.distance_threshold')}
        </label>
        <div className="flex items-start gap-3">
          <div className="flex-1">
            {/* type stays on the tag line: the sweep appearance guard reads it there. */}
            <input type="range"
              ref={sliderRef}
              id="distance-threshold"
              min={SLIDER_MIN_MM}
              max={SLIDER_MAX_MM}
              step={SLIDER_STEP_MM}
              value={distanceThreshold}
              onChange={(event) => setDistanceThreshold(Number(event.currentTarget.value))}
              className="bb-range w-full"
              style={{ background: rangeTrackBackground(distanceThreshold, SLIDER_MIN_MM, SLIDER_MAX_MM) }}
            />
            <div className="flex justify-between text-hint tabular-nums text-bb-text-dim">
              <span>{roundDisplayLength(mmToDisplay(SLIDER_MIN_MM, displayUnit), displayUnit)}</span>
              <span>{roundDisplayLength(mmToDisplay(SLIDER_MAX_MM, displayUnit), displayUnit)}</span>
            </div>
          </div>
          <span className="w-20 text-right text-label tabular-nums text-bb-text-muted">{thresholdLabel}</span>
        </div>
        <div className="mt-3 space-y-1 text-label text-bb-text">
          <label className="flex min-h-bb-control items-center gap-2">
            {/* type stays on the tag line: the sweep appearance guard reads it there. */}
            <input type="radio"
              className="accent-bb-accent"
              checked={mode === 'move_ends_together'}
              onChange={() => setMode('move_ends_together')}
            />
            {t('dialog.close_paths.mode_move_ends')}
          </label>
          <label className="flex min-h-bb-control items-center gap-2">
            {/* type stays on the tag line: the sweep appearance guard reads it there. */}
            <input type="radio"
              className="accent-bb-accent"
              checked={mode === 'join_with_line'}
              onChange={() => setMode('join_with_line')}
            />
            {t('dialog.close_paths.mode_join_line')}
          </label>
        </div>
        <div className="mt-3 space-y-1 rounded-bb-control bg-bb-surface px-3 py-2 text-label text-bb-text-muted">
          <div>{t('dialog.close_paths.open_shapes_found', { count: status.openShapesFound })}</div>
          <div>{t('dialog.close_paths.shapes_closed', { count: status.shapesClosed })}</div>
          <div>{t('dialog.close_paths.remaining_open', { count: status.remainingOpen })}</div>
        </div>
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}

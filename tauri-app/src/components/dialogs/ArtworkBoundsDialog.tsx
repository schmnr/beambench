import { useTranslation } from 'react-i18next';
import { getCanvasViewportSize } from '../../canvas/canvasViewportRegistry';
import { zoomToFitBounds } from '../../canvas/ViewportTransform';
import { useAppStore } from '../../stores/appStore';
import { useMachineStore } from '../../stores/machineStore';
import { usePreviewStore } from '../../stores/previewStore';
import { useProjectStore } from '../../stores/projectStore';
import { useUiStore } from '../../stores/uiStore';
import type { Bounds } from '../../types/project';
import { lengthUnitLabel, mmToDisplay } from '../../utils/lengthUnits';
import { DIALOG_TONE, DialogButton, DialogFooter } from '../shared/DialogPrimitives';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';

function focusArtwork(bounds: Bounds) {
  const size = getCanvasViewportSize();
  if (!size) return;
  // Give a horizontal or vertical path a nonzero viewport on both axes.
  const { min, max } = bounds;
  const view = zoomToFitBounds({
    min,
    max: { x: Math.max(min.x + 0.01, max.x), y: Math.max(min.y + 0.01, max.y) },
  }, size.width, size.height);
  useUiStore.getState().zoomToFit(view.offset, view.zoom);
}

function dismiss() {
  usePreviewStore.setState({ artworkRecovery: null });
}

export function ArtworkBoundsDialog() {
  const { t, i18n } = useTranslation();
  const plan = usePreviewStore((s) => s.artworkRecovery);
  const current = useProjectStore((s) => s.project === plan?.project);
  const unit = useAppStore((s) => s.settings?.display_unit ?? 'mm');
  const design = useUiStore((s) => s.workspaceMode === 'design');
  const busy = useMachineStore((s) => ['preparing', 'ready_to_run', 'running', 'paused']
    .includes(s.jobProgress?.state ?? ''));

  if (!plan || !current) return null;
  const { project, rootId, bounds, target, scale, entries, grouped, summary } = plan;
  const canEdit = design && !busy && entries !== null;
  const number = new Intl.NumberFormat(i18n.resolvedLanguage ?? i18n.language, {
    maximumFractionDigits: unit === 'inches' ? 4 : 2,
  });
  const dimensions = (w: number, h: number) =>
    `${number.format(mmToDisplay(w, unit))} × ${number.format(mmToDisplay(h, unit))} ${lengthUnitLabel(unit)}`;
  const size = (b: Bounds) => dimensions(b.max.x - b.min.x, b.max.y - b.min.y);

  async function reveal(apply: boolean) {
    const store = useProjectStore.getState();
    if (store.project !== project || usePreviewStore.getState().artworkRecovery !== plan) return;
    dismiss();
    const ui = useUiStore.getState();
    // In selection-based jobs a selection change would change the next job.
    if (!ui.jobOptions.cut_selected_graphics && !ui.jobOptions.use_selection_origin) {
      ui.clearSelectionIsolation();
      store.selectObjects([rootId]);
    }
    if (apply && entries && canEdit) {
      await store.updateObjectBoundsBatch(entries);
      focusArtwork(target);
    } else {
      focusArtwork(bounds);
    }
  }

  return (
    <MovableResizableDialogFrame
      agentControls={{
        state: { rootId, bounds, target, scale, grouped, canEdit },
        actions: { show: () => reveal(false) },
        apply: canEdit ? () => reveal(true) : undefined,
      }}
      title={t('artwork_bounds.title')}
      titleId="artwork-bounds-title"
      initialWidth={500}
      initialHeight={240}
      minWidth={330}
      minHeight={200}
      onRequestClose={dismiss}
      footer={(
        <DialogFooter>
          <DialogButton tone={DIALOG_TONE.secondary} onClick={dismiss}>{t('common.cancel')}</DialogButton>
          <DialogButton onClick={() => reveal(false)}>{t('artwork_bounds.show')}</DialogButton>
          {canEdit && (
            <DialogButton tone={DIALOG_TONE.primary} onClick={() => reveal(true)}>
              {scale < 1 ? t('artwork_bounds.scale') : t('artwork_bounds.move')}
            </DialogButton>
          )}
        </DialogFooter>
      )}
    >
      <div className="min-h-0 flex-1 space-y-3 overflow-auto px-[18px] py-4 text-label text-bb-text">
        <p className="break-words">{summary}</p>
        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-label tabular-nums">
          <dt className="text-bb-text-muted">{t('dialog.preflight.categories.machine_workspace')}</dt>
          <dd>{dimensions(project.workspace.bed_width_mm, project.workspace.bed_height_mm)}</dd>
          <dt className="text-bb-text-muted">{grouped ? t('artwork_bounds.group') : t('selection.object')}</dt>
          <dd>{size(bounds)}{canEdit && scale < 1 && <strong>{` → ${size(target)}`}</strong>}</dd>
        </dl>
        {!canEdit && <p className="text-hint text-bb-text-muted">{t('artwork_bounds.read_only')}</p>}
      </div>
    </MovableResizableDialogFrame>
  );
}

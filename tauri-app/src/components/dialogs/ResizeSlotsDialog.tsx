import { optionsControls } from '../../commands/dialogControl';
import { useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import type { ResizeSlotsOptions } from '../../types/project';
import { useProjectStore } from '../../stores/projectStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { useAppStore } from '../../stores/appStore';
import { NumberInput } from '../shared/NumberInput';
import { mmToDisplay, displayToMm, roundDisplayLength, lengthStep, lengthUnitLabel, labelWithUnit } from '../../utils/lengthUnits';
import { Toggle } from '../shared/Toggle';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DialogButton, DialogFooter, DialogNotice, DIALOG_TONE } from '../shared/DialogPrimitives';

/** About the size of the old dialog; the body scrolls if it is made smaller. */
const INITIAL_WIDTH = 380;
const INITIAL_HEIGHT = 400;
const MIN_WIDTH = 340;
const MIN_HEIGHT = 260;

const FOCUSABLE = 'button:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])';

interface ResizeSlotsDialogProps {
  objectIds: string[];
  onClose: () => void;
}

const DEFAULT_OPTIONS: ResizeSlotsOptions = {
  currentThicknessMm: 3,
  newThicknessMm: 3,
  toleranceMm: 0,
  adjustSlotDepth: true,
  adjustSlotWidth: true,
  adjustTabHeight: true,
};

export function ResizeSlotsDialog({ objectIds, onClose }: ResizeSlotsDialogProps) {
  const { t } = useTranslation();
  const projectId = useProjectStore((s) => s.project?.metadata.project_id ?? null);
  const resizeSlots = useProjectStore((s) => s.resizeSlots);
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const [options, setOptions] = useState<ResizeSlotsOptions>(DEFAULT_OPTIONS);
  const initialProjectIdRef = useRef(projectId);
  const bodyRef = useRef<HTMLDivElement>(null);

  // The frame focuses its backdrop; this dialog has always opened on its
  // first control (Old Material Thickness).
  useEffect(() => {
    bodyRef.current?.querySelector<HTMLElement>(FOCUSABLE)?.focus();
  }, []);

  useEffect(() => {
    if (projectId !== initialProjectIdRef.current) {
      onClose();
    }
  }, [projectId, onClose]);

  const safeObjectIds = useMemo(() => [...objectIds], [objectIds]);
  const isValid = options.currentThicknessMm > 0
    && options.newThicknessMm > 0
    && options.toleranceMm >= 0;

  const apply = async (closeAfterApply: boolean) => {
    const currentProject = useProjectStore.getState().project;
    const currentProjectId = currentProject?.metadata.project_id ?? null;
    if (currentProjectId !== initialProjectIdRef.current) {
      useNotificationStore
        .getState()
        .push(t('dialog.resize_slots.error_project_changed'), 'warning');
      onClose();
      return;
    }
    if (!isValid || safeObjectIds.length === 0) return;
    const applied = await resizeSlots(safeObjectIds, options);
    if (applied && closeAfterApply) onClose();
  };

  return createPortal(
    <MovableResizableDialogFrame
      agentControls={{
        ...optionsControls(options, setOptions, isValid ? () => apply(true) : undefined),
        actions: { apply_and_stay: isValid ? () => apply(false) : undefined },
      }}
      title={t('dialog.resize_slots.title')}
      titleId="resize-slots-dialog-title"
      testId="resize-slots-dialog"
      initialWidth={INITIAL_WIDTH}
      initialHeight={INITIAL_HEIGHT}
      minWidth={MIN_WIDTH}
      minHeight={MIN_HEIGHT}
      onRequestClose={onClose}
      closeOnBackdropClick
      footer={(
        <DialogFooter>
          <DialogButton tone={DIALOG_TONE.secondary} onClick={onClose}>
            {t('common.cancel')}
          </DialogButton>
          <DialogButton tone={DIALOG_TONE.secondary} onClick={() => void apply(false)} disabled={!isValid}>
            {t('common.apply')}
          </DialogButton>
          <DialogButton tone={DIALOG_TONE.primary} onClick={() => void apply(true)} disabled={!isValid}>
            {t('common.ok')}
          </DialogButton>
        </DialogFooter>
      )}
    >
      <div ref={bodyRef} className="min-h-0 flex-1 overflow-y-auto px-[18px] py-3">
        <div className="space-y-2">
          <NumberInput
            label={labelWithUnit(t('dialog.resize_slots.old_thickness'), lengthUnitLabel(displayUnit))}
            value={roundDisplayLength(mmToDisplay(options.currentThicknessMm, displayUnit), displayUnit)}
            min={mmToDisplay(0.01, displayUnit)}
            step={lengthStep(displayUnit, 0.1, 0.005)}
            onChange={(value) => setOptions((current) => ({ ...current, currentThicknessMm: displayToMm(value, displayUnit) }))}
          />
          <NumberInput
            label={labelWithUnit(t('dialog.resize_slots.new_thickness'), lengthUnitLabel(displayUnit))}
            value={roundDisplayLength(mmToDisplay(options.newThicknessMm, displayUnit), displayUnit)}
            min={mmToDisplay(0.01, displayUnit)}
            step={lengthStep(displayUnit, 0.1, 0.005)}
            onChange={(value) => setOptions((current) => ({ ...current, newThicknessMm: displayToMm(value, displayUnit) }))}
          />
          <NumberInput
            label={labelWithUnit(t('dialog.resize_slots.tolerance'), lengthUnitLabel(displayUnit))}
            value={roundDisplayLength(mmToDisplay(options.toleranceMm, displayUnit), displayUnit)}
            min={0}
            step={lengthStep(displayUnit, 0.05, 0.002)}
            onChange={(value) => setOptions((current) => ({ ...current, toleranceMm: Math.max(0, displayToMm(value, displayUnit)) }))}
          />
          <Toggle
            label={t('dialog.resize_slots.adjust_slot_depth')}
            checked={options.adjustSlotDepth ?? true}
            onChange={(checked) => setOptions((current) => ({ ...current, adjustSlotDepth: checked }))}
          />
          <Toggle
            label={t('dialog.resize_slots.adjust_slot_width')}
            checked={options.adjustSlotWidth ?? true}
            onChange={(checked) => setOptions((current) => ({ ...current, adjustSlotWidth: checked }))}
          />
          <Toggle
            label={t('dialog.resize_slots.adjust_tab_height')}
            checked={options.adjustTabHeight ?? true}
            onChange={(checked) => setOptions((current) => ({ ...current, adjustTabHeight: checked }))}
          />
        </div>
        {!isValid && (
          <div className="mt-3">
            <DialogNotice tone={DIALOG_TONE.warning}>{t('dialog.resize_slots.validation_error')}</DialogNotice>
          </div>
        )}
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}

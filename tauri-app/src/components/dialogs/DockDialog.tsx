import { optionsControls } from '../../commands/dialogControl';
import { useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import type { DockDirection, DockOptions } from '../../types/project';
import { useProjectStore } from '../../stores/projectStore';
import { useUiStore } from '../../stores/uiStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { useAppStore } from '../../stores/appStore';
import { NumberInput } from '../shared/NumberInput';
import { Toggle } from '../shared/Toggle';
import { mmToDisplay, displayToMm, roundDisplayLength, lengthStep, lengthUnitLabel, labelWithUnit } from '../../utils/lengthUnits';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DialogButton } from '../shared/DialogPrimitives';

/** About the size of the old dialog; the body scrolls if it is made smaller. */
const INITIAL_WIDTH = 360;
const INITIAL_HEIGHT = 330;
const MIN_WIDTH = 320;
const MIN_HEIGHT = 240;

interface DockDialogProps {
  objectIds: string[];
  onClose: () => void;
}

export function DockDialog({ objectIds, onClose }: DockDialogProps) {
  const { t } = useTranslation();
  const projectId = useProjectStore((s) => s.project?.metadata.project_id ?? null);
  const dockObjects = useProjectStore((s) => s.dockObjects);
  const savedSettings = useUiStore((s) => s.dockSettings);
  const updateDockSettings = useUiStore((s) => s.updateDockSettings);
  const [settings, setSettings] = useState<DockOptions>(savedSettings);
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const initialProjectIdRef = useRef(projectId);
  const bodyRef = useRef<HTMLDivElement>(null);

  const directions: Array<{ value: DockDirection; label: string }> = [
    { value: 'left', label: t('dialog.dock.dock_left') },
    { value: 'right', label: t('dialog.dock.dock_right') },
    { value: 'up', label: t('dialog.dock.dock_up') },
    { value: 'down', label: t('dialog.dock.dock_down') },
  ];

  // The frame focuses its backdrop; this dialog has always opened on its
  // first control (Dock Left).
  useEffect(() => {
    bodyRef.current?.querySelector<HTMLElement>('button:not([disabled])')?.focus();
  }, []);

  useEffect(() => {
    if (projectId !== initialProjectIdRef.current) {
      onClose();
    }
  }, [projectId, onClose]);

  useEffect(() => {
    updateDockSettings(settings);
  }, [settings, updateDockSettings]);

  const safeObjectIds = useMemo(() => [...objectIds], [objectIds]);

  const applyUpdatedObjects = async (direction: DockDirection) => {
    const currentProject = useProjectStore.getState().project;
    const currentProjectId = currentProject?.metadata.project_id ?? null;
    if (currentProjectId !== initialProjectIdRef.current) {
      useNotificationStore.getState().push(t('dialog.dock.error_project_changed'), 'warning');
      onClose();
      return;
    }
    if (!currentProject || safeObjectIds.length === 0) {
      onClose();
      return;
    }
    const applied = await dockObjects(safeObjectIds, direction, settings);
    if (applied) {
      onClose();
    }
  };

  return createPortal(
    <MovableResizableDialogFrame
      agentControls={{
        ...optionsControls(settings, setSettings),
        actions: Object.fromEntries(directions.map(({ value }) => [value, () => applyUpdatedObjects(value)])),
      }}
      title={t('dialog.dock.title')}
      titleId="dock-dialog-title"
      testId="dock-dialog"
      initialWidth={INITIAL_WIDTH}
      initialHeight={INITIAL_HEIGHT}
      minWidth={MIN_WIDTH}
      minHeight={MIN_HEIGHT}
      onRequestClose={onClose}
      closeOnBackdropClick
    >
      <div ref={bodyRef} className="min-h-0 flex-1 overflow-y-auto px-[18px] py-3">
        <div className="grid grid-cols-2 gap-2">
          {directions.map((direction) => (
            <DialogButton
              key={direction.value}
              onClick={() => void applyUpdatedObjects(direction.value)}
            >
              {direction.label}
            </DialogButton>
          ))}
        </div>
        <div className="mt-3 space-y-2">
          <Toggle
            label={t('dialog.dock.move_as_group')}
            checked={settings.moveAsGroup}
            onChange={(checked) => setSettings((current) => ({ ...current, moveAsGroup: checked }))}
          />
          <Toggle
            label={t('dialog.dock.lock_inner')}
            checked={settings.lockInnerObjects}
            onChange={(checked) => setSettings((current) => ({ ...current, lockInnerObjects: checked }))}
          />
          <NumberInput
            label={labelWithUnit(t('dialog.dock.padding'), lengthUnitLabel(displayUnit))}
            value={roundDisplayLength(mmToDisplay(settings.paddingMm, displayUnit), displayUnit)}
            min={0}
            step={lengthStep(displayUnit, 0.5, 0.02)}
            onChange={(value) => setSettings((current) => ({ ...current, paddingMm: Math.max(0, displayToMm(value, displayUnit)) }))}
          />
        </div>
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}

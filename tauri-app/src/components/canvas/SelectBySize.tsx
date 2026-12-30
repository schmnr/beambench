import { useAppStore } from '../../stores/appStore';
import { labelWithUnit, mmToDisplay, displayToMm, lengthUnitLabel, lengthStep, roundDisplayLength } from '../../utils/lengthUnits';
import { useMemo, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { computeVisualBoundsWorld } from '../../canvas/alignment';
import { useProjectStore } from '../../stores/projectStore';
import { useUiStore } from '../../stores/uiStore';
import { selectBySize } from '../../utils/selectionSimilar';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DialogButton, DialogFooter } from '../shared/DialogPrimitives';
import { NumberInput } from '../shared/NumberInput';

export function SelectBySize({ close }: { close: () => void }) {
  const { t } = useTranslation();
  const project = useProjectStore(s => s.project);
  const unit = useAppStore(s => s.settings?.display_unit ?? 'mm');
  const fields = (value: number, change: (next:number) => void) => ({
    min: 0, step: lengthStep(unit), value: roundDisplayLength(mmToDisplay(value, unit), unit),
    onChange: (next: number) => change(displayToMm(next, unit)),
  });
  const selectedId = useProjectStore(s => s.selectedObjectIds[s.selectedObjectIds.length - 1]);
  const isolation = useUiStore(s => s.selectionIsolationPath[s.selectionIsolationPath.length - 1] ?? null);
  const [initial] = useState(() => {
    const object = project?.objects.find(o => o.id === selectedId);
    const box = object && computeVisualBoundsWorld(object, project?.objects);
    return box ? [box.max.x-box.min.x, box.max.y-box.min.y] : [10, 10];
  });
  const [width, setWidth] = useState(initial[0]);
  const [height, setHeight] = useState(initial[1]);
  const [tolerance, setTolerance] = useState(0.02);
  const ids = useMemo(() => project ? selectBySize(project, width, height, tolerance, isolation) : [],
    [project, width, height, tolerance, isolation]);
  return createPortal(
    <MovableResizableDialogFrame title={t('workshop.by_size')} titleId="select-size-title"
      initialWidth={340} initialHeight={270} minWidth={300} minHeight={240} onRequestClose={close}
      footer={<DialogFooter>
        <DialogButton onClick={close}>{t('common.cancel')}</DialogButton>
        <DialogButton tone="primary" disabled={!ids.length} onClick={() => {
          useProjectStore.getState().selectObjects(ids);
          close();
        }}>{t('common.apply')} ({ids.length})</DialogButton>
      </DialogFooter>}>
      <div className="grid gap-2 p-3">
        <NumberInput label={labelWithUnit(t('dialog.barcode.width'), lengthUnitLabel(unit))} {...fields(width, setWidth)} />
        <NumberInput label={labelWithUnit(t('dialog.barcode.height'), lengthUnitLabel(unit))} {...fields(height, setHeight)} />
        <NumberInput label={labelWithUnit(t('dialog.resize_slots.tolerance'), lengthUnitLabel(unit))} {...fields(tolerance, setTolerance)} />
      </div>
    </MovableResizableDialogFrame>, document.body);
}

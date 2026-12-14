import { useState, useEffect, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { CirclesThree } from '../../icons';
import { useProjectStore } from '../../stores/projectStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { notifyObjectLocked } from '../../utils/transformLocks';
import { useAppStore } from '../../stores/appStore';
import { NumberInput } from '../shared/NumberInput';
import { Toggle } from '../shared/Toggle';
import { Select } from '../shared/Select';
import { Section } from '../shared/Panel';
import { INSPECTOR_BLOCK_SECTION_CLASS } from '../shared/panelAppearance';
import { mmToDisplay, displayToMm, roundDisplayLength, lengthStep, lengthUnitLabel, labelWithUnit } from '../../utils/lengthUnits';
import { ContextualToolPresentation, type ContextualDialogSize } from '../properties/ContextualToolSection';

const CIRCULAR_ARRAY_DIALOG_SIZE: ContextualDialogSize = { width: 380, height: 580, minWidth: 320, minHeight: 320 };
const CIRCULAR_ARRAY_SUBMIT_TEST_ID = 'circular-array-submit';
const PROPERTIES_PRESENTATION = 'properties' as const;

type CenterMode = 'auto' | 'chooseObject' | 'explicit';
const CENTER_AUTO: CenterMode = 'auto';
const CENTER_OBJECT: CenterMode = 'chooseObject';
const CENTER_EXPLICIT: CenterMode = 'explicit';

interface CircularArrayDialogProps {
  objectIds: string[];
  onClose: () => void;
  presentation?: 'dialog' | 'properties';
  /** Section class from the Properties card. */
  className?: string;
}

export function CircularArrayDialog({ objectIds, onClose, presentation = 'dialog', className }: CircularArrayDialogProps) {
  const { t } = useTranslation();
  const project = useProjectStore((s) => s.project);
  const projectId = project?.metadata.project_id ?? null;
  const initialProjectIdRef = useRef(projectId);
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const [count, setCount] = useState(6);
  const [radius, setRadius] = useState(50);
  const [rotateCopies, setRotateCopies] = useState(true);
  const [centerMode, setCenterMode] = useState<CenterMode>('auto');
  const [centerObjectId, setCenterObjectId] = useState(objectIds.length >= 2 ? objectIds[objectIds.length - 1] : '');
  const [explicitCX, setExplicitCX] = useState(0);
  const [explicitCY, setExplicitCY] = useState(0);
  const [startAngle, setStartAngle] = useState(0);
  const [endAngle, setEndAngle] = useState(360);
  const [groupResults, setGroupResults] = useState(false);
  const [createVirtual, setCreateVirtual] = useState(false);

  useEffect(() => {
    const handleKey = (e: KeyboardEvent) => { if (e.key === 'Escape') onClose(); };
    window.addEventListener('keydown', handleKey);
    return () => window.removeEventListener('keydown', handleKey);
  }, [onClose]);

  useEffect(() => {
    if (projectId !== initialProjectIdRef.current) {
      onClose();
    }
  }, [projectId, onClose]);

  const isPartialArc = Math.abs(endAngle - startAngle) < 359.9;
  const effectiveCount = count > 1 ? count : 2;
  const stepAngle = isPartialArc
    ? (endAngle - startAngle) / (effectiveCount - 1)
    : (endAngle - startAngle) / effectiveCount;

  const handleSubmit = async () => {
    const objects = useProjectStore.getState().project?.objects ?? [];
    const currentProject = useProjectStore.getState().project;
    const currentProjectId = currentProject?.metadata.project_id ?? null;
    if (currentProjectId !== initialProjectIdRef.current) {
      useNotificationStore.getState().push(t('dialog.circular_array.error_project_changed'), 'warning');
      onClose();
      return;
    }
    if (currentProject && objectIds.some((id) => !currentProject.objects.some((object) => object.id === id))) {
      useNotificationStore.getState().push(t('dialog.circular_array.error_objects_unavailable'), 'warning');
      onClose();
      return;
    }
    if (objectIds.some((id) => objects.find((o) => o.id === id)?.locked)) {
      notifyObjectLocked();
      return;
    }
    try {
      await useProjectStore.getState().circularArray({
        objectIds,
        count,
        radiusMm: radius,
        rotateCopies,
        centerObjectId: centerMode === 'chooseObject' && centerObjectId ? centerObjectId : undefined,
        centerX: centerMode === 'explicit' ? explicitCX : undefined,
        centerY: centerMode === 'explicit' ? explicitCY : undefined,
        startAngleDeg: startAngle,
        endAngleDeg: endAngle,
        groupResults,
        createVirtual,
        autoIncrementText: false,
        textIncrement: 1,
      });
      onClose();
    } catch {
      // Store already showed notification — keep dialog open for correction
    }
  };

  const toDisplay = (valueMm: number) => roundDisplayLength(mmToDisplay(valueMm, displayUnit), displayUnit);
  const centerStep = lengthStep(displayUnit, 1, 0.05);

  // In Properties these sections sit inside the tool's own section heading.
  const sectionHeadingLevel = presentation === 'properties' ? 5 : 4;

  return (
    <ContextualToolPresentation
      presentation={presentation}
      title={t('dialog.circular_array.title')}
      icon={<CirclesThree size={16} />}
      testId="circular-array-properties-section"
      dialogSize={CIRCULAR_ARRAY_DIALOG_SIZE}
      className={className}
      onClose={onClose}
      actions={{ onCancel: onClose, onApply: () => void handleSubmit(), applyTestId: CIRCULAR_ARRAY_SUBMIT_TEST_ID }}
    >
      <Section headingLevel={sectionHeadingLevel} title={t('dialog.circular_array.section_array')} className={INSPECTOR_BLOCK_SECTION_CLASS}>
        <NumberInput label={t('dialog.circular_array.count')} value={count} onChange={setCount} min={2} max={100} />
        <NumberInput label={labelWithUnit(t('dialog.circular_array.radius'), lengthUnitLabel(displayUnit))} value={toDisplay(radius)} onChange={(v) => setRadius(displayToMm(v, displayUnit))} min={mmToDisplay(0.1, displayUnit)} step={centerStep} />
      </Section>

      <Section headingLevel={sectionHeadingLevel} title={t('dialog.circular_array.section_center')} className={INSPECTOR_BLOCK_SECTION_CLASS}>
        <Select
          label={t('dialog.circular_array.center_mode')}
          value={centerMode}
          options={[
            { value: CENTER_AUTO, label: t('dialog.circular_array.center_mode_auto') },
            { value: CENTER_OBJECT, label: t('dialog.circular_array.center_mode_object'), disabled: objectIds.length < 2 },
            { value: CENTER_EXPLICIT, label: t('dialog.circular_array.center_mode_explicit') },
          ]}
          onChange={(value) => setCenterMode(value as CenterMode)}
        />
        {centerMode === 'chooseObject' && objectIds.length >= 2 && (
          <Select
            label={t('dialog.circular_array.center_object')}
            value={centerObjectId}
            options={objectIds.map((id) => {
              const obj = (project?.objects ?? []).find((o) => o.id === id);
              return { value: id, label: obj?.name ?? id };
            })}
            onChange={setCenterObjectId}
            testId="center-object-select"
            truncateLabel
          />
        )}
        {centerMode === 'explicit' && (
          <>
            <NumberInput label={labelWithUnit(t('dialog.circular_array.center_x'), lengthUnitLabel(displayUnit))} value={toDisplay(explicitCX)} onChange={(v) => setExplicitCX(displayToMm(v, displayUnit))} step={centerStep} />
            <NumberInput label={labelWithUnit(t('dialog.circular_array.center_y'), lengthUnitLabel(displayUnit))} value={toDisplay(explicitCY)} onChange={(v) => setExplicitCY(displayToMm(v, displayUnit))} step={centerStep} />
          </>
        )}
      </Section>

      <Section headingLevel={sectionHeadingLevel} title={t('dialog.circular_array.section_angles')} className={INSPECTOR_BLOCK_SECTION_CLASS}>
        <NumberInput label={t('dialog.circular_array.start_angle')} value={startAngle} onChange={setStartAngle} min={-360} max={360} step={15} />
        <NumberInput label={t('dialog.circular_array.end_angle')} value={endAngle} onChange={setEndAngle} min={-360} max={720} step={15} />
        <div className="flex min-h-8 items-center justify-between gap-3 text-label">
          <span className="text-bb-text-muted">{t('dialog.circular_array.step_angle')}</span>
          <span className="tabular-nums text-bb-text">{stepAngle.toFixed(1)}&deg;</span>
        </div>
        <Toggle label={t('dialog.circular_array.rotate_copies')} checked={rotateCopies} onChange={setRotateCopies} />
      </Section>

      <Section headingLevel={sectionHeadingLevel} title={t('dialog.circular_array.section_options')} className={INSPECTOR_BLOCK_SECTION_CLASS}>
        <Toggle label={t('dialog.circular_array.group_results')} checked={groupResults} onChange={setGroupResults} />
        <Toggle label={t('dialog.circular_array.create_virtual')} checked={createVirtual} onChange={setCreateVirtual} />
      </Section>
    </ContextualToolPresentation>
  );
}

export function CircularArrayPropertiesSection({ objectIds, onClose, className }: Omit<CircularArrayDialogProps, 'presentation'>) {
  return <CircularArrayDialog objectIds={objectIds} onClose={onClose} presentation={PROPERTIES_PRESENTATION} className={className} />;
}

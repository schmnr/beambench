import { useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { DotsNine } from '../../icons';
import { useProjectStore } from '../../stores/projectStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { useAppStore } from '../../stores/appStore';
import { notifyObjectLocked } from '../../utils/transformLocks';
import { Button } from '../shared/Button';
import { NumberInput } from '../shared/NumberInput';
import { Toggle } from '../shared/Toggle';
import { Select } from '../shared/Select';
import { Section } from '../shared/Panel';
import { DialogNotice } from '../shared/DialogPrimitives';
import { INSPECTOR_BLOCK_SECTION_CLASS } from '../shared/panelAppearance';
import { mmToDisplay, displayToMm, roundDisplayLength, lengthStep, lengthUnitLabel, labelWithUnit } from '../../utils/lengthUnits';
import type { GridArraySizingMode, GridSpacingMode } from '../../types/vector';
import { computeGridArrayFootprint, fitGridArrayCounts } from '../../utils/gridArraySizing';
import { ContextualToolActions, ContextualToolSection } from './ContextualToolSection';

/** These sections sit inside the tool's own section heading. */
const SUBSECTION_HEADING_LEVEL = 5;

const NOTICE_WARNING = 'warning' as const;
const MODE_COUNT: GridArraySizingMode = 'count';
const MODE_TOTAL: GridArraySizingMode = 'total';
const SPACING_CENTER: GridSpacingMode = 'centerToCenter';
const SPACING_EDGE: GridSpacingMode = 'edgeToEdge';
const GRID_ARRAY_SUBMIT_TEST_ID = 'grid-array-submit';

interface GridArrayPropertiesSectionProps {
  objectIds: string[];
  onClose: () => void;
  /** Section class from the Properties card. */
  className?: string;
}

/** The GridArray modifier as a Properties section (opened from the Modifiers toolbar, menu and shortcut). */
export function GridArrayPropertiesSection({ objectIds, onClose, className }: GridArrayPropertiesSectionProps) {
  const { t } = useTranslation();
  const project = useProjectStore((s) => s.project);
  const projectId = project?.metadata.project_id ?? null;
  const selectedObjects = useMemo(
    () => (project?.objects ?? []).filter((object) => objectIds.includes(object.id)),
    [objectIds, project?.objects],
  );
  const initialProjectIdRef = useRef(projectId);
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const [rows, setRows] = useState(2);
  const [cols, setCols] = useState(2);
  const [sizingModeX, setSizingModeX] = useState<GridArraySizingMode>('count');
  const [sizingModeY, setSizingModeY] = useState<GridArraySizingMode>('count');
  const [totalWidth, setTotalWidth] = useState(25);
  const [totalHeight, setTotalHeight] = useState(25);
  const [hSpacing, setHSpacing] = useState(5);
  const [vSpacing, setVSpacing] = useState(5);
  const [spacingMode, setSpacingMode] = useState<GridSpacingMode>('centerToCenter');
  const [mirrorAlternateCols, setMirrorAlternateCols] = useState(false);
  const [mirrorAlternateRows, setMirrorAlternateRows] = useState(false);
  const [xColShift, setXColShift] = useState(0);
  const [yRowShift, setYRowShift] = useState(0);
  const [halfShift, setHalfShift] = useState(false);
  const [reverseH, setReverseH] = useState(false);
  const [reverseV, setReverseV] = useState(false);
  const [randomOrientation, setRandomOrientation] = useState(false);
  const [randomSeed, setRandomSeed] = useState(42);
  const [groupResults, setGroupResults] = useState(false);
  const [createVirtual, setCreateVirtual] = useState(false);

  const params = useMemo(() => ({
    rows,
    cols,
    sizingModeX,
    sizingModeY,
    totalWidthMm: totalWidth,
    totalHeightMm: totalHeight,
    hSpacingMm: hSpacing,
    vSpacingMm: vSpacing,
    spacingMode,
    xColShiftMm: xColShift,
    yRowShiftMm: yRowShift,
    halfShift,
    reverseH,
    reverseV,
  }), [
    rows,
    cols,
    sizingModeX,
    sizingModeY,
    totalWidth,
    totalHeight,
    hSpacing,
    vSpacing,
    spacingMode,
    xColShift,
    yRowShift,
    halfShift,
    reverseH,
    reverseV,
  ]);

  const fittedCounts = useMemo(
    () => fitGridArrayCounts(selectedObjects, params),
    [params, selectedObjects],
  );
  const effectiveRows = sizingModeY === 'total' ? fittedCounts.rows : rows;
  const effectiveCols = sizingModeX === 'total' ? fittedCounts.cols : cols;
  const footprint = useMemo(
    () => computeGridArrayFootprint(selectedObjects, {
      ...params,
      rows: effectiveRows,
      cols: effectiveCols,
    }),
    [effectiveCols, effectiveRows, params, selectedObjects],
  );

  useEffect(() => {
    if (selectedObjects.length > 0) {
      setTotalWidth((current) => (current > 0 ? current : footprint.width || 1));
      setTotalHeight((current) => (current > 0 ? current : footprint.height || 1));
    }
  }, [footprint.height, footprint.width, selectedObjects.length]);

  useEffect(() => {
    if (sizingModeX === 'count') {
      setTotalWidth(Number(footprint.width.toFixed(2)));
    }
  }, [footprint.width, sizingModeX]);

  useEffect(() => {
    if (sizingModeY === 'count') {
      setTotalHeight(Number(footprint.height.toFixed(2)));
    }
  }, [footprint.height, sizingModeY]);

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

  const isValid = rows >= 1
    && cols >= 1
    && (sizingModeX === 'count' || totalWidth > 0)
    && (sizingModeY === 'count' || totalHeight > 0);

  const handleSubmit = async () => {
    const objects = useProjectStore.getState().project?.objects ?? [];
    const currentProject = useProjectStore.getState().project;
    const currentProjectId = currentProject?.metadata.project_id ?? null;
    if (currentProjectId !== initialProjectIdRef.current) {
      useNotificationStore.getState().push(t('dialog.grid_array.error_project_changed'), 'warning');
      onClose();
      return;
    }
    if (currentProject && objectIds.some((id) => !currentProject.objects.some((object) => object.id === id))) {
      useNotificationStore.getState().push(t('dialog.grid_array.error_objects_unavailable'), 'warning');
      onClose();
      return;
    }
    if (objectIds.some((id) => objects.find((o) => o.id === id)?.locked)) {
      notifyObjectLocked();
      return;
    }
    if (!isValid) {
      return;
    }
    try {
      await useProjectStore.getState().gridArray({
        objectIds,
        rows,
        cols,
        sizingModeX,
        sizingModeY,
        totalWidthMm: sizingModeX === 'total' ? totalWidth : undefined,
        totalHeightMm: sizingModeY === 'total' ? totalHeight : undefined,
        hSpacingMm: hSpacing,
        vSpacingMm: vSpacing,
        spacingMode,
        mirrorAlternateCols,
        mirrorAlternateRows,
        xColShiftMm: xColShift,
        yRowShiftMm: yRowShift,
        halfShift,
        reverseH,
        reverseV,
        randomOrientation,
        randomSeed,
        groupResults,
        createVirtual,
        autoIncrementText: false,
        textIncrement: 1,
      });
      onClose();
    } catch {
      // Store already showed notification — keep the section open for correction
    }
  };

  const toDisplay = (valueMm: number) => roundDisplayLength(mmToDisplay(valueMm, displayUnit), displayUnit);
  const fromDisplay = (value: number) => displayToMm(value, displayUnit);
  const lengthStepValue = lengthStep(displayUnit, 0.5, 0.02);


  return (
    <ContextualToolSection
      title={t('dialog.grid_array.title')}
      icon={<DotsNine size={16} />}
      testId="grid-array-properties-section"
      className={className}
    >
      <Section headingLevel={SUBSECTION_HEADING_LEVEL} title={t('dialog.grid_array.section_grid_size')} className={INSPECTOR_BLOCK_SECTION_CLASS}>
        <Button disabled={!project} onClick={() => {
          if (!project) return;
          setSizingModeX(MODE_TOTAL);
          setSizingModeY(MODE_TOTAL);
          setTotalWidth(project.workspace.bed_width_mm);
          setTotalHeight(project.workspace.bed_height_mm);
        }}>{t('panels.machine.camera.fit_to_bed')}</Button>
        <div className="text-hint tabular-nums text-bb-text-muted">
          {effectiveCols} × {effectiveRows} = {effectiveRows * effectiveCols} · {toDisplay(footprint.width)} × {toDisplay(footprint.height)} {lengthUnitLabel(displayUnit)}
        </div>
        <Select
          label={t('dialog.grid_array.x_axis_mode')}
          value={sizingModeX}
          options={[
            { value: MODE_COUNT, label: t('dialog.grid_array.mode_count') },
            { value: MODE_TOTAL, label: t('dialog.grid_array.mode_total_width') },
          ]}
          onChange={(value) => setSizingModeX(value as GridArraySizingMode)}
        />
        <NumberInput label={t('dialog.grid_array.columns')} value={effectiveCols} onChange={setCols} min={1} max={100} disabled={sizingModeX === 'total'} />
        <NumberInput label={labelWithUnit(t('dialog.grid_array.total_width'), lengthUnitLabel(displayUnit))} value={toDisplay(totalWidth)} onChange={(v) => setTotalWidth(fromDisplay(v))} min={mmToDisplay(0.01, displayUnit)} step={lengthStepValue} disabled={sizingModeX === 'count'} />
        <Select
          label={t('dialog.grid_array.y_axis_mode')}
          value={sizingModeY}
          options={[
            { value: MODE_COUNT, label: t('dialog.grid_array.mode_count') },
            { value: MODE_TOTAL, label: t('dialog.grid_array.mode_total_height') },
          ]}
          onChange={(value) => setSizingModeY(value as GridArraySizingMode)}
        />
        <NumberInput label={t('dialog.grid_array.rows')} value={effectiveRows} onChange={setRows} min={1} max={100} disabled={sizingModeY === 'total'} />
        <NumberInput label={labelWithUnit(t('dialog.grid_array.total_height'), lengthUnitLabel(displayUnit))} value={toDisplay(totalHeight)} onChange={(v) => setTotalHeight(fromDisplay(v))} min={mmToDisplay(0.01, displayUnit)} step={lengthStepValue} disabled={sizingModeY === 'count'} />
      </Section>

      <Section headingLevel={SUBSECTION_HEADING_LEVEL} title={t('dialog.grid_array.section_spacing')} className={INSPECTOR_BLOCK_SECTION_CLASS}>
        <NumberInput label={labelWithUnit(t('dialog.grid_array.h_spacing'), lengthUnitLabel(displayUnit))} value={toDisplay(hSpacing)} onChange={(v) => setHSpacing(fromDisplay(v))} min={0} step={lengthStepValue} />
        <NumberInput label={labelWithUnit(t('dialog.grid_array.v_spacing'), lengthUnitLabel(displayUnit))} value={toDisplay(vSpacing)} onChange={(v) => setVSpacing(fromDisplay(v))} min={0} step={lengthStepValue} />
        <Select
          label={t('dialog.grid_array.spacing_mode')}
          value={spacingMode}
          options={[
            { value: SPACING_CENTER, label: t('dialog.grid_array.spacing_center') },
            { value: SPACING_EDGE, label: t('dialog.grid_array.spacing_edge') },
          ]}
          onChange={(value) => setSpacingMode(value as GridSpacingMode)}
        />
        <p className="m-0 text-label tabular-nums text-bb-text-soft">
          {t('dialog.grid_array.footprint', {
            width: toDisplay(footprint.width),
            height: toDisplay(footprint.height),
            unit: lengthUnitLabel(displayUnit),
          })}
        </p>
      </Section>

      <Section headingLevel={SUBSECTION_HEADING_LEVEL} title={t('dialog.grid_array.section_layout')} className={INSPECTOR_BLOCK_SECTION_CLASS}>
        <Toggle label={t('dialog.grid_array.mirror_cols')} checked={mirrorAlternateCols} onChange={setMirrorAlternateCols} />
        <Toggle label={t('dialog.grid_array.mirror_rows')} checked={mirrorAlternateRows} onChange={setMirrorAlternateRows} />
        <NumberInput label={labelWithUnit(t('dialog.grid_array.x_col_shift'), lengthUnitLabel(displayUnit))} value={toDisplay(xColShift)} onChange={(v) => setXColShift(fromDisplay(v))} step={lengthStepValue} />
        <NumberInput label={labelWithUnit(t('dialog.grid_array.y_row_shift'), lengthUnitLabel(displayUnit))} value={toDisplay(yRowShift)} onChange={(v) => setYRowShift(fromDisplay(v))} step={lengthStepValue} />
        <Toggle label={t('dialog.grid_array.half_shift')} checked={halfShift} onChange={setHalfShift} />
        <Toggle label={t('dialog.grid_array.reverse_h')} checked={reverseH} onChange={setReverseH} />
        <Toggle label={t('dialog.grid_array.reverse_v')} checked={reverseV} onChange={setReverseV} />
      </Section>

      <Section headingLevel={SUBSECTION_HEADING_LEVEL} title={t('dialog.grid_array.section_options')} className={INSPECTOR_BLOCK_SECTION_CLASS}>
        <Toggle label={t('dialog.grid_array.random_orientation')} checked={randomOrientation} onChange={setRandomOrientation} />
        {randomOrientation && (
          <NumberInput label={t('dialog.grid_array.random_seed')} value={randomSeed} onChange={setRandomSeed} min={0} />
        )}
        <Toggle label={t('dialog.grid_array.group_results')} checked={groupResults} onChange={setGroupResults} />
        <Toggle label={t('dialog.grid_array.create_virtual')} checked={createVirtual} onChange={setCreateVirtual} />
      </Section>

      {!isValid && (
        <DialogNotice tone={NOTICE_WARNING}>{t('dialog.grid_array.validation_error')}</DialogNotice>
      )}
      <ContextualToolActions
        onCancel={onClose}
        onApply={() => void handleSubmit()}
        applyDisabled={!isValid}
        applyTestId={GRID_ARRAY_SUBMIT_TEST_ID}
      />
    </ContextualToolSection>
  );
}

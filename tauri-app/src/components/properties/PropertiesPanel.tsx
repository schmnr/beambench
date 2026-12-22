import { useEffect, useId, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { getDocumentGeneration, useProjectStore } from '../../stores/projectStore';
import { TextInput } from '../shared/TextInput';
import { NumberInput } from '../shared/NumberInput';
import { TextPropertiesPanel } from './TextPropertiesPanel';
import { TransformSection } from './TransformSection';
import { RasterPropertiesPanel } from './RasterPropertiesPanel';
import { vectorService } from '../../services/vectorService';
import { useNotificationStore } from '../../stores/notificationStore';
import { wrapBackendError } from '../../i18n/errors';
import { RangeInput } from '../shared/RangeInput';
import { useUiStore } from '../../stores/uiStore';
import { TextDefaultsSection } from './TextDefaultsSection';
import { SelectionArrangeSection } from './SelectionArrangeSection';
import { NodeEditingSection } from './NodeEditingSection';
import { ModifierPropertiesSection } from './ModifierPropertiesSection';
import { RadiusPropertiesSection } from './RadiusPropertiesSection';
import { WarpPropertiesSection } from './WarpPropertiesSection';
import { TabPropertiesSection } from './TabPropertiesSection';
import { MeasurementPropertiesSection } from './MeasurementPropertiesSection';
import { createSelectionContext, isBooleanCompatible, isEffectiveVector } from '../../commands/selectionContext';
import { IconButton } from '../shared/IconButton';
import { ToggleSwitch } from '../shared/ToggleSwitch';
import { Toggle } from '../shared/Toggle';
import { Tooltip } from '../shared/Tooltip';
import { Button } from '../shared/Button';
import { EmptyState } from '../shared/EmptyState';
import { Section } from '../shared/Panel';
import { Split } from '../../icons';
import {
  ExcludeIcon,
  IntersectIcon,
  ReverseSubtractIcon,
  SubtractIcon,
  UnionIcon,
} from '../shared/BooleanOperationIcons';
import {
  INSPECTOR_CARD_CLASS,
  INSPECTOR_HELP_TEXT_CLASS,
  WIDE_INSPECTOR_CARD_CLASS,
  propertiesSectionClass,
} from '../shared/panelAppearance';
import { usePanelHost } from '../../panels';
import { SelectionLayerControl } from './SelectionLayerControl';

const COMMIT_ON_BLUR = 'blur' as const;
const TOAST_SUCCESS = 'success' as const;
const TOAST_ERROR = 'error' as const;
const VECTOR_BUTTON_SIZE = 'xs' as const;
const BOOLEAN_BUTTON_SIZE = 'sm' as const;
const BOOLEAN_ICON_SIZE = 24;
const MASK_KEEP_INSIDE = 'keep_inside' as const;
const MASK_KEEP_OUTSIDE = 'keep_outside' as const;
/** A tool card's one Section sits flush in the card flow (no hairline above it). */
const TOOL_CARD_SECTION_CLASS = '!p-0';

/** Follows the drag on screen and saves once, on release: one Undo step per change. */
function PowerScaleInput({ percent, onCommit }: {
  percent: number;
  /** May return a promise that settles once the project has the value. */
  onCommit: (percent: number) => unknown;
}) {
  const { t } = useTranslation();
  const [live, setLive] = useState<number | null>(null);
  useEffect(() => setLive(null), [percent]);

  const commit = async (next: number) => {
    // Hold the new value until the project has it, so the slider does not jump back.
    if (next !== percent) await onCommit(next);
    setLive((current) => (current === next ? null : current));
  };

  return (
    <RangeInput
      label={t('panels.properties.power_scale_percent')}
      value={live ?? percent}
      onChange={setLive}
      onCommit={(next) => void commit(next)}
      numberCommit={COMMIT_ON_BLUR}
      step={1}
      min={0}
      max={100}
      testId="properties-power-scale-slider"
    />
  );
}

export function PropertiesPanel() {
  const { t } = useTranslation();
  const { orientation } = usePanelHost();
  const visibilityHelpId = useId();
  const wide = orientation === 'wide';
  const cardClass = wide ? WIDE_INSPECTOR_CARD_CLASS : INSPECTOR_CARD_CLASS;
  const flowClass = wide ? 'bb-bottom-properties-layout' : 'flex flex-col gap-2.5 px-3 py-2.5';
  const sectionClass = propertiesSectionClass(wide);
  const toolCardSectionClass = wide ? sectionClass : TOOL_CARD_SECTION_CLASS;
  const project = useProjectStore((s) => s.project);
  const selectedObjectIds = useProjectStore((s) => s.selectedObjectIds);
  const updateObject = useProjectStore((s) => s.updateObject);
  const updateObjectData = useProjectStore((s) => s.updateObjectData);
  const loadProject = useProjectStore((s) => s.loadProject);
  const booleanPending = useProjectStore((s) => s.booleanPending);
  const setObjectsVisible = useProjectStore((s) => s.setObjectsVisible);
  const breakApart = useProjectStore((s) => s.breakApart);
  const assignImageMask = useProjectStore((s) => s.assignImageMask);
  const activeTool = useUiStore((s) => s.activeTool);
  const workspaceMode = useUiStore((s) => s.workspaceMode);
  const modifierPropertiesSession = useUiStore((s) => s.modifierPropertiesSession);

  const selectedObject = project?.objects.find((o) => o.id === selectedObjectIds[0]) ?? null;
  // Multi-selection: batch controls and contextual arrange/vector operations.
  if (selectedObjectIds.length >= 2) {
    const selectedObjects = project?.objects.filter((o) => selectedObjectIds.includes(o.id)) ?? [];

    // Compute mixed state
    const allVisible = selectedObjects.every((o) => o.visible);
    const noneVisible = selectedObjects.every((o) => !o.visible);
    const allBooleanCompatible = selectedObjects.length === selectedObjectIds.length
      && selectedObjects.every((object) => isBooleanCompatible(object, project?.objects ?? []));
    const canUseBoolean = selectedObjectIds.length >= 2 && allBooleanCompatible && !booleanPending;
    const reverseBooleanOrder = [
      selectedObjectIds[selectedObjectIds.length - 1],
      ...selectedObjectIds.slice(0, -1),
    ];
    const selectionContext = createSelectionContext(
      selectedObjectIds,
      project?.objects ?? [],
      false,
      [],
    );
    const canApplyImageMask = selectionContext.canUseAsImageMask
      && !selectionContext.imageMaskSelectionHasInvalidMasks;

    return (
      <div key={`${getDocumentGeneration()}:${selectedObjectIds.join(',')}`} className={cardClass} data-testid="properties-card">
      <div className={flowClass}>
        <TransformSection />
        <section className="flex flex-col gap-2" data-properties-primary>
          <div className="text-label text-bb-text-soft">{t('panels.properties.objects_selected', { count: selectedObjectIds.length })}</div>

          <SelectionLayerControl objects={selectedObjects} />

          {/* Batch controls: mixed when only some of the selection is visible. */}
          <Toggle
            label={t('panels.properties.visible')}
            checked={allVisible}
            indeterminate={!allVisible && !noneVisible}
            onChange={() => void setObjectsVisible(selectedObjectIds, !allVisible)}
            testId="batch-visible"
          />
          <div className={INSPECTOR_HELP_TEXT_CLASS}>
            {t('panels.properties.visibility_help', {
              defaultValue: 'Hidden objects are excluded from the job. Restore them in the Outliner.',
            })}
          </div>
        </section>

        <SelectionArrangeSection />

        {selectionContext.canUseAsImageMask && (
          <Section title={t('context_menu.use_as_image_mask')} testId="image-mask-section" className={sectionClass}>
            {selectionContext.imageMaskSelectionHasInvalidMasks && (
              <div className={INSPECTOR_HELP_TEXT_CLASS}>
                {t('context_menu.image_mask_requires_closed')}
              </div>
            )}
            <div className="grid grid-cols-2 gap-1.5">
              <Button
                wrap
                className="w-full"
                disabled={!canApplyImageMask}
                onClick={() => void assignImageMask(
                  selectionContext.imageMaskTargetId!,
                  selectionContext.imageMaskObjectIds,
                  MASK_KEEP_INSIDE,
                )}
              >
                {t('panels.raster_properties.keep_inside')}
              </Button>
              <Button
                wrap
                className="w-full"
                disabled={!canApplyImageMask}
                onClick={() => void assignImageMask(
                  selectionContext.imageMaskTargetId!,
                  selectionContext.imageMaskObjectIds,
                  MASK_KEEP_OUTSIDE,
                )}
              >
                {t('panels.raster_properties.keep_outside')}
              </Button>
            </div>
          </Section>
        )}

        {allBooleanCompatible && (
          <Section title={t('panels.properties.boolean_operations')} className={sectionClass}>
            <div className="grid grid-cols-5 gap-0.5">
              <IconButton
                icon={<UnionIcon size={BOOLEAN_ICON_SIZE} />}
                label={t('toolbars.modifiers.union')}
                onClick={() => void (selectedObjectIds.length === 2
                  ? useProjectStore.getState().booleanUnion(selectedObjectIds[0], selectedObjectIds[1])
                  : useProjectStore.getState().booleanUnionMany(selectedObjectIds))}
                disabled={!canUseBoolean}
                size={BOOLEAN_BUTTON_SIZE}
              />
              <IconButton
                icon={<SubtractIcon size={BOOLEAN_ICON_SIZE} />}
                label={`${t('toolbars.modifiers.subtract')} A − (B…)`}
                onClick={() => void (selectedObjectIds.length === 2
                  ? useProjectStore.getState().booleanSubtract(selectedObjectIds[0], selectedObjectIds[1])
                  : useProjectStore.getState().booleanSubtractMany(selectedObjectIds))}
                disabled={!canUseBoolean}
                size={BOOLEAN_BUTTON_SIZE}
              />
              <IconButton
                icon={<ReverseSubtractIcon size={BOOLEAN_ICON_SIZE} />}
                label={`${t('toolbars.modifiers.subtract')} B − (A…)`}
                onClick={() => void (selectedObjectIds.length === 2
                  ? useProjectStore.getState().booleanSubtract(selectedObjectIds[1], selectedObjectIds[0])
                  : useProjectStore.getState().booleanSubtractMany(reverseBooleanOrder))}
                disabled={!canUseBoolean}
                size={BOOLEAN_BUTTON_SIZE}
              />
              <IconButton
                icon={<IntersectIcon size={BOOLEAN_ICON_SIZE} />}
                label={t('toolbars.modifiers.intersect')}
                onClick={() => void (selectedObjectIds.length === 2
                  ? useProjectStore.getState().booleanIntersection(selectedObjectIds[0], selectedObjectIds[1])
                  : useProjectStore.getState().booleanIntersectionMany(selectedObjectIds))}
                disabled={!canUseBoolean}
                size={BOOLEAN_BUTTON_SIZE}
              />
              <IconButton
                icon={<ExcludeIcon size={BOOLEAN_ICON_SIZE} />}
                label={t('toolbars.modifiers.exclude')}
                onClick={() => void (selectedObjectIds.length === 2
                  ? useProjectStore.getState().booleanExclude(selectedObjectIds[0], selectedObjectIds[1])
                  : useProjectStore.getState().booleanExcludeMany(selectedObjectIds))}
                disabled={!canUseBoolean}
                size={BOOLEAN_BUTTON_SIZE}
              />
            </div>
          </Section>
        )}

        {activeTool === 'node' && <NodeEditingSection className={sectionClass} />}
        {activeTool === 'radius' && <RadiusPropertiesSection className={sectionClass} />}
        {activeTool === 'warp' && <WarpPropertiesSection className={sectionClass} />}
        {activeTool === 'tabs' && <TabPropertiesSection className={sectionClass} />}
        {activeTool === 'measure' && <MeasurementPropertiesSection className={sectionClass} />}
        <ModifierPropertiesSection className={sectionClass} />
      </div>
      </div>
    );
  }

  if (!selectedObject) {
    if (activeTool === 'measure') {
      return (
        <div className={cardClass} data-testid="measurement-tool-card">
          <div className={flowClass}>
            <MeasurementPropertiesSection className={toolCardSectionClass} />
          </div>
        </div>
      );
    }
    if (activeTool === 'node') {
      return (
        <div className={cardClass} data-testid="node-editing-card">
          <div className={flowClass}>
            <NodeEditingSection className={toolCardSectionClass} />
          </div>
        </div>
      );
    }
    if (activeTool === 'text') {
      return (
        <div className={cardClass} data-testid="text-defaults-card">
          <div className={flowClass}>
            <TextDefaultsSection className={toolCardSectionClass} />
          </div>
        </div>
      );
    }
    if (activeTool === 'radius') {
      return (
        <div className={cardClass} data-testid="radius-tool-card">
          <div className={flowClass}>
            <RadiusPropertiesSection className={toolCardSectionClass} />
          </div>
        </div>
      );
    }
    if (activeTool === 'warp') {
      return (
        <div className={cardClass} data-testid="warp-tool-card">
          <div className={flowClass}>
            <WarpPropertiesSection className={toolCardSectionClass} />
          </div>
        </div>
      );
    }
    if (activeTool === 'tabs') {
      return (
        <div className={cardClass} data-testid="tab-tool-card">
          <div className={flowClass}>
            <TabPropertiesSection className={toolCardSectionClass} />
          </div>
        </div>
      );
    }
    if (modifierPropertiesSession) {
      return (
        <div className={cardClass} data-testid="modifier-properties-card">
          <div className={flowClass}>
            <ModifierPropertiesSection className={toolCardSectionClass} />
          </div>
        </div>
      );
    }
    return (
      <div className="m-2">
        <EmptyState title={t('panels.properties.nothing_selected')} />
      </div>
    );
  }

  const canConvertToPath =
    selectedObject.data?.type === 'shape' ||
    selectedObject.data?.type === 'text' ||
    selectedObject.data?.type === 'polygon' ||
    selectedObject.data?.type === 'star';

  // Corner radius: only for rectangle shapes
  const isRectangleShape = selectedObject.data?.type === 'shape' && selectedObject.data.kind === 'rectangle';
  const isEllipseShape = selectedObject.data?.type === 'shape' && selectedObject.data.kind === 'ellipse';
  const isTextObject = selectedObject.data?.type === 'text';
  const isPolygonShape = selectedObject.data?.type === 'polygon';
  const isStarShape = selectedObject.data?.type === 'star';
  const polygonData = isPolygonShape ? selectedObject.data as Extract<typeof selectedObject.data, { type: 'polygon' }> : null;
  const starData = isStarShape ? selectedObject.data as Extract<typeof selectedObject.data, { type: 'star' }> : null;
  const powerScalePercent = Math.round((selectedObject.power_scale ?? 1) * 100);
  const isVectorObject = isEffectiveVector(selectedObject, project?.objects ?? []);

  return (
    <div key={`${getDocumentGeneration()}:${selectedObjectIds.join(',')}`} className={cardClass} data-testid="properties-card">
    <div className={flowClass}>
      <TransformSection />
      <section className="flex flex-col gap-2" data-properties-primary>
      <TextInput
        key={selectedObject.id}
        commitOnBlur
        label={t('panels.properties.name')}
        value={selectedObject.name}
        onChange={(name) => updateObject(selectedObject.id, { name })}
      />
      <SelectionLayerControl objects={[selectedObject]} />
      {/* A switch with a constant name, as on the layer card. */}
      <label className="flex min-h-bb-control cursor-pointer items-center justify-between gap-3 text-label">
        <span className="text-bb-text-muted">{t('panels.layers.header.show')}</span>
        <ToggleSwitch
          role="switch"
          active={selectedObject.visible !== false}
          aria-label={t('panels.layers.header.show')}
          describedBy={visibilityHelpId}
          onClick={() => void setObjectsVisible([selectedObject.id], selectedObject.visible === false)}
          testId="object-show-toggle"
        />
      </label>
      <div id={visibilityHelpId} className={`-mt-1.5 ${INSPECTOR_HELP_TEXT_CLASS}`} data-property-helper data-testid="object-visibility-help">
        {t('panels.properties.visibility_help', {
          defaultValue: 'Hidden objects are excluded from the job. Restore them in the Outliner.',
        })}
      </div>
      <PowerScaleInput
        key={selectedObject.id}
        percent={powerScalePercent}
        onCommit={(percent) => updateObject(selectedObject.id, { power_scale: percent / 100 })}
      />
      <div className={`-mt-1.5 ${INSPECTOR_HELP_TEXT_CLASS}`} data-property-helper>
        {t('panels.properties.power_scale_help', {
          defaultValue: 'Multiplies this object’s layer power without changing the layer.',
        })}
      </div>

      <NumberInput commit="blur"
        label={t('panels.properties.cut_priority')}
        value={selectedObject.priority ?? 0}
        onChange={(v) => updateObject(selectedObject.id, { priority: v })}
        step={1}
        min={-99}
        max={99}
      />
      <div className={`-mt-1.5 ${INSPECTOR_HELP_TEXT_CLASS}`} data-property-helper>
        {t('panels.properties.cut_priority_help', {
          defaultValue: 'Lower values run earlier when Priority optimization is enabled.',
        })}
      </div>
      </section>

      <SelectionArrangeSection />

      {isVectorObject && (
        <Section title={t('panels.sub_layer_stack.vector')} testId="vector-actions-section" className={sectionClass}>
          <div className="flex gap-0.5">
            <IconButton
              size={VECTOR_BUTTON_SIZE}
              icon={<Split size={16} />}
              label={t('menus.arrange.break_apart')}
              disabled={workspaceMode !== 'design' || selectedObject.locked}
              onClick={() => void breakApart(selectedObject.id)}
            />
          </div>
        </Section>
      )}

      {isTextObject && selectedObject.data.type === 'text' && (
        <TextPropertiesPanel objectId={selectedObject.id} data={selectedObject.data} />
      )}

      {(isRectangleShape || isEllipseShape || isPolygonShape || isStarShape) && (
        <Section title={t('panels.properties.shape')} className={sectionClass}>
          {isRectangleShape && selectedObject.data.type === 'shape' && (
            <NumberInput commit="blur"
              label={t('panels.properties.corner_radius')}
              value={selectedObject.data.corner_radius}
              onChange={(value) => {
                if (selectedObject.data.type === 'shape') {
                  updateObjectData(selectedObject.id, { ...selectedObject.data, corner_radius: value });
                }
              }}
              step={0.5}
            />
          )}
          {polygonData && (
            <NumberInput commit="blur"
              label={t('panels.properties.sides')}
              value={polygonData.sides}
              onChange={(sides) => updateObjectData(selectedObject.id, { ...polygonData, sides: Math.max(3, Math.round(sides)) })}
              step={1}
              min={3}
            />
          )}
          {starData && (
            <>
              <NumberInput commit="blur"
                label={t('panels.properties.points')}
                value={starData.points}
                onChange={(points) => updateObjectData(selectedObject.id, {
                  ...starData,
                  points: Math.max(3, Math.round(points)),
                  corner_radii: [],
                })}
                step={1}
                min={3}
              />
              <NumberInput commit="blur"
                label={t('panels.properties.bulge')}
                value={starData.bulge}
                onChange={(bulge) => updateObjectData(selectedObject.id, { ...starData, bulge })}
                step={0.01}
                min={0}
                max={1}
              />
              <NumberInput commit="blur"
                label={t('panels.properties.ratio')}
                value={starData.ratio}
                onChange={(ratio) => updateObjectData(selectedObject.id, { ...starData, ratio })}
                step={0.01}
                min={0.05}
                max={0.95}
              />
              <Toggle
                label={t('panels.properties.dual_radius')}
                checked={starData.dual_radius}
                onChange={(checked) => updateObjectData(selectedObject.id, {
                  ...starData,
                  dual_radius: checked,
                  ratio2: checked ? (starData.ratio2 ?? 0.7) : null,
                  corner_radii: [],
                })}
              />
              {starData.dual_radius && (
                <NumberInput commit="blur"
                  label={t('panels.properties.ratio_2')}
                  value={starData.ratio2 ?? 0.7}
                  onChange={(ratio2) => updateObjectData(selectedObject.id, { ...starData, ratio2 })}
                  step={0.01}
                  min={0.05}
                  max={1}
                />
              )}
            </>
          )}
        </Section>
      )}

      {selectedObject.data?.type === 'raster_image' && (
        <RasterPropertiesPanel
          objectId={selectedObject.id}
          data={selectedObject.data}
        />
      )}

      {canConvertToPath && (
        <Tooltip label={isTextObject ? t('panels.text_properties.convert_hint') : ''}>
          <Button
            wrap centered
            onClick={() => {
              vectorService
                .convertToPath(selectedObject.id)
                .then(() => {
                  loadProject({ invalidatePreview: true });
                  useNotificationStore.getState().push(t('panels.properties.converted_to_path'), TOAST_SUCCESS);
                })
                .catch((err) => {
                  useNotificationStore.getState().push(wrapBackendError(String(err)), TOAST_ERROR);
                });
            }}
          >
            {t('panels.properties.convert_to_path')}
          </Button>
        </Tooltip>
      )}

      {activeTool === 'node' && <NodeEditingSection className={sectionClass} />}
      {activeTool === 'radius' && <RadiusPropertiesSection className={sectionClass} />}
      {activeTool === 'warp' && <WarpPropertiesSection className={sectionClass} />}
      {activeTool === 'tabs' && <TabPropertiesSection className={sectionClass} />}
      {activeTool === 'measure' && <MeasurementPropertiesSection className={sectionClass} />}
      <ModifierPropertiesSection className={sectionClass} />
    </div>
    </div>
  );
}

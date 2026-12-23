import { useState } from 'react';
import { LineSegments, Trash2 } from '../../icons';
import { useTranslation } from 'react-i18next';
import { useAppStore } from '../../stores/appStore';
import { useProjectStore } from '../../stores/projectStore';
import { defaultVectorSettings } from '../../types/cutEntryDefaults';
import type { AutoTabMode } from '../../types/project';
import { displayToMm, labelWithUnit, lengthStep, lengthUnitLabel, mmToDisplay, roundDisplayLength } from '../../utils/lengthUnits';
import { Button } from '../shared/Button';
import { NumberInput } from '../shared/NumberInput';
import { SegmentedControl } from '../shared/SegmentedControl';
import { Toggle } from '../shared/Toggle';
import { ToolButton } from '../shared/ToolButton';
import { ContextualToolSection } from './ContextualToolSection';

type AutoModeKind = 'count' | 'spacing';
const AUTO_TAB_COUNT_MODE = 'count' as const;
const AUTO_TAB_SPACING_MODE = 'spacing' as const;
const AUTO_TAB_MODE_COUNT_TEST_ID = 'auto-tabs-mode-count';
const AUTO_TAB_MODE_SPACING_TEST_ID = 'auto-tabs-mode-spacing';

export function TabPropertiesSection({ className }: { className?: string }) {
  const { t } = useTranslation();
  const settings = useAppStore((state) => state.settings);
  const project = useProjectStore((state) => state.project);
  const selectedObjectIds = useProjectStore((state) => state.selectedObjectIds);
  const selectedLayerId = useProjectStore((state) => state.selectedLayerId);
  const updateCutEntry = useProjectStore((state) => state.updateCutEntry);
  const clearTabs = useProjectStore((state) => state.clearTabs);
  const autoPlaceTabs = useProjectStore((state) => state.autoPlaceTabs);
  const clearObjectTabs = useProjectStore((state) => state.clearObjectTabs);
  const [clearing, setClearing] = useState(false);
  const [applying, setApplying] = useState(false);
  const [autoMode, setAutoMode] = useState<AutoModeKind>(AUTO_TAB_COUNT_MODE);
  const [autoCount, setAutoCount] = useState(4);
  const [autoSpacingMm, setAutoSpacingMm] = useState(50);
  const [avoidCorners, setAvoidCorners] = useState(true);

  const selectedObjects = selectedObjectIds
    .map((id) => project?.objects.find((object) => object.id === id) ?? null)
    .filter((object): object is NonNullable<typeof object> => object !== null);
  const selectedObject = selectedObjects.length === 1 ? selectedObjects[0] : null;
  const hasSelection = selectedObjects.length > 0;
  const layerId = selectedObjects[0]?.layer_id ?? selectedLayerId;
  const layer = project?.layers.find((candidate) => candidate.id === layerId) ?? null;
  const vectorEntry = layer?.entries.find((entry) => (
    entry.operation === 'line'
    || entry.operation === 'cut'
    || entry.operation === 'score'
    || entry.operation === 'offset_fill'
  )) ?? null;
  const vectorSettings = vectorEntry?.vector_settings ?? defaultVectorSettings();
  // Match the service's recursive leaf selection, including a group
  // selected together with one of its descendants.
  const byId = new Map(project?.objects.map(object => [object.id, object]));
  const pending = [...selectedObjectIds];
  const visited = new Set<string>();
  let tabCount = 0;
  while (pending.length) {
    const id = pending.pop()!;
    if (visited.has(id)) continue;
    visited.add(id);
    const object = byId.get(id);
    if (object?.data.type === 'group') pending.push(...object.data.children);
    else tabCount += object?.tabs?.length ?? 0;
  }
  const displayUnit = settings?.display_unit === 'inches' ? 'inches' : 'mm';
  const widthMm = vectorSettings.tab_width_mm ?? 3;
  const clearLabel = t('dialog.hotkey_editor.clear');

  const updateWidth = (displayValue: number) => {
    if (!layer || !vectorEntry) return;
    const nextWidthMm = Math.max(0.1, displayToMm(displayValue, displayUnit));
    void updateCutEntry(layer.id, vectorEntry.id, {
      vector_settings: {
        ...vectorSettings,
        tab_width_mm: nextWidthMm,
      },
    });
  };

  const applyAutoTabs = async () => {
    if (!hasSelection || applying) return;
    setApplying(true);
    try {
      const mode: AutoTabMode = autoMode === AUTO_TAB_COUNT_MODE
        ? { kind: 'fixed_count', count: Math.min(64, Math.max(1, Math.round(autoCount))) }
        : { kind: 'even_spacing', spacing_mm: Math.min(500, Math.max(2, autoSpacingMm)) };
      await autoPlaceTabs(selectedObjectIds, mode, avoidCorners);
    } finally {
      setApplying(false);
    }
  };

  const clearPlacedTabs = async () => {
    if (!hasSelection || tabCount === 0 || clearing) return;
    setClearing(true);
    try {
      if (selectedObject && selectedObject.data.type !== 'group') {
        await clearTabs(selectedObject.id);
      } else {
        await clearObjectTabs(selectedObjectIds);
      }
    } finally {
      setClearing(false);
    }
  };

  return (
    <ContextualToolSection
      help={t('status.tool_hint.tabs')}
      title={t('toolbars.creation.tabs')}
      icon={<LineSegments size={16} />}
      testId="tab-properties-section"
      className={className}
    >
      <NumberInput commit="blur"
        label={labelWithUnit(t('panels.properties.width'), lengthUnitLabel(displayUnit))}
        value={roundDisplayLength(mmToDisplay(widthMm, displayUnit), displayUnit)}
        onChange={updateWidth}
        min={mmToDisplay(0.1, displayUnit)}
        max={mmToDisplay(100, displayUnit)}
        step={lengthStep(displayUnit, 0.5, 0.01)}
        disabled={!vectorEntry}
      />

      <div className="flex flex-col gap-2 border-t border-bb-border pt-2" data-testid="auto-place-tabs-controls">
        <span className="text-label font-medium text-bb-text-soft">
          {t('panels.properties.auto_place_tabs')}
        </span>
        <SegmentedControl
          label={t('panels.properties.auto_tabs_mode')}
          value={autoMode}
          onChange={setAutoMode}
          options={[
            { value: AUTO_TAB_COUNT_MODE, label: t('panels.properties.auto_tabs_count'), testId: AUTO_TAB_MODE_COUNT_TEST_ID },
            { value: AUTO_TAB_SPACING_MODE, label: t('panels.properties.auto_tabs_spacing'), testId: AUTO_TAB_MODE_SPACING_TEST_ID },
          ]}
        />
        {autoMode === AUTO_TAB_COUNT_MODE ? (
          <NumberInput
            label={t('panels.properties.auto_tabs_count')}
            value={autoCount}
            onChange={(value) => setAutoCount(Math.min(64, Math.max(1, Math.round(value))))}
            min={1}
            max={64}
            step={1}
            disabled={!hasSelection}
            testId="auto-tabs-count-input"
          />
        ) : (
          <NumberInput commit="blur"
            label={labelWithUnit(t('panels.properties.auto_tabs_spacing'), lengthUnitLabel(displayUnit))}
            value={roundDisplayLength(mmToDisplay(autoSpacingMm, displayUnit), displayUnit)}
            onChange={(value) => setAutoSpacingMm(Math.min(500, Math.max(2, displayToMm(value, displayUnit))))}
            min={mmToDisplay(2, displayUnit)}
            max={mmToDisplay(500, displayUnit)}
            step={lengthStep(displayUnit, 5, 0.25)}
            disabled={!hasSelection}
            testId="auto-tabs-spacing-input"
          />
        )}
        <Toggle
          label={t('panels.properties.auto_tabs_avoid_corners')}
          checked={avoidCorners}
          onChange={setAvoidCorners}
          disabled={!hasSelection}
        />
        <Button
          tone="primary"
          disabled={!hasSelection || applying}
          onClick={() => void applyAutoTabs()}
          data-testid="auto-tabs-apply"
        >
          {t('common.apply')}
        </Button>
      </div>

      <div className="flex items-center justify-between gap-2 border-t border-bb-border pt-2">
        <span className="min-w-0 text-label text-bb-text-soft">
          {hasSelection
            ? <>{t('toolbars.creation.tabs')}: {tabCount}</>
            : t('panels.properties.nothing_selected')}
        </span>
        <ToolButton label={clearLabel}
          icon={<Trash2 size={16} aria-hidden />}
          busy={clearing}
          disabled={!hasSelection || tabCount === 0}
          onClick={() => void clearPlacedTabs()}
        />
      </div>
    </ContextualToolSection>
  );
}

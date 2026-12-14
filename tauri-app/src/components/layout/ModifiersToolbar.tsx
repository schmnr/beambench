import { useTranslation } from 'react-i18next';
import { useProjectStore } from '../../stores/projectStore';
import { useUiStore } from '../../stores/uiStore';
import { saveSettingsOrNotify } from '../../services/settingsSaveFailure';
import {
  effectiveTransformLocks,
  isTransformLocked,
  notifyTransformLocked,
  notifyObjectLocked,
} from '../../utils/transformLocks';
import { IconButton } from '../shared/IconButton';
import { CopySimple, DotsNine, CirclesThree, Flag, TriangleRight } from '../../icons';
import { resolveEffectiveData, isEffectiveVector } from '../../commands/selectionContext';
import { RailDivider } from './CreationToolbar';

/** Rail glyphs are 16 px outline (mockup rail, "Outline when small"). */
const ICON_SIZE = 16;
const RAIL_BUTTON_SIZE = 'rail' as const;
const TOOL_SELECT = 'select' as const;
const TOOL_RADIUS = 'radius' as const;
const MODIFIER_OFFSET = 'offset' as const;
const MODIFIER_GRID_ARRAY = 'grid_array' as const;
const MODIFIER_CIRCULAR_ARRAY = 'circular_array' as const;

export function ModifiersToolbar() {
  const { t } = useTranslation();
  const project = useProjectStore((s) => s.project);
  const selectedObjectIds = useProjectStore((s) => s.selectedObjectIds);

  const activeTool = useUiStore((s) => s.activeTool);
  const modifierPropertiesSession = useUiStore((s) => s.modifierPropertiesSession);

  const selCount = selectedObjectIds.length;
  const selectedObjects = project?.objects.filter((o) => selectedObjectIds.includes(o.id)) ?? [];
  const anyLocked = selectedObjects.some((o) => o.locked);
  const hasSel = selCount > 0 && !anyLocked;
  const hasOne = selCount === 1 && !anyLocked;
  const hasVector = hasOne && selectedObjects[0] &&
    isEffectiveVector(selectedObjects[0], project?.objects ?? []);
  const resolvedData = hasOne && selectedObjects[0]
    ? resolveEffectiveData(selectedObjects[0], project?.objects ?? [])
    : null;
  const isBulgedStar = resolvedData?.type === 'star' &&
    (resolvedData as Extract<typeof resolvedData, { type: 'star' }>).bulge > 0;
  const hasRadius = hasVector && !isBulgedStar;

  const guardLock = (): boolean => {
    if (anyLocked) { notifyObjectLocked(); return true; }
    const locks = effectiveTransformLocks(selectedObjects);
    if (isTransformLocked(locks, 'position')) { notifyTransformLocked('position'); return true; }
    return false;
  };

  const toggleModifierProperties = (kind: 'offset' | 'grid_array' | 'circular_array') => {
    const ui = useUiStore.getState();
    if (modifierPropertiesSession?.kind === kind) {
      ui.closeModifierProperties();
      return;
    }
    if (!guardLock()) ui.openModifierProperties(kind, selectedObjectIds);
  };

  return (
    <div className="no-select flex w-16 flex-col items-center gap-0.5 bg-bb-panel py-1.5 [&:not(:first-child)]:pt-0">
      {/* Hairline between the tool rail and this one; hidden when this rail is shown alone. */}
      <div className="hidden [:not(:first-child)>&]:block">
        <RailDivider />
      </div>
      <IconButton
        icon={<CopySimple size={ICON_SIZE} />}
        label={t('toolbars.modifiers.offset')}
        onClick={() => toggleModifierProperties(MODIFIER_OFFSET)}
        disabled={!hasSel}
        pressed={modifierPropertiesSession?.kind === 'offset'}
        size={RAIL_BUTTON_SIZE}
      />
      <RailDivider />
      <IconButton
        icon={<DotsNine size={ICON_SIZE} />}
        label={t('toolbars.modifiers.grid_array')}
        onClick={() => toggleModifierProperties(MODIFIER_GRID_ARRAY)}
        disabled={!hasSel}
        pressed={modifierPropertiesSession?.kind === 'grid_array'}
        size={RAIL_BUTTON_SIZE}
      />
      <IconButton
        icon={<CirclesThree size={ICON_SIZE} />}
        label={t('toolbars.modifiers.circular_array')}
        onClick={() => toggleModifierProperties(MODIFIER_CIRCULAR_ARRAY)}
        disabled={!hasSel}
        pressed={modifierPropertiesSession?.kind === 'circular_array'}
        size={RAIL_BUTTON_SIZE}
      />
      <RailDivider />
      <IconButton
        icon={<Flag size={ICON_SIZE} />}
        label={t('toolbars.modifiers.set_start_point')}
        onClick={() => {
          if (!hasVector || guardLock()) return;
          useUiStore.getState().setPendingStartPoint(selectedObjectIds[0]);
        }}
        disabled={!hasVector}
        size={RAIL_BUTTON_SIZE}
      />
      <IconButton
        icon={<TriangleRight size={ICON_SIZE} />}
        label={t('toolbars.modifiers.radius_tool')}
        onClick={() => {
          if (!hasRadius || guardLock()) return;
          const { activeTool: at, setActiveTool } = useUiStore.getState();
          if (at === TOOL_RADIUS) {
            // Persist before deactivating
            const rv = useUiStore.getState().radiusToolValue;
            if (rv !== null) {
              saveSettingsOrNotify({ last_radius_mm: rv });
            }
            setActiveTool(TOOL_SELECT);
          } else {
            setActiveTool(TOOL_RADIUS);
          }
        }}
        disabled={!hasRadius}
        pressed={activeTool === TOOL_RADIUS}
        size={RAIL_BUTTON_SIZE}
      />
    </div>
  );
}

import { useCallback } from 'react';
import { useTranslation } from 'react-i18next';
import { useUiStore, type ToolType } from '../../stores/uiStore';
import { APP_COMMANDS } from '../../commands/appCommandIds';
import { IconButton } from '../shared/IconButton';
import { ToolbarSubmenuButton, type SubmenuItem } from '../shared/ToolbarSubmenuButton';
import {
  MousePointer2, Square, Circle,
  Pentagon, Star, Type, ScissorsLineDashed,
  Ruler, PenTool as PenToolIcon,
  Triangle, Hexagon, Octagon,
  LayoutGrid, BezierCurve, LineSegments, WaveSine, DualStar,
} from '../../icons';

import type { PolygonTool } from '../../canvas/tools/PolygonTool';
import type { StarTool } from '../../canvas/tools/StarTool';

/** Rail glyphs are 16 px outline (mockup rail, "Outline when small"). */
const ICON_SIZE = 16;
/** Marks the library launcher glyph for tests. */
const LIBRARY_ICON = 'library';

const SHAPE_ITEM_DEFS: Array<Omit<SubmenuItem, 'label'> & { labelKey: string }> = [
  { id: 'rect', icon: <Square size={ICON_SIZE} />, labelKey: 'toolbars.creation.rectangle', commandId: APP_COMMANDS.TOOLS_RECTANGLE },
  { id: 'ellipse', icon: <Circle size={ICON_SIZE} />, labelKey: 'toolbars.creation.ellipse', commandId: APP_COMMANDS.TOOLS_ELLIPSE },
  { id: 'triangle', icon: <Triangle size={ICON_SIZE} />, labelKey: 'toolbars.creation.triangle', commandId: APP_COMMANDS.TOOLS_TRIANGLE },
  { id: 'pentagon', icon: <Pentagon size={ICON_SIZE} />, labelKey: 'toolbars.creation.pentagon', commandId: APP_COMMANDS.TOOLS_PENTAGON },
  { id: 'polygon', icon: <Hexagon size={ICON_SIZE} />, labelKey: 'toolbars.creation.polygon', commandId: APP_COMMANDS.TOOLS_POLYGON },
  { id: 'octagon', icon: <Octagon size={ICON_SIZE} />, labelKey: 'toolbars.creation.octagon', commandId: APP_COMMANDS.TOOLS_OCTAGON },
  { id: 'star', icon: <Star size={ICON_SIZE} />, labelKey: 'toolbars.creation.star', commandId: APP_COMMANDS.TOOLS_STAR },
  { id: 'dual_star', icon: <DualStar size={ICON_SIZE} />, labelKey: 'toolbars.creation.dual_star', commandId: APP_COMMANDS.TOOLS_DUAL_STAR },
];

const TOOL_SELECT = 'select' as const;
const TOOL_LINE = 'line' as const;
const TOOL_TEXT = 'text' as const;
const TOOL_NODE = 'node' as const;
const TOOL_TRIM = 'trim' as const;
const TOOL_TABS = 'tabs' as const;
const TOOL_WARP = 'warp' as const;
const TOOL_MEASURE = 'measure' as const;
const RAIL_BUTTON_SIZE = 'rail' as const;

// Map sub-tool ID → ToolType that should be activated
const SHAPE_TOOL_MAP: Record<string, ToolType> = {
  rect: 'rect',
  ellipse: 'ellipse',
  triangle: 'polygon',
  pentagon: 'polygon',
  polygon: 'polygon',
  octagon: 'polygon',
  star: 'star',
  dual_star: 'star',
};

// Map polygon-preset sub-tool IDs to their side count
const POLYGON_SIDES: Record<string, number> = {
  triangle: 3,
  pentagon: 5,
  polygon: 6,
  octagon: 8,
};

// Access TOOL_INSTANCES from Canvas for configuring polygon sides / star dualRadius.
// We import lazily to avoid circular deps — the instances are singletons.
let toolInstancesRef: Record<string, unknown> | null = null;
export function getToolInstances(): Record<string, unknown> {
  if (!toolInstancesRef) {
    // Populated on first call from Canvas.tsx via the exported setter
    throw new Error('TOOL_INSTANCES not registered');
  }
  return toolInstancesRef;
}
export function registerToolInstances(instances: Record<string, unknown>): void {
  toolInstancesRef = instances;
}


/** Rail divider (mockup rail `hr`): a 24 px hairline. */
export function RailDivider() {
  return <div role="separator" className="my-[5px] h-px w-6 bg-bb-border" />;
}

export function CreationToolbar() {
  const { t } = useTranslation();
  const activeTool = useUiStore((s) => s.activeTool);
  const libraryDrawerOpen = useUiStore((s) => s.libraryDrawerOpen);
  const toggleLibraryDrawer = useUiStore((s) => s.toggleLibraryDrawer);
  const setActiveTool = useUiStore((s) => s.setActiveTool);
  const lastShapeSubTool = useUiStore((s) => s.lastShapeSubTool);
  const setLastShapeSubTool = useUiStore((s) => s.setLastShapeSubTool);

  // Determine if any shape tool is currently active (for highlight)
  const shapeToolTypes: ToolType[] = ['rect', 'ellipse', 'polygon', 'star'];
  const isShapeActive = shapeToolTypes.includes(activeTool);
  const shapeItems = SHAPE_ITEM_DEFS.map((item) => ({
    id: item.id,
    icon: item.icon,
    label: t(item.labelKey),
    commandId: item.commandId,
  }));

  const handleShapeSelect = useCallback(
    (subToolId: string) => {
      setLastShapeSubTool(subToolId);

      const toolType = SHAPE_TOOL_MAP[subToolId] ?? 'rect';

      // Configure polygon sides for presets
      if (POLYGON_SIDES[subToolId] !== undefined) {
        try {
          const instances = getToolInstances();
          const polygonTool = instances.polygon as PolygonTool;
          polygonTool.sides = POLYGON_SIDES[subToolId];
        } catch {
          // Tool instances not yet registered — will use default sides
        }
      }

      // Configure star dual-radius
      if (subToolId === 'dual_star' || subToolId === 'star') {
        try {
          const instances = getToolInstances();
          const starTool = instances.star as StarTool;
          starTool.dualRadius = subToolId === 'dual_star';
        } catch {
          // Tool instances not yet registered
        }
      }

      setActiveTool(toolType);
    },
    [setActiveTool, setLastShapeSubTool],
  );

  return (
    <div className="no-select flex w-16 flex-col items-center gap-0.5 bg-bb-panel py-1.5">
      {/* Library drawer launcher (Art / Materials) */}
      <IconButton
        icon={<LayoutGrid size={ICON_SIZE} data-icon={LIBRARY_ICON} />}
        label={t('panels.library.title')}
        onClick={toggleLibraryDrawer}
        pressed={libraryDrawerOpen}
        size={RAIL_BUTTON_SIZE}
      />
      <RailDivider />

      {/* Select */}
      <IconButton
        icon={<MousePointer2 size={ICON_SIZE} />}
        label={t('toolbars.creation.select')}
        onClick={() => setActiveTool(TOOL_SELECT)}
        pressed={activeTool === TOOL_SELECT}
        commandId={APP_COMMANDS.TOOLS_SELECT}
        size={RAIL_BUTTON_SIZE}
      />
      <RailDivider />

      {/* Draw (Pen) */}
      <IconButton
        icon={<PenToolIcon size={ICON_SIZE} />}
        label={t('toolbars.creation.draw')}
        onClick={() => setActiveTool(TOOL_LINE)}
        pressed={activeTool === TOOL_LINE}
        commandId={APP_COMMANDS.TOOLS_LINE}
        size={RAIL_BUTTON_SIZE}
      />

      {/* Shapes submenu */}
      <ToolbarSubmenuButton
        items={shapeItems}
        activeItemId={lastShapeSubTool}
        onSelect={handleShapeSelect}
        isToolActive={isShapeActive}
        size={RAIL_BUTTON_SIZE}
      />

      {/* Text */}
      <IconButton
        icon={<Type size={ICON_SIZE} />}
        label={t('toolbars.creation.text')}
        onClick={() => setActiveTool(TOOL_TEXT)}
        pressed={activeTool === TOOL_TEXT}
        commandId={APP_COMMANDS.TOOLS_TEXT}
        size={RAIL_BUTTON_SIZE}
      />

      <RailDivider />

      {/* Node Edit / Trim / Tabs */}
      <IconButton
        icon={<BezierCurve size={ICON_SIZE} />}
        label={t('toolbars.creation.node_edit')}
        onClick={() => setActiveTool(TOOL_NODE)}
        pressed={activeTool === TOOL_NODE}
        commandId={APP_COMMANDS.TOOLS_NODE}
        size={RAIL_BUTTON_SIZE}
      />
      <IconButton
        icon={<ScissorsLineDashed size={ICON_SIZE} />}
        label={t('toolbars.creation.trim')}
        onClick={() => setActiveTool(TOOL_TRIM)}
        pressed={activeTool === TOOL_TRIM}
        commandId={APP_COMMANDS.TOOLS_TRIM}
        size={RAIL_BUTTON_SIZE}
      />
      <IconButton
        icon={<LineSegments size={ICON_SIZE} />}
        label={t('toolbars.creation.tabs')}
        onClick={() => setActiveTool(TOOL_TABS)}
        pressed={activeTool === TOOL_TABS}
        commandId={APP_COMMANDS.TOOLS_TABS}
        size={RAIL_BUTTON_SIZE}
      />
      <IconButton
        icon={<WaveSine size={ICON_SIZE} />}
        label={t('warp_tool.title')}
        onClick={() => setActiveTool(TOOL_WARP)}
        pressed={activeTool === TOOL_WARP}
        size={RAIL_BUTTON_SIZE}
      />

      <RailDivider />

      {/* Measure */}
      <IconButton
        icon={<Ruler size={ICON_SIZE} />}
        label={t('toolbars.creation.measure')}
        onClick={() => setActiveTool(TOOL_MEASURE)}
        pressed={activeTool === TOOL_MEASURE}
        commandId={APP_COMMANDS.TOOLS_MEASURE}
        size={RAIL_BUTTON_SIZE}
      />
    </div>
  );
}

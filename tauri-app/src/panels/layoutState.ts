import type { PanelColumnSide, PhysicalDockZone } from './panelRegistry';
import { getDefaultLayout } from './panelRegistry';

export interface ZoneState {
  panelIds: string[];
  activeTab: string;
}

export interface FloatingPanelState {
  panelId: string;
  x: number;
  y: number;
  width: number;
  height: number;
  zIndex: number;
  originZone?: string;
  originIndex?: number;
}

export type PanelWorkspaceMode = 'design' | 'run';
export type DockSide = PanelColumnSide | 'bottom';
export type ColumnSplitRatios = [number, number, number];
export type WorkspaceColumnRatios = Record<PanelColumnSide, ColumnSplitRatios>;

export interface WorkspacePanelLayout {
  zones: Record<PhysicalDockZone, ZoneState>;
  hiddenPanelIds: string[];
  floatingPanels: FloatingPanelState[];
  upperSplitRatio: number;
  columnRatios: WorkspaceColumnRatios;
  rightPanelWidth: number;
  leftPanelWidth: number;
  bottomPanelHeight: number;
}

export interface PanelLayoutState {
  layoutVersion: number;
  zones: Record<PhysicalDockZone, ZoneState>;
  hiddenPanelIds: string[];
  floatingPanels: FloatingPanelState[];
  upperSplitRatio: number;   // 0-1; 1 collapses the lower Design dock
  runZones: Record<PhysicalDockZone, ZoneState>;
  runHiddenPanelIds: string[];
  runFloatingPanels: FloatingPanelState[];
  runUpperSplitRatio: number;
  columnRatios: WorkspaceColumnRatios;
  runColumnRatios: WorkspaceColumnRatios;
  rightPanelWidth: number;   // px; 0 closes the side
  leftPanelWidth: number;
  bottomPanelHeight: number;
  runRightPanelWidth: number;
  runLeftPanelWidth: number;
  runBottomPanelHeight: number;
  sidePanelsVisible: boolean; // global side-panel collapsed/expanded state
  toolbarVisibility: ToolbarVisibility;
}

export function getWorkspacePanelLayout(
  layout: PanelLayoutState,
  workspace: PanelWorkspaceMode,
): WorkspacePanelLayout {
  return workspace === 'run'
    ? {
        zones: layout.runZones,
        hiddenPanelIds: layout.runHiddenPanelIds,
        floatingPanels: layout.runFloatingPanels,
        upperSplitRatio: layout.runUpperSplitRatio,
        columnRatios: layout.runColumnRatios,
        rightPanelWidth: layout.runRightPanelWidth,
        leftPanelWidth: layout.runLeftPanelWidth,
        bottomPanelHeight: layout.runBottomPanelHeight,
      }
    : {
        zones: layout.zones,
        hiddenPanelIds: layout.hiddenPanelIds,
        floatingPanels: layout.floatingPanels,
        upperSplitRatio: layout.upperSplitRatio,
        columnRatios: layout.columnRatios,
        rightPanelWidth: layout.rightPanelWidth,
        leftPanelWidth: layout.leftPanelWidth,
        bottomPanelHeight: layout.bottomPanelHeight,
      };
}

export function setWorkspacePanelLayout(
  layout: PanelLayoutState,
  workspace: PanelWorkspaceMode,
  next: WorkspacePanelLayout,
): PanelLayoutState {
  return workspace === 'run'
    ? {
        ...layout,
        runZones: next.zones,
        runHiddenPanelIds: next.hiddenPanelIds,
        runFloatingPanels: next.floatingPanels,
        runUpperSplitRatio: next.upperSplitRatio,
        runColumnRatios: next.columnRatios,
        runRightPanelWidth: next.rightPanelWidth,
        runLeftPanelWidth: next.leftPanelWidth,
        runBottomPanelHeight: next.bottomPanelHeight,
      }
    : {
        ...layout,
        zones: next.zones,
        hiddenPanelIds: next.hiddenPanelIds,
        floatingPanels: next.floatingPanels,
        upperSplitRatio: next.upperSplitRatio,
        columnRatios: next.columnRatios,
        rightPanelWidth: next.rightPanelWidth,
        leftPanelWidth: next.leftPanelWidth,
        bottomPanelHeight: next.bottomPanelHeight,
      };
}

/** What a closed side opens to. */
export function getOpenDockSize(workspace: PanelWorkspaceMode, side: DockSide): number {
  if (side === 'bottom') return DEFAULT_OPEN_BOTTOM_DOCK_HEIGHT;
  if (side === 'right') return DEFAULT_RIGHT_PANEL_WIDTH;
  return workspace === 'run' ? DEFAULT_RUN_LEFT_PANEL_WIDTH : DEFAULT_LEFT_PANEL_WIDTH;
}

/**
 * Run's size for a side saved while Design and Run shared one. Closing a side
 * that was empty in Design also hid Run's panels there, so those come back.
 */
export function getRunSizeFromShared(
  shared: number,
  side: DockSide,
  shownInDesign: boolean,
  shownInRun: boolean,
): number {
  if (shared <= 0 && shownInRun && !shownInDesign) return getOpenDockSize('run', side);
  // Run always showed the untouched default left side wider.
  if (side === 'left' && shared === DEFAULT_LEFT_PANEL_WIDTH) return DEFAULT_RUN_LEFT_PANEL_WIDTH;
  return shared;
}

export const PANEL_LAYOUT_VERSION = 9;
export const DEFAULT_UPPER_SPLIT_RATIO = 1;
// Run right column: Laser Control above, Camera/Macros/Console tabs below.
// At 1440 x 900 this leaves the tabs about 188 px. Saved layouts keep their own split.
export const DEFAULT_RUN_UPPER_SPLIT_RATIO = 0.76;
export const DEFAULT_DESIGN_COLUMN_RATIOS: WorkspaceColumnRatios = {
  left: [1, 0, 0],
  right: [1, 0, 0],
};
export const DEFAULT_RUN_COLUMN_RATIOS: WorkspaceColumnRatios = {
  left: [1, 0, 0],
  right: [DEFAULT_RUN_UPPER_SPLIT_RATIO, 0.24, 0],
};
export const DEFAULT_RIGHT_PANEL_WIDTH = 440;
export const DEFAULT_LEFT_PANEL_WIDTH = 280;
export const DEFAULT_RUN_LEFT_PANEL_WIDTH = 360;
export const DEFAULT_BOTTOM_PANEL_HEIGHT = 36;
export const DEFAULT_OPEN_BOTTOM_DOCK_HEIGHT = 200;
export const DEFAULT_TOOLBAR_VISIBILITY = {
  main: true,
  arrange: true,
  arrangeLong: false,
  modifiers: true,
  docking: true,
  numericEdits: true,
  textOptions: true,
  tools: true,
} as const;

export type ToolbarId = keyof typeof DEFAULT_TOOLBAR_VISIBILITY;
export type ToolbarVisibility = Record<ToolbarId, boolean>;

export function normalizeToolbarVisibility(
  visibility?: Partial<Record<string, boolean>> | null,
): ToolbarVisibility {
  const normalized: ToolbarVisibility = { ...DEFAULT_TOOLBAR_VISIBILITY };
  if (!visibility) return normalized;
  for (const key of Object.keys(DEFAULT_TOOLBAR_VISIBILITY) as ToolbarId[]) {
    const value = visibility[key];
    if (typeof value === 'boolean') {
      normalized[key] = value;
    }
  }
  return normalized;
}

export function createDefaultLayout(): PanelLayoutState {
  const def = getDefaultLayout();
  return {
    layoutVersion: PANEL_LAYOUT_VERSION,
    zones: def.zones,
    hiddenPanelIds: def.hiddenPanelIds,
    floatingPanels: [],
    upperSplitRatio: DEFAULT_UPPER_SPLIT_RATIO,
    columnRatios: {
      left: [...DEFAULT_DESIGN_COLUMN_RATIOS.left],
      right: [...DEFAULT_DESIGN_COLUMN_RATIOS.right],
    },
    runZones: def.runZones,
    runHiddenPanelIds: def.runHiddenPanelIds,
    runFloatingPanels: [],
    runUpperSplitRatio: DEFAULT_RUN_UPPER_SPLIT_RATIO,
    runColumnRatios: {
      left: [...DEFAULT_RUN_COLUMN_RATIOS.left],
      right: [...DEFAULT_RUN_COLUMN_RATIOS.right],
    },
    rightPanelWidth: DEFAULT_RIGHT_PANEL_WIDTH,
    leftPanelWidth: DEFAULT_LEFT_PANEL_WIDTH,
    bottomPanelHeight: DEFAULT_BOTTOM_PANEL_HEIGHT,
    runRightPanelWidth: DEFAULT_RIGHT_PANEL_WIDTH,
    runLeftPanelWidth: DEFAULT_RUN_LEFT_PANEL_WIDTH,
    runBottomPanelHeight: DEFAULT_BOTTOM_PANEL_HEIGHT,
    sidePanelsVisible: true,
    toolbarVisibility: { ...DEFAULT_TOOLBAR_VISIBILITY },
  };
}

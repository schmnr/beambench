import { isModalDialogOpen } from '../utils/editableTarget';
import { commitPendingTextEdit } from '../canvas/textEditSession';
import { isUserCancel } from '../utils/userCancel';
import { appService } from '../services/appService';
import { persistenceService } from '../services/persistenceService';
import { useNotificationStore } from '../stores/notificationStore';
import i18n, { DEFAULT_LOCALE, SUPPORTED_LOCALES } from '../i18n';
import { wrapBackendError } from '../i18n/errors';
import { useAppStore } from '../stores/appStore';
import { usePreviewStore } from '../stores/previewStore';
import { useProjectStore } from '../stores/projectStore';
import { useUiStore, type ArtworkDisplayMode, type ToolType } from '../stores/uiStore';
import { useUndoStore } from '../stores/undoStore';
import { guardUnsavedChanges } from '../stores/unsavedGuardStore';
import { useMachineStore } from '../stores/machineStore';
import { useUpdateStore } from '../stores/updateStore';
import { reportedPosition } from '../utils/workspaceCoordinates';
import { activeMachineIsGalvo, panelUnusedByMachine, supportsFocusTest } from '../utils/galvoUi';
import { machineFileExportTarget } from '../utils/machineFileExport';
import { getPanelTypeId, getWorkspacePanelLayout } from '../panels';
import {
  clearClipboard,
  hasClipboardData,
  clipboardCopy,
  clipboardCut,
  clipboardDuplicate,
  clipboardPaste,
  clipboardPasteInPlace,
} from '../utils/clipboard';
import { pasteClipboardArtworkFromSystem } from '../utils/systemClipboard';
import { isNativeMenuActive } from '../utils/platform';
import { findAutoGroupCandidates } from '../utils/autoGroupCandidates';
import {
  effectiveTransformLocks,
  isTransformLocked,
  notifyTransformLocked,
  type TransformLockKind,
} from '../utils/transformLocks';
import {
  getSelectionBounds as getDrawnSelectionBounds,
  jogLaser,
  moveLaserToSelection,
  moveSelectedToLaserPosition,
  moveSelectedToPageAnchor,
  nestSelected,
} from './arrangeActions';
import { APP_COMMANDS, type AppCommandId } from './appCommandIds';
import {
  imageObjectHasSourcePath,
  isBooleanCompatible,
  isClosedVectorCompatible,
  isMeshDeformCompatible,
  pickLastSelectedVectorGuide,
  resolveEffectiveData,
} from './selectionContext';
import { findCommandForKeyboardEvent, nativeAcceleratorForCommand, nativeAcceleratorUpdates } from './commandRegistry';
import { runCameraCapture } from './cameraCapture';
import { zoomToFitBounds } from '../canvas/ViewportTransform';
import { getCanvasViewportSize } from '../canvas/canvasViewportRegistry';
import {
  WINDOW_PANEL_BY_COMMAND,
  WINDOW_PANEL_NAVIGATION_BY_COMMAND,
  WINDOW_PANEL_MENU_ITEMS,
  WINDOW_TOOLBAR_BY_COMMAND,
  WINDOW_TOOLBAR_MENU_ITEMS,
  WINDOW_ARTWORK_DISPLAY_BY_COMMAND,
  WINDOW_ARTWORK_DISPLAY_ITEMS,
} from './windowMenuDefinitions';

export const QUICK_HELP_DOCS_URL = 'https://beambench.com/docs';
export const TUTORIALS_URL = 'https://beambench.com/learn';

export interface AppCommandDialogActions {
  openDeviceSettings?: () => void;
  openAbout?: () => void;
  openSettings?: () => void;
  openNotes?: () => void;
  openPrint?: () => void;
  openDuplicateReview?: (ids: string[]) => Promise<void>;
  openHotkeyEditor?: () => void;
  openTraceImage?: (objectId: string) => void;
  openAdjustImage?: (objectId: string) => void;
  openPersonalizeText?: (objectId: string) => void;
  /** With `objectId`, changes that serial barcode instead of making a new one. */
  openBarcode?: (layerId: string, objectId?: string) => void;
  openOffset?: (objectIds: string[]) => void;
  openBooleanAssistant?: (objectIds: string[]) => void;
  openCloseSelectedPathsWithTolerance?: (objectIds: string[]) => void;
  confirmDeleteDuplicates?: (objectIds: string[]) => Promise<boolean>;
  openGridArray?: (objectIds: string[]) => void;
  openCircularArray?: (objectIds: string[]) => void;
  openDock?: (objectIds: string[]) => void;
  openNest?: (objectIds: string[]) => void;
  openCopyAlongPath?: (objectIds: string[], pathObjectId: string) => void;
  openReportBug?: () => void;
  openMaterialTest?: () => void;
  openFocusTest?: () => void;
  openIntervalTest?: () => void;
  openPrintAndCut?: () => void;
  openPinPointPositioning?: () => void;
}

export interface NativeMenuItemState {
  id: AppCommandId;
  enabled?: boolean;
  checked?: boolean;
  title?: string;
  /**
   * Native accelerator update semantics:
   * omitted keeps the current/default accelerator, string sets it, null clears it.
   */
  accelerator?: string | null;
}

export interface NativeRecentFileState {
  name: string;
  path: string;
}

export interface NativeMenuStateUpdate {
  items: NativeMenuItemState[];
  recentFiles?: NativeRecentFileState[];
}

export interface AppCommandContext {
  filePath?: string;
  source?: 'native-menu' | 'shortcut' | 'menu' | 'agent';
}

let registeredDialogActions: AppCommandDialogActions = {};

export const BOOLEAN_ASSISTANT_OPEN_EVENT = 'beam-bench-open-boolean-assistant';

export function setAppCommandDialogActions(actions: AppCommandDialogActions): () => void {
  registeredDialogActions = actions;
  return () => {
    if (registeredDialogActions === actions) {
      registeredDialogActions = {};
    }
  };
}

/**
 * Opens the dialog where a number that steps after each job is set:
 * Personalize Text for a text, the Barcode dialog for a serial barcode.
 *
 * The Tools menu commands for these dialogs work in Design only. This one
 * also works in Run, where the Laser panel shows the next number, and names
 * its object, so it reaches a text or barcode inside a group too.
 */
export async function openSerialSetup(objectId: string): Promise<void> {
  const projectId = useProjectStore.getState().project?.metadata.project_id;
  if (!await commitPendingTextEdit()) return;
  const ps = useProjectStore.getState();
  const object = ps.project?.objects.find((entry) => entry.id === objectId);
  if (!object || ps.project?.metadata.project_id !== projectId) return;
  // Shows which object the number belongs to.
  ps.selectObjects([objectId]);
  if (object.locked) {
    useNotificationStore.getState().push(i18n.t('notifications.object_locked'), 'warning');
    return;
  }
  if (object.data.type === 'text') {
    registeredDialogActions.openPersonalizeText?.(objectId);
  } else if (object.data.type === 'barcode' && object.data.variable_text) {
    registeredDialogActions.openBarcode?.(object.layer_id, objectId);
  }
}

const NATIVE_FOCUS_GUARDED_COMMANDS = new Set<string>([
  APP_COMMANDS.TOOLS_SELECT,
  APP_COMMANDS.TOOLS_NODE,
  APP_COMMANDS.TOOLS_LINE,
  APP_COMMANDS.TOOLS_RECTANGLE,
  APP_COMMANDS.TOOLS_ELLIPSE,
  APP_COMMANDS.TOOLS_TEXT,
  APP_COMMANDS.TOOLS_TRIANGLE,
  APP_COMMANDS.TOOLS_PENTAGON,
  APP_COMMANDS.TOOLS_POLYGON,
  APP_COMMANDS.TOOLS_OCTAGON,
  APP_COMMANDS.TOOLS_STAR,
  APP_COMMANDS.TOOLS_DUAL_STAR,
  APP_COMMANDS.TOOLS_POSITION_LASER,
  APP_COMMANDS.TOOLS_MEASURE,
  APP_COMMANDS.TOOLS_WARP_SELECTION,
  APP_COMMANDS.TOOLS_DEFORM_SELECTION,
  APP_COMMANDS.WINDOW_PREVIEW,
]);

const DESIGN_ONLY_EDIT_COMMANDS = new Set<string>([
  APP_COMMANDS.EDIT_UNDO,
  APP_COMMANDS.EDIT_REDO,
  APP_COMMANDS.EDIT_CUT,
  APP_COMMANDS.EDIT_PASTE,
  APP_COMMANDS.EDIT_PASTE_IN_PLACE,
  APP_COMMANDS.EDIT_DUPLICATE,
  APP_COMMANDS.EDIT_DELETE,
  APP_COMMANDS.EDIT_CONVERT_TO_PATH,
  APP_COMMANDS.EDIT_CONVERT_TO_BITMAP,
  APP_COMMANDS.EDIT_EXTRACT_NODES_TO_PATH,
  APP_COMMANDS.EDIT_CLOSE_PATH,
  APP_COMMANDS.EDIT_CLOSE_SELECTED_PATHS_WITH_TOLERANCE,
  APP_COMMANDS.EDIT_AUTO_JOIN_SELECTED_SHAPES,
  APP_COMMANDS.EDIT_CLOSE_AND_JOIN,
  APP_COMMANDS.EDIT_OPTIMIZE_SELECTED_SHAPES,
  APP_COMMANDS.EDIT_DELETE_DUPLICATES,
  APP_COMMANDS.EDIT_IMAGE_REFRESH,
  APP_COMMANDS.EDIT_IMAGE_REPLACE,
  APP_COMMANDS.EDIT_IMAGE_REPLACE_TO_FIT,
]);

const DESIGN_ONLY_TOOL_COMMANDS = new Set<string>([
  APP_COMMANDS.TOOLS_NODE,
  APP_COMMANDS.TOOLS_LINE,
  APP_COMMANDS.TOOLS_RECTANGLE,
  APP_COMMANDS.TOOLS_ELLIPSE,
  APP_COMMANDS.TOOLS_TEXT,
  APP_COMMANDS.TOOLS_TRIANGLE,
  APP_COMMANDS.TOOLS_PENTAGON,
  APP_COMMANDS.TOOLS_POLYGON,
  APP_COMMANDS.TOOLS_OCTAGON,
  APP_COMMANDS.TOOLS_STAR,
  APP_COMMANDS.TOOLS_DUAL_STAR,
  APP_COMMANDS.TOOLS_TABS,
  APP_COMMANDS.TOOLS_TRIM,
  APP_COMMANDS.TOOLS_PERSONALIZE_TEXT,
  APP_COMMANDS.TOOLS_BARCODE,
  APP_COMMANDS.TOOLS_OFFSET,
  APP_COMMANDS.TOOLS_TRACE_IMAGE,
  APP_COMMANDS.TOOLS_ADJUST_IMAGE,
  APP_COMMANDS.TOOLS_APPLY_PATH_TO_TEXT,
  APP_COMMANDS.TOOLS_APPLY_MASK_TO_IMAGE,
  APP_COMMANDS.TOOLS_CROP_IMAGE,
  APP_COMMANDS.TOOLS_WARP_SELECTION,
  APP_COMMANDS.TOOLS_DEFORM_SELECTION,
  APP_COMMANDS.TOOLS_CUT_SHAPES,
  APP_COMMANDS.TOOLS_BOOLEAN_UNION,
  APP_COMMANDS.TOOLS_BOOLEAN_SUBTRACT,
  APP_COMMANDS.TOOLS_BOOLEAN_INTERSECTION,
  APP_COMMANDS.TOOLS_BOOLEAN_WELD,
  APP_COMMANDS.TOOLS_BOOLEAN_ASSISTANT,
]);

const DESIGN_ONLY_ARRANGE_COMMANDS = new Set<string>([
  APP_COMMANDS.ARRANGE_GROUP,
  APP_COMMANDS.ARRANGE_UNGROUP,
  APP_COMMANDS.ARRANGE_AUTO_GROUP,
  APP_COMMANDS.ARRANGE_TWO_POINT_ROTATE_SCALE,
  APP_COMMANDS.ARRANGE_ALIGN_LEFT,
  APP_COMMANDS.ARRANGE_ALIGN_RIGHT,
  APP_COMMANDS.ARRANGE_ALIGN_TOP,
  APP_COMMANDS.ARRANGE_ALIGN_BOTTOM,
  APP_COMMANDS.ARRANGE_ALIGN_CENTERS,
  APP_COMMANDS.ARRANGE_ALIGN_CENTER_HORIZONTAL,
  APP_COMMANDS.ARRANGE_ALIGN_CENTER_VERTICAL,
  APP_COMMANDS.ARRANGE_DISTRIBUTE_HORIZONTAL,
  APP_COMMANDS.ARRANGE_DISTRIBUTE_VERTICAL,
  APP_COMMANDS.ARRANGE_DISTRIBUTE_H_SPACED,
  APP_COMMANDS.ARRANGE_DISTRIBUTE_V_SPACED,
  APP_COMMANDS.ARRANGE_DISTRIBUTE_H_CENTERED,
  APP_COMMANDS.ARRANGE_DISTRIBUTE_V_CENTERED,
  APP_COMMANDS.ARRANGE_FRONT,
  APP_COMMANDS.ARRANGE_FORWARD,
  APP_COMMANDS.ARRANGE_BACKWARD,
  APP_COMMANDS.ARRANGE_BACK,
  APP_COMMANDS.ARRANGE_FLIP_HORIZONTAL,
  APP_COMMANDS.ARRANGE_FLIP_VERTICAL,
  APP_COMMANDS.ARRANGE_ROTATE_CW,
  APP_COMMANDS.ARRANGE_ROTATE_CCW,
  APP_COMMANDS.ARRANGE_MIRROR_ACROSS_LINE,
  APP_COMMANDS.ARRANGE_GRID_ARRAY,
  APP_COMMANDS.ARRANGE_CIRCULAR_ARRAY,
  APP_COMMANDS.ARRANGE_MOVE_H_TOGETHER,
  APP_COMMANDS.ARRANGE_MOVE_V_TOGETHER,
  APP_COMMANDS.ARRANGE_DOCK_LEFT,
  APP_COMMANDS.ARRANGE_DOCK_RIGHT,
  APP_COMMANDS.ARRANGE_DOCK_UP,
  APP_COMMANDS.ARRANGE_DOCK_DOWN,
  APP_COMMANDS.ARRANGE_DOCK,
  APP_COMMANDS.ARRANGE_BREAK_APART,
  APP_COMMANDS.ARRANGE_COPY_ALONG_PATH,
  APP_COMMANDS.ARRANGE_NEST_SELECTED,
  APP_COMMANDS.ARRANGE_MOVE_TO_LASER_POSITION,
  APP_COMMANDS.ARRANGE_MOVE_TO_PAGE_CENTER,
  APP_COMMANDS.ARRANGE_MOVE_TO_UPPER_LEFT,
  APP_COMMANDS.ARRANGE_MOVE_TO_UPPER_RIGHT,
  APP_COMMANDS.ARRANGE_MOVE_TO_LOWER_LEFT,
  APP_COMMANDS.ARRANGE_MOVE_TO_LOWER_RIGHT,
  APP_COMMANDS.ARRANGE_MOVE_TO_LEFT,
  APP_COMMANDS.ARRANGE_MOVE_TO_RIGHT,
  APP_COMMANDS.ARRANGE_MOVE_TO_TOP,
  APP_COMMANDS.ARRANGE_MOVE_TO_BOTTOM,
  APP_COMMANDS.ARRANGE_LOCK,
  APP_COMMANDS.ARRANGE_UNLOCK,
]);

const RUN_ONLY_LASER_POSITION_COMMANDS = new Set<string>([
  APP_COMMANDS.TOOLS_POSITION_LASER,
  APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_CENTER,
  APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_UPPER_LEFT,
  APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_UPPER_RIGHT,
  APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_LOWER_LEFT,
  APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_LOWER_RIGHT,
  APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_LEFT,
  APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_RIGHT,
  APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_TOP,
  APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_BOTTOM,
  APP_COMMANDS.ARRANGE_JOG_LASER_LEFT,
  APP_COMMANDS.ARRANGE_JOG_LASER_RIGHT,
  APP_COMMANDS.ARRANGE_JOG_LASER_UP,
  APP_COMMANDS.ARRANGE_JOG_LASER_DOWN,
]);

function activeElementAcceptsTextInput(): boolean {
  if (typeof document === 'undefined') return false;
  const active = document.activeElement as HTMLElement | null;
  if (!active) return false;
  return active.tagName === 'INPUT' || active.tagName === 'TEXTAREA' || active.isContentEditable;
}

export function requiresDesignMode(id: string) {
  return DESIGN_ONLY_EDIT_COMMANDS.has(id) || DESIGN_ONLY_TOOL_COMMANDS.has(id) || DESIGN_ONLY_ARRANGE_COMMANDS.has(id);
}

function shouldIgnoreNativeFocusGuardedCommand(commandId: string, context: AppCommandContext): boolean {
  return context.source === 'native-menu'
    && NATIVE_FOCUS_GUARDED_COMMANDS.has(commandId)
    && (activeElementAcceptsTextInput() || useUiStore.getState().textEditObjectId !== null);
}

function hasSelectedUnlockedObjects(): boolean {
  const ps = useProjectStore.getState();
  const selectedIds = ps.selectedObjectIds;
  const selected = ps.project?.objects.filter((object) => selectedIds.includes(object.id)) ?? [];
  return selected.length > 0 && selected.every((object) => !object.locked);
}

function selectedRasterImageId(): string | null {
  const ps = useProjectStore.getState();
  const selectedIds = ps.selectedObjectIds;
  const objects = ps.project?.objects ?? [];
  const selected = selectedIds
    .map((id) => objects.find((object) => object.id === id) ?? null)
    .filter((object): object is (typeof objects)[number] => object !== null);
  return selected.length === 1 && selected[0].data.type === 'raster_image'
    ? selected[0].id
    : null;
}

function selectedDefaultName(): string | null {
  return useProjectStore.getState().project?.metadata.project_name ?? null;
}

function getSelectionBounds() {
  const ps = useProjectStore.getState();
  const bounds = getDrawnSelectionBounds(ps.project, ps.selectedObjectIds);
  if (!bounds || ![bounds.minX, bounds.minY, bounds.maxX, bounds.maxY].every(Number.isFinite)) {
    return null;
  }
  return { min: { x: bounds.minX, y: bounds.minY }, max: { x: bounds.maxX, y: bounds.maxY } };
}

function zoomToBounds(bounds: NonNullable<ReturnType<typeof getSelectionBounds>>): void {
  const size = getCanvasViewportSize();
  if (!size) return;
  const result = zoomToFitBounds(bounds, size.width, size.height);
  useUiStore.getState().zoomToFit(result.offset, result.zoom);
}

function zoomToPage(): void {
  const project = useProjectStore.getState().project;
  if (!project) return;
  zoomToBounds({
    min: { x: 0, y: 0 },
    max: {
      x: project.workspace.bed_width_mm,
      y: project.workspace.bed_height_mm,
    },
  });
}

function frameSelection(): void {
  const bounds = getSelectionBounds();
  if (bounds) {
    zoomToBounds(bounds);
  }
}

async function persistArtworkDisplayMode(mode: ArtworkDisplayMode): Promise<void> {
  await notifyOnCommandError(() => useAppStore.getState().updateSettings({
    artwork_display_mode: mode,
  }));
}

function setWindowArtworkDisplay(commandId: AppCommandId): boolean {
  const mode = WINDOW_ARTWORK_DISPLAY_BY_COMMAND[commandId];
  if (!mode) return false;
  useUiStore.getState().setArtworkDisplayMode(mode);
  void persistArtworkDisplayMode(mode);
  return true;
}

function toggleWindowPanel(commandId: AppCommandId): boolean {
  const panelId = WINDOW_PANEL_BY_COMMAND[commandId];
  if (!panelId) return false;
  if (panelUnusedByMachine(panelId, activeMachineIsGalvo())) return true;
  const ui = useUiStore.getState();
  if (panelId === 'camera') {
    ui.toggleCameraWindow();
  } else {
    ui.togglePanelVisibility(panelId);
  }
  return true;
}

function activateWindowPanel(commandId: AppCommandId): boolean {
  const panelTypeId = WINDOW_PANEL_NAVIGATION_BY_COMMAND[commandId];
  if (!panelTypeId) return false;
  const ui = useUiStore.getState();
  const workspace = getWorkspacePanelLayout(ui.panelLayout, ui.workspaceMode);
  const dockedInstance = Object.values(workspace.zones)
    .flatMap((zone) => zone.panelIds)
    .find((panelId) => getPanelTypeId(panelId) === panelTypeId);
  const floatingInstance = workspace.floatingPanels
    .find((panel) => getPanelTypeId(panel.panelId) === panelTypeId)?.panelId;
  ui.showPanel(dockedInstance ?? floatingInstance ?? panelTypeId);
  return true;
}

function toggleWindowToolbar(commandId: AppCommandId): boolean {
  const toolbarId = WINDOW_TOOLBAR_BY_COMMAND[commandId];
  if (!toolbarId) return false;
  useUiStore.getState().toggleToolbarVisibility(toolbarId);
  return true;
}

function exportArtworkFromCurrentSelection(): Promise<string> {
  const ps = useProjectStore.getState();
  const selectedIds = [...ps.selectedObjectIds];
  return persistenceService.exportArtwork({
    selectionOnly: selectedIds.length > 0,
    selectedIds,
    defaultName: selectedDefaultName(),
  });
}

async function notifyOnCommandError(action: () => Promise<unknown> | unknown): Promise<void> {
  try {
    await action();
  } catch (error) {
    if (isUserCancel(error)) return;
    useNotificationStore.getState().push(wrapBackendError(String(error)), 'error');
  }
}

async function confirmDeleteDuplicates(
  dialogs: AppCommandDialogActions,
  selectedIds: string[],
): Promise<boolean> {
  if (dialogs.confirmDeleteDuplicates) {
    return dialogs.confirmDeleteDuplicates(selectedIds);
  }

  useNotificationStore.getState().push(i18n.t('notifications.delete_duplicates_needs_dialog'), 'error');
  return false;
}

export async function executeAppCommand(
  commandId: AppCommandId | string,
  dialogs: AppCommandDialogActions = {},
  context: AppCommandContext = {},
): Promise<void> {
  const dialogActions = { ...registeredDialogActions, ...dialogs };
  const runCommand = context.source === 'agent'
    ? async (action: () => Promise<unknown> | unknown) => { await action(); }
    : notifyOnCommandError;
  if (commandId === 'app.hotkeys') {
    if (!dialogActions.openHotkeyEditor) throw new Error('Hotkey editor is unavailable.');
    dialogActions.openHotkeyEditor();
    return;
  }
  if (commandId === 'machine.setup') {
    if (!dialogActions.openDeviceSettings) throw new Error('Device settings are unavailable.');
    dialogActions.openDeviceSettings();
    return;
  }
  const ps = useProjectStore.getState();
  const ui = useUiStore.getState();
  const preview = usePreviewStore.getState();
  const selectedIds = [...ps.selectedObjectIds];
  const hasSelection = selectedIds.length > 0;
  const unlockedSelection = hasSelectedUnlockedObjects();
  const selectedObjects = ps.project?.objects.filter((object) => selectedIds.includes(object.id)) ?? [];
  const lockedSelectedIds = selectedObjects.filter((object) => object.locked).map((object) => object.id);
  const unlockedSelectedIds = selectedObjects.filter((object) => !object.locked).map((object) => object.id);
  const canAlign = selectedIds.length >= 2 && selectedObjects.some((object) => !object.locked);
  const canDistribute = selectedIds.length >= 3 && selectedObjects.some((object) => !object.locked);
  const canMoveTogether = selectedIds.length >= 2 && selectedObjects.some((object) => !object.locked);
  const canAutoGroup = selectedIds.length >= 2 && findAutoGroupCandidates(ps.project, selectedIds).length > 0;
  const allObjects = ps.project?.objects ?? [];
  const effectiveType = (object: (typeof selectedObjects)[number]) => resolveEffectiveData(object, allObjects)?.type;
  const isVectorType = (type: string | undefined) =>
    type === 'vector_path' || type === 'shape' || type === 'polygon' || type === 'star';
  const isConvertibleVectorType = (type: string | undefined) =>
    isVectorType(type) || type === 'text';
  const selectedTextObject = selectedObjects.find((object) => effectiveType(object) === 'text') ?? null;
  const selectedRasterObject = selectedObjects.find((object) => effectiveType(object) === 'raster_image') ?? null;
  const selectedPathObject = selectedObjects.find((object) => isVectorType(effectiveType(object))) ?? null;
  const selectedMaskObjects = selectedObjects.filter((object) => isVectorType(effectiveType(object)));
  const deformCompatibleSelection = selectedObjects.length > 0
    && selectedObjects.every((object) => isMeshDeformCompatible(object, allObjects));
  const booleanCompatibleSelection = selectedObjects.length >= 2
    && selectedObjects.every((object) => isBooleanCompatible(object, allObjects));
  const vectorSelection = selectedObjects.length > 0
    && selectedObjects.every((object) => isConvertibleVectorType(effectiveType(object)));
  const transformLocks = effectiveTransformLocks(selectedObjects);
  const requireTransform = (kind: TransformLockKind) => {
    if (!isTransformLocked(transformLocks, kind)) return true;
    notifyTransformLocked(kind);
    return false;
  };

  if (shouldIgnoreNativeFocusGuardedCommand(commandId, context)) return;
  // Delete pressed while a dialog is open must not touch the artwork behind it.
  if (commandId === APP_COMMANDS.EDIT_DELETE && isModalDialogOpen()) return;
  if (ui.workspaceMode !== 'design' && requiresDesignMode(commandId)) return;
  if (RUN_ONLY_LASER_POSITION_COMMANDS.has(commandId)) {
    const machine = useMachineStore.getState();
    if (
      ui.workspaceMode !== 'run'
      || machine.sessionState !== 'ready'
      || machine.machineStatus?.run_state !== 'idle'
    ) return;
  }
  if (setWindowArtworkDisplay(commandId as AppCommandId)) return;
  if (activateWindowPanel(commandId as AppCommandId)) return;
  if (toggleWindowPanel(commandId as AppCommandId)) return;
  if (toggleWindowToolbar(commandId as AppCommandId)) return;

  // Language selection: every `language.<code>` command id maps to a
  // display_language update. Go through the store so settings (and the
  // i18next-changeLanguage effect in App.tsx) react synchronously — calling
  // appService.updateSettings directly would write to disk but leave the
  // in-memory store stale until the next fetchSettings.
  if (typeof commandId === 'string' && commandId.startsWith('language.')) {
    const code = commandId.slice('language.'.length);
    await runCommand(() => useAppStore.getState().updateSettings({ display_language: code }));
    return;
  }

  switch (commandId) {
    case APP_COMMANDS.VIEW_TOGGLE_GRID:
      ui.toggleGrid();
      return;
    case APP_COMMANDS.VIEW_TOGGLE_SNAP_TO_GRID:
      ui.toggleSnap();
      return;
    case APP_COMMANDS.VIEW_TOGGLE_SNAP_TO_OBJECTS:
      ui.toggleSnapToObjects();
      return;
    case APP_COMMANDS.APP_ABOUT:
    case APP_COMMANDS.HELP_ABOUT:
      dialogActions.openAbout?.();
      return;
    case APP_COMMANDS.APP_CHECK_FOR_UPDATES:
      await useUpdateStore.getState().checkForUpdates('manual');
      return;
    case APP_COMMANDS.HELP_QUICK_HELP:
      await runCommand(() => appService.openExternalUrl(QUICK_HELP_DOCS_URL));
      return;
    case APP_COMMANDS.HELP_TUTORIALS:
      await runCommand(() => appService.openExternalUrl(TUTORIALS_URL));
      return;
    case APP_COMMANDS.APP_PREFERENCES:
      dialogActions.openSettings?.();
      return;
    case APP_COMMANDS.APP_QUIT:
      void appService.requestWindowClose();
      return;
    case APP_COMMANDS.FILE_LASER_WINDOW:
      await runCommand(() => appService.openLaserWindow());
      return;
    case APP_COMMANDS.FILE_NEW:
      guardUnsavedChanges(() => {
        ps.createProject(i18n.t('menus.file.untitled_project'));
      });
      return;
    case APP_COMMANDS.FILE_OPEN_RECENT:
      if (context.filePath) {
        const filePath = context.filePath;
        guardUnsavedChanges(() =>
          runCommand(async () => {
            await ps.openProjectFromPath(filePath);
            await useAppStore.getState().fetchSettings();
          }),
        );
      }
      return;
    case APP_COMMANDS.FILE_OPEN: {
      const open = () => runCommand(async () => {
        await ps.openProject();
        await useAppStore.getState().fetchSettings();
      });
      if (context.source === 'agent' && !useProjectStore.getState().project?.dirty) {
        await new Promise<void>((resolve, reject) => guardUnsavedChanges(
          () => open().then(() => resolve(), reject),
          () => reject(new Error('Open cancelled.')),
        ));
      } else {
        guardUnsavedChanges(open);
      }
      return;
    }
    case APP_COMMANDS.FILE_SAVE:
      await runCommand(async () => {
        await ps.saveProject();
        await useAppStore.getState().fetchSettings();
      });
      return;
    case APP_COMMANDS.FILE_SAVE_AS:
      await runCommand(async () => {
        await ps.saveProjectAs();
        await useAppStore.getState().fetchSettings();
      });
      return;
    case APP_COMMANDS.FILE_EXPORT:
      await runCommand(() => exportArtworkFromCurrentSelection());
      return;
    case APP_COMMANDS.FILE_SAVE_MACHINE_FILES: {
      if (activeMachineIsGalvo()) return;
      if (!ps.project || preview.state === 'generating') return;
      const machine = useMachineStore.getState();
      const activeProfile = machine.profiles.find((p) => p.id === machine.activeProfileId);
      const exportTarget = machineFileExportTarget(
        activeProfile,
        machine.connectionPreview ? null : machine.runtimeControllerModel,
      );
      if (!exportTarget) return;
      if (preview.state !== 'current' && !(await preview.generatePreview())) return;
      await runCommand(async () => {
        if (exportTarget.kind === 'gcode') {
          await ps.exportGcode();
        } else if (exportTarget.kind === 'ruida_rd') {
          const result = await ps.exportRuidaRd();
          if (result) {
            useNotificationStore.getState().push(i18n.t(exportTarget.notificationKey), 'info');
          }
        } else if (exportTarget.offlineFormat) {
          const result = await ps.exportOfflineMachineFile(exportTarget.offlineFormat);
          if (result) {
            useNotificationStore.getState().push(i18n.t(exportTarget.notificationKey), 'info');
          }
        }
      });
      return;
    }
    case APP_COMMANDS.LASER_MATERIAL_TEST:
      dialogActions.openMaterialTest?.();
      return;
    case APP_COMMANDS.LASER_FOCUS_TEST:
      if (!supportsFocusTest()) return;
      dialogActions.openFocusTest?.();
      return;
    case APP_COMMANDS.LASER_INTERVAL_TEST:
      dialogActions.openIntervalTest?.();
      return;
    case APP_COMMANDS.LASER_PRINT_AND_CUT:
      if (activeMachineIsGalvo() || !ps.project) return;
      dialogActions.openPrintAndCut?.();
      return;
    case APP_COMMANDS.LASER_PIN_POINT_POSITIONING:
      if (!ps.project) return;
      dialogActions.openPinPointPositioning?.();
      return;
    case APP_COMMANDS.FILE_PRINT:
      if (ps.project) dialogActions.openPrint?.();
      return;
    case APP_COMMANDS.FILE_IMPORT: {
      await runCommand(async () => {
        const state = useProjectStore.getState();
        if (!state.project) return;
        const layerId = state.selectedLayerId ?? state.project.layers[0]?.id ?? '';
        await state.importFiles(layerId);
      });
      return;
    }
    case APP_COMMANDS.FILE_NOTES:
      if (ps.project) ui.showPanel('notes');
      return;
    case APP_COMMANDS.FILE_PREFS_EDIT_HOTKEYS:
      // Shelved for beta. Keep the command id stable while the editor is hidden.
      return;
    case APP_COMMANDS.FILE_SAVE_PROCESSED_BITMAP: {
      const objectId = selectedRasterImageId();
      if (objectId) await runCommand(() => persistenceService.saveProcessedBitmap(objectId));
      return;
    }
    case APP_COMMANDS.EDIT_UNDO:
      await useUndoStore.getState().undo();
      return;
    case APP_COMMANDS.EDIT_REDO:
      await useUndoStore.getState().redo();
      return;
    case APP_COMMANDS.EDIT_SELECT_ALL:
      if (ui.activeTool === 'node') {
        window.dispatchEvent(new CustomEvent('bb:node-edit-action', { detail: 'select_all' }));
        return;
      }
      ps.selectAllObjects();
      return;
    case APP_COMMANDS.EDIT_INVERT_SELECTION: {
      if (ui.activeTool !== 'node') ps.invertObjectSelection();
      return;
    }
    case APP_COMMANDS.EDIT_CUT:
      if (ui.activeTool === 'node') {
        window.dispatchEvent(new CustomEvent('bb:node-edit-action', { detail: 'cut' }));
        return;
      }
      if (unlockedSelection) await runCommand(() => clipboardCut(selectedIds));
      return;
    case APP_COMMANDS.EDIT_COPY:
      if (ui.activeTool === 'node') {
        window.dispatchEvent(new CustomEvent('bb:node-edit-action', { detail: 'copy' }));
        return;
      }
      clipboardCopy(selectedIds);
      return;
    case APP_COMMANDS.EDIT_PASTE:
      if (ui.activeTool === 'node') {
        window.dispatchEvent(new CustomEvent('bb:node-edit-action', { detail: 'paste' }));
        return;
      }
      await runCommand(async () => {
        if (hasClipboardData()) {
          await clipboardPaste();
          return;
        }
        await pasteClipboardArtworkFromSystem();
      });
      return;
    case APP_COMMANDS.EDIT_PASTE_IN_PLACE:
      await runCommand(() => clipboardPasteInPlace());
      return;
    case APP_COMMANDS.EDIT_DUPLICATE:
      if (unlockedSelection) await runCommand(() => clipboardDuplicate(selectedIds));
      return;
    case APP_COMMANDS.EDIT_DELETE:
      if (ui.activeTool === 'node') {
        window.dispatchEvent(new CustomEvent('bb:node-edit-action', { detail: 'delete' }));
        return;
      }
      if (unlockedSelection) await runCommand(() => ps.removeObjects(selectedIds));
      return;
    case APP_COMMANDS.EDIT_SETTINGS:
      dialogActions.openSettings?.();
      return;
    case APP_COMMANDS.EDIT_CONVERT_TO_PATH:
      if (selectedObjects.length === 1 && unlockedSelection && isConvertibleVectorType(effectiveType(selectedObjects[0]))) {
        await runCommand(() => ps.convertToPath(selectedIds[0]));
      }
      return;
    case APP_COMMANDS.EDIT_CONVERT_TO_BITMAP:
      if (selectedObjects.length === 1 && unlockedSelection && isConvertibleVectorType(effectiveType(selectedObjects[0]))) {
        await runCommand(() => ps.convertToBitmap(selectedIds[0], 300));
      }
      return;
    case APP_COMMANDS.EDIT_EXTRACT_NODES_TO_PATH:
      if (ui.activeTool === 'node') {
        window.dispatchEvent(new CustomEvent('bb:node-edit-action', { detail: 'extract' }));
      }
      return;
    case APP_COMMANDS.EDIT_CLOSE_PATH:
      if (selectedIds.length > 0 && unlockedSelection) {
        for (const objectId of selectedIds) await runCommand(() => ps.closePath(objectId));
      }
      return;
    case APP_COMMANDS.EDIT_CLOSE_SELECTED_PATHS_WITH_TOLERANCE:
      if (selectedIds.length > 0 && unlockedSelection) dialogActions.openCloseSelectedPathsWithTolerance?.(selectedIds);
      return;
    case APP_COMMANDS.EDIT_AUTO_JOIN_SELECTED_SHAPES:
      if (unlockedSelection && vectorSelection) await runCommand(() => ps.autoJoinShapes(selectedIds, 0.05));
      return;
    case APP_COMMANDS.EDIT_CLOSE_AND_JOIN:
      if (selectedIds.length >= 2 && unlockedSelection) await runCommand(() => ps.closeAndJoin(selectedIds));
      return;
    case APP_COMMANDS.EDIT_OPTIMIZE_SELECTED_SHAPES:
      if (unlockedSelection && vectorSelection) await runCommand(() => ps.optimizeShapes(selectedIds));
      return;
    case APP_COMMANDS.EDIT_DELETE_DUPLICATES:
      if (context.source === 'agent') {
        if (!dialogActions.openDuplicateReview) throw new Error('Duplicate review is unavailable.');
        return dialogActions.openDuplicateReview(selectedIds);
      }
      if (await confirmDeleteDuplicates(dialogActions, selectedIds)) {
        await runCommand(() => ps.deleteDuplicates(selectedIds));
      }
      return;
    case APP_COMMANDS.EDIT_SELECT_OPEN_SHAPES:
      await runCommand(() => ps.selectOpenShapes());
      return;
    case APP_COMMANDS.EDIT_SELECT_OPEN_SHAPES_SET_TO_FILL:
      await runCommand(() => ps.selectOpenShapesSetToFill());
      return;
    case APP_COMMANDS.EDIT_SELECT_ALL_SHAPES_IN_CURRENT_LAYER:
      if (ps.selectedLayerId) await runCommand(() => ps.selectAllShapesInCurrentLayer());
      return;
    case APP_COMMANDS.EDIT_SELECT_CONTAINED_SHAPES:
      await runCommand(() => ps.selectContainedShapes());
      return;
    case APP_COMMANDS.EDIT_SELECT_SHAPES_SMALLER_THAN_SELECTED:
      await runCommand(() => ps.selectShapesSmallerThanSelected());
      return;
    case APP_COMMANDS.EDIT_SELECT_SIMILAR_LAYER:
      ps.selectSimilar('layer');
      return;
    case APP_COMMANDS.EDIT_SELECT_SIMILAR_TYPE:
      ps.selectSimilar('type');
      return;
    case APP_COMMANDS.EDIT_SELECT_SIMILAR_SIZE:
      ps.selectSimilar('size');
      return;
    case APP_COMMANDS.EDIT_SELECT_SIMILAR_OPERATION:
      ps.selectSimilar('operation');
      return;
    case APP_COMMANDS.EDIT_SELECT_SIMILAR_CIRCLE_DIAMETER:
      ps.selectSimilar('circle_diameter');
      return;
    case APP_COMMANDS.EDIT_SELECT_SIMILAR_OPEN_CLOSED:
      ps.selectSimilar('open_closed');
      return;
    case APP_COMMANDS.EDIT_IMAGE_REFRESH: {
      const objectId = selectedRasterImageId();
      if (objectId && unlockedSelection) await runCommand(() => ps.refreshImage(objectId));
      return;
    }
    case APP_COMMANDS.EDIT_IMAGE_REPLACE: {
      const objectId = selectedRasterImageId();
      if (objectId && unlockedSelection) await runCommand(() => ps.replaceImage(objectId));
      return;
    }
    case APP_COMMANDS.EDIT_IMAGE_REPLACE_TO_FIT: {
      const objectId = selectedRasterImageId();
      if (objectId && unlockedSelection) await runCommand(() => ps.replaceImageToFit(objectId));
      return;
    }
    case APP_COMMANDS.ARRANGE_GROUP:
      if (selectedIds.length >= 2 && unlockedSelection) await runCommand(() => ps.groupObjects(selectedIds));
      return;
    case APP_COMMANDS.ARRANGE_UNGROUP: {
      const selected = ps.project?.objects.find((object) => object.id === selectedIds[0]) ?? null;
      if (selectedIds.length === 1 && unlockedSelection && selected?.data.type === 'group') {
        await runCommand(() => ps.ungroupObjects(selectedIds[0]));
      }
      return;
    }
    case APP_COMMANDS.ARRANGE_AUTO_GROUP:
      if (unlockedSelection && canAutoGroup) await runCommand(() => ps.autoGroupObjects(selectedIds));
      return;
    case APP_COMMANDS.TOOLS_SELECT:
      ui.setActiveTool('select');
      return;
    case APP_COMMANDS.TOOLS_NODE:
      ui.setActiveTool('node');
      return;
    case APP_COMMANDS.TOOLS_LINE:
      ui.setActiveTool('line');
      return;
    case APP_COMMANDS.TOOLS_RECTANGLE:
      ui.setLastShapeSubTool('rect');
      ui.setActiveTool('rect');
      return;
    case APP_COMMANDS.TOOLS_ELLIPSE:
      ui.setLastShapeSubTool('ellipse');
      ui.setActiveTool('ellipse');
      return;
    case APP_COMMANDS.TOOLS_TRIANGLE:
      ui.setLastShapeSubTool('triangle');
      ui.setActiveTool('polygon');
      return;
    case APP_COMMANDS.TOOLS_PENTAGON:
      ui.setLastShapeSubTool('pentagon');
      ui.setActiveTool('polygon');
      return;
    case APP_COMMANDS.TOOLS_TEXT:
      ui.setActiveTool('text');
      return;
    case APP_COMMANDS.TOOLS_POLYGON:
      ui.setLastShapeSubTool('polygon');
      ui.setActiveTool('polygon');
      return;
    case APP_COMMANDS.TOOLS_OCTAGON:
      ui.setLastShapeSubTool('octagon');
      ui.setActiveTool('polygon');
      return;
    case APP_COMMANDS.TOOLS_STAR:
      ui.setLastShapeSubTool('star');
      ui.setActiveTool('star');
      return;
    case APP_COMMANDS.TOOLS_DUAL_STAR:
      ui.setLastShapeSubTool('dual_star');
      ui.setActiveTool('star');
      return;
    case APP_COMMANDS.TOOLS_POSITION_LASER:
      if (activeMachineIsGalvo()) return;
      ui.setActiveTool('laser_position');
      return;
    case APP_COMMANDS.TOOLS_MEASURE:
      ui.setActiveTool('measure');
      return;
    case APP_COMMANDS.TOOLS_TABS:
      ui.setActiveTool('tabs');
      return;
    case APP_COMMANDS.TOOLS_TRIM:
      ui.setActiveTool('trim');
      return;
    case APP_COMMANDS.TOOLS_PERSONALIZE_TEXT: {
      if (selectedObjects.length !== 1 || selectedTextObject?.data.type !== 'text' || !unlockedSelection) return;
      if (!await commitPendingTextEdit()) return;
      const current = useProjectStore.getState();
      if (current.project?.metadata.project_id === ps.project?.metadata.project_id && current.selectedObjectIds.length === 1 && current.selectedObjectIds[0] === selectedTextObject.id) {
        dialogActions.openPersonalizeText?.(selectedTextObject.id);
      }
      return;
    }
    case APP_COMMANDS.TOOLS_BARCODE: {
      let layerId = ps.selectedLayerId ?? ps.project?.layers[0]?.id ?? null;
      if (!layerId && ps.project) {
        await runCommand(() => ps.addLayer('Line', 'line'));
        const next = useProjectStore.getState();
        layerId = next.selectedLayerId ?? next.project?.layers[0]?.id ?? null;
      }
      if (layerId) dialogActions.openBarcode?.(layerId);
      return;
    }
    case APP_COMMANDS.TOOLS_OFFSET:
      if (unlockedSelection) dialogActions.openOffset?.(selectedIds);
      return;
    case APP_COMMANDS.TOOLS_TRACE_IMAGE: {
      const objectId = selectedRasterImageId();
      if (objectId && unlockedSelection) dialogActions.openTraceImage?.(objectId);
      return;
    }
    case APP_COMMANDS.TOOLS_ADJUST_IMAGE: {
      const objectId = selectedRasterImageId();
      if (objectId && unlockedSelection) dialogActions.openAdjustImage?.(objectId);
      return;
    }
    case APP_COMMANDS.TOOLS_APPLY_PATH_TO_TEXT:
      if (unlockedSelection && selectedTextObject && selectedPathObject && selectedTextObject.id !== selectedPathObject.id) {
        await runCommand(() => ps.applyPathToText(selectedTextObject.id, selectedPathObject.id));
      }
      return;
    case APP_COMMANDS.TOOLS_APPLY_MASK_TO_IMAGE:
      if (unlockedSelection && selectedRasterObject && selectedMaskObjects.length > 0) {
        const maskIds = selectedMaskObjects
          .filter((object) => object.id !== selectedRasterObject.id && isClosedVectorCompatible(object, allObjects))
          .map((object) => object.id);
        if (maskIds.length === 0) {
          useNotificationStore.getState().push(i18n.t('notifications.image_mask_requires_closed'), 'error');
          return;
        }
        await runCommand(() => ps.assignImageMask(
          selectedRasterObject.id,
          maskIds,
          'keep_inside',
        ));
      }
      return;
    case APP_COMMANDS.TOOLS_CROP_IMAGE:
      if (unlockedSelection && selectedRasterObject && selectedPathObject && selectedRasterObject.id !== selectedPathObject.id) {
        await runCommand(() => ps.cropImage(selectedRasterObject.id, selectedPathObject.id));
      }
      return;
    case APP_COMMANDS.TOOLS_WARP_SELECTION:
      if (unlockedSelection && deformCompatibleSelection) {
        ui.setMeshDeformMode('warp');
        ui.setActiveTool('warp');
      } else {
        useNotificationStore.getState().push(i18n.t('notifications.warp_requires_selection'), 'warning');
      }
      return;
    case APP_COMMANDS.TOOLS_DEFORM_SELECTION:
      if (unlockedSelection && deformCompatibleSelection) {
        ui.setMeshDeformMode('mesh');
        ui.setActiveTool('warp');
      } else {
        useNotificationStore.getState().push(i18n.t('notifications.deform_requires_selection'), 'warning');
      }
      return;
    case APP_COMMANDS.TOOLS_CUT_SHAPES: {
      if (unlockedSelection && booleanCompatibleSelection) {
        await runCommand(() => ps.cutShapes(selectedIds));
      }
      return;
    }
    case APP_COMMANDS.TOOLS_BOOLEAN_UNION:
      if (!unlockedSelection || !booleanCompatibleSelection) return;
      if (selectedIds.length === 2) {
        await runCommand(() => ps.booleanUnion(selectedIds[0], selectedIds[1]));
      } else if (selectedIds.length > 2) {
        await runCommand(() => ps.booleanUnionMany(selectedIds));
      }
      return;
    case APP_COMMANDS.TOOLS_BOOLEAN_SUBTRACT:
      if (!unlockedSelection || !booleanCompatibleSelection) return;
      if (selectedIds.length === 2) {
        await runCommand(() => ps.booleanSubtract(selectedIds[0], selectedIds[1]));
      } else if (selectedIds.length > 2) {
        await runCommand(() => ps.booleanSubtractMany(selectedIds));
      }
      return;
    case APP_COMMANDS.TOOLS_BOOLEAN_INTERSECTION:
      if (!unlockedSelection || !booleanCompatibleSelection) return;
      if (selectedIds.length === 2) {
        await runCommand(() => ps.booleanIntersection(selectedIds[0], selectedIds[1]));
      } else if (selectedIds.length > 2) {
        await runCommand(() => ps.booleanIntersectionMany(selectedIds));
      }
      return;
    case APP_COMMANDS.TOOLS_BOOLEAN_WELD:
      if (unlockedSelection && booleanCompatibleSelection) await runCommand(() => ps.booleanWeld(selectedIds));
      return;
    case APP_COMMANDS.TOOLS_BOOLEAN_ASSISTANT:
      if (unlockedSelection && booleanCompatibleSelection && selectedIds.length === 2) {
        if (dialogActions.openBooleanAssistant) {
          dialogActions.openBooleanAssistant(selectedIds);
        } else {
          window.dispatchEvent(new CustomEvent<string[]>(BOOLEAN_ASSISTANT_OPEN_EVENT, { detail: selectedIds }));
        }
      }
      return;
    case APP_COMMANDS.ARRANGE_TWO_POINT_ROTATE_SCALE:
      if (unlockedSelection && requireTransform('scale') && requireTransform('rotation')) {
        ui.setActiveTool('two_point_rotate_scale');
      }
      return;
    case APP_COMMANDS.ARRANGE_ALIGN_LEFT:
      if (canAlign) await runCommand(() => ps.alignObjects(selectedIds, 'left'));
      return;
    case APP_COMMANDS.ARRANGE_ALIGN_RIGHT:
      if (canAlign) await runCommand(() => ps.alignObjects(selectedIds, 'right'));
      return;
    case APP_COMMANDS.ARRANGE_ALIGN_TOP:
      if (canAlign) await runCommand(() => ps.alignObjects(selectedIds, 'top'));
      return;
    case APP_COMMANDS.ARRANGE_ALIGN_BOTTOM:
      if (canAlign) await runCommand(() => ps.alignObjects(selectedIds, 'bottom'));
      return;
    case APP_COMMANDS.ARRANGE_ALIGN_CENTERS:
      if (canAlign) await runCommand(() => ps.alignObjects(selectedIds, 'centers_xy'));
      return;
    case APP_COMMANDS.ARRANGE_ALIGN_CENTER_HORIZONTAL:
      if (canAlign) await runCommand(() => ps.alignObjects(selectedIds, 'centers_h'));
      return;
    case APP_COMMANDS.ARRANGE_ALIGN_CENTER_VERTICAL:
      if (canAlign) await runCommand(() => ps.alignObjects(selectedIds, 'centers_v'));
      return;
    case APP_COMMANDS.ARRANGE_DISTRIBUTE_HORIZONTAL:
    case APP_COMMANDS.ARRANGE_DISTRIBUTE_H_CENTERED:
      if (canDistribute) await runCommand(() => ps.distributeObjects(selectedIds, 'h_centered'));
      return;
    case APP_COMMANDS.ARRANGE_DISTRIBUTE_VERTICAL:
    case APP_COMMANDS.ARRANGE_DISTRIBUTE_V_CENTERED:
      if (canDistribute) await runCommand(() => ps.distributeObjects(selectedIds, 'v_centered'));
      return;
    case APP_COMMANDS.ARRANGE_DISTRIBUTE_H_SPACED:
      if (canDistribute) await runCommand(() => ps.distributeObjects(selectedIds, 'h_spaced'));
      return;
    case APP_COMMANDS.ARRANGE_DISTRIBUTE_V_SPACED:
      if (canDistribute) await runCommand(() => ps.distributeObjects(selectedIds, 'v_spaced'));
      return;
    case APP_COMMANDS.ARRANGE_FRONT:
      if (unlockedSelection && selectedIds.length === 1) await runCommand(() => ps.pushDrawOrder(selectedIds[0], 'front'));
      return;
    case APP_COMMANDS.ARRANGE_FORWARD:
      if (unlockedSelection && selectedIds.length === 1) await runCommand(() => ps.pushDrawOrder(selectedIds[0], 'forward'));
      return;
    case APP_COMMANDS.ARRANGE_BACKWARD:
      if (unlockedSelection && selectedIds.length === 1) await runCommand(() => ps.pushDrawOrder(selectedIds[0], 'backward'));
      return;
    case APP_COMMANDS.ARRANGE_BACK:
      if (unlockedSelection && selectedIds.length === 1) await runCommand(() => ps.pushDrawOrder(selectedIds[0], 'back'));
      return;
    case APP_COMMANDS.ARRANGE_FLIP_HORIZONTAL:
      if (unlockedSelection && requireTransform('scale')) await runCommand(() => ps.flipObjects(selectedIds, 'horizontal'));
      return;
    case APP_COMMANDS.ARRANGE_FLIP_VERTICAL:
      if (unlockedSelection && requireTransform('scale')) await runCommand(() => ps.flipObjects(selectedIds, 'vertical'));
      return;
    case APP_COMMANDS.ARRANGE_ROTATE_CW:
      if (unlockedSelection && requireTransform('rotation')) await runCommand(() => ps.rotateObjects(selectedIds, 90));
      return;
    case APP_COMMANDS.ARRANGE_ROTATE_CCW:
      if (unlockedSelection && requireTransform('rotation')) await runCommand(() => ps.rotateObjects(selectedIds, -90));
      return;
    case APP_COMMANDS.ARRANGE_MIRROR_ACROSS_LINE:
      if (unlockedSelection && selectedIds.length >= 2) await runCommand(() => ps.mirrorAcrossLine());
      return;
    case APP_COMMANDS.ARRANGE_GRID_ARRAY:
      if (unlockedSelection) dialogActions.openGridArray?.(selectedIds);
      return;
    case APP_COMMANDS.ARRANGE_CIRCULAR_ARRAY:
      if (unlockedSelection) dialogActions.openCircularArray?.(selectedIds);
      return;
    case APP_COMMANDS.ARRANGE_MAKE_SAME_WIDTH:
      if (selectedIds.length >= 2) await runCommand(() => ps.makeSameSize('width', false));
      return;
    case APP_COMMANDS.ARRANGE_MAKE_SAME_HEIGHT:
      if (selectedIds.length >= 2) await runCommand(() => ps.makeSameSize('height', false));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_H_TOGETHER:
      if (canMoveTogether) await runCommand(() => ps.moveObjectsTogether('horizontal'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_V_TOGETHER:
      if (canMoveTogether) await runCommand(() => ps.moveObjectsTogether('vertical'));
      return;
    case APP_COMMANDS.ARRANGE_DOCK_LEFT:
      if (unlockedSelection) await runCommand(() => ps.dockObjects(selectedIds, 'left', ui.dockSettings));
      return;
    case APP_COMMANDS.ARRANGE_DOCK_RIGHT:
      if (unlockedSelection) await runCommand(() => ps.dockObjects(selectedIds, 'right', ui.dockSettings));
      return;
    case APP_COMMANDS.ARRANGE_DOCK_UP:
      if (unlockedSelection) await runCommand(() => ps.dockObjects(selectedIds, 'up', ui.dockSettings));
      return;
    case APP_COMMANDS.ARRANGE_DOCK_DOWN:
      if (unlockedSelection) await runCommand(() => ps.dockObjects(selectedIds, 'down', ui.dockSettings));
      return;
    case APP_COMMANDS.ARRANGE_DOCK:
      if (hasSelection) dialogActions.openDock?.(selectedIds);
      return;
    case APP_COMMANDS.ARRANGE_BREAK_APART:
      if (selectedIds.length === 1 && unlockedSelection) await runCommand(() => ps.breakApart(selectedIds[0]));
      return;
    case APP_COMMANDS.ARRANGE_COPY_ALONG_PATH: {
      const guide = ps.project ? pickLastSelectedVectorGuide(selectedIds, ps.project.objects) : null;
      const sourceIds = selectedIds.filter((id) => id !== guide?.id);
      if (unlockedSelection && guide && sourceIds.length > 0) dialogActions.openCopyAlongPath?.(sourceIds, guide.id);
      return;
    }
    case APP_COMMANDS.ARRANGE_RUBBER_BAND_OUTLINE:
      // Shelved for beta until this creates a tighter, geometry-aware outline.
      return;
    case APP_COMMANDS.ARRANGE_NEST_SELECTED:
      if (unlockedSelection) {
        if (dialogActions.openNest) {
          dialogActions.openNest(selectedIds);
        } else {
          await runCommand(() => nestSelected());
        }
      }
      return;
    case APP_COMMANDS.ARRANGE_MOVE_TO_LASER_POSITION:
      if (unlockedSelection) await runCommand(() => moveSelectedToLaserPosition());
      return;
    case APP_COMMANDS.ARRANGE_MOVE_TO_PAGE_CENTER:
      if (unlockedSelection) await runCommand(() => moveSelectedToPageAnchor('center'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_TO_UPPER_LEFT:
      if (unlockedSelection) await runCommand(() => moveSelectedToPageAnchor('upper_left'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_TO_UPPER_RIGHT:
      if (unlockedSelection) await runCommand(() => moveSelectedToPageAnchor('upper_right'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_TO_LOWER_LEFT:
      if (unlockedSelection) await runCommand(() => moveSelectedToPageAnchor('lower_left'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_TO_LOWER_RIGHT:
      if (unlockedSelection) await runCommand(() => moveSelectedToPageAnchor('lower_right'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_TO_LEFT:
      if (unlockedSelection) await runCommand(() => moveSelectedToPageAnchor('left'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_TO_RIGHT:
      if (unlockedSelection) await runCommand(() => moveSelectedToPageAnchor('right'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_TO_TOP:
      if (unlockedSelection) await runCommand(() => moveSelectedToPageAnchor('top'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_TO_BOTTOM:
      if (unlockedSelection) await runCommand(() => moveSelectedToPageAnchor('bottom'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_CENTER:
      if (hasSelection) await runCommand(() => moveLaserToSelection('center'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_UPPER_LEFT:
      if (hasSelection) await runCommand(() => moveLaserToSelection('upper_left'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_UPPER_RIGHT:
      if (hasSelection) await runCommand(() => moveLaserToSelection('upper_right'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_LOWER_LEFT:
      if (hasSelection) await runCommand(() => moveLaserToSelection('lower_left'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_LOWER_RIGHT:
      if (hasSelection) await runCommand(() => moveLaserToSelection('lower_right'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_LEFT:
      if (hasSelection) await runCommand(() => moveLaserToSelection('left'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_RIGHT:
      if (hasSelection) await runCommand(() => moveLaserToSelection('right'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_TOP:
      if (hasSelection) await runCommand(() => moveLaserToSelection('top'));
      return;
    case APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_BOTTOM:
      if (hasSelection) await runCommand(() => moveLaserToSelection('bottom'));
      return;
    case APP_COMMANDS.ARRANGE_JOG_LASER_LEFT:
      await runCommand(() => jogLaser('left'));
      return;
    case APP_COMMANDS.ARRANGE_JOG_LASER_RIGHT:
      await runCommand(() => jogLaser('right'));
      return;
    case APP_COMMANDS.ARRANGE_JOG_LASER_UP:
      await runCommand(() => jogLaser('up'));
      return;
    case APP_COMMANDS.ARRANGE_JOG_LASER_DOWN:
      await runCommand(() => jogLaser('down'));
      return;
    case APP_COMMANDS.ARRANGE_LOCK:
      if (unlockedSelectedIds.length > 0) await runCommand(() => ps.lockObjects(unlockedSelectedIds));
      return;
    case APP_COMMANDS.ARRANGE_UNLOCK:
      if (lockedSelectedIds.length > 0) await runCommand(() => ps.unlockObjects(lockedSelectedIds));
      return;
    case APP_COMMANDS.WINDOW_SIDE_PANELS:
      ui.toggleSidePanels();
      return;
    case APP_COMMANDS.VIEW_CAPTURE_CAMERA:
      runCameraCapture();
      return;
    case APP_COMMANDS.WINDOW_PREVIEW:
      if (ps.project) preview.togglePreview();
      return;
    case APP_COMMANDS.WINDOW_REFRESH_PREVIEW:
      if (ps.project) await runCommand(() => preview.refreshPreview());
      return;
    case APP_COMMANDS.WINDOW_ZOOM_TO_PAGE:
      zoomToPage();
      return;
    case APP_COMMANDS.WINDOW_ZOOM_IN:
      if (ps.project) ui.zoomIn();
      return;
    case APP_COMMANDS.WINDOW_ZOOM_OUT:
      if (ps.project) ui.zoomOut();
      return;
    case APP_COMMANDS.WINDOW_FRAME_SELECTION:
      frameSelection();
      return;
    case APP_COMMANDS.WINDOW_SMOOTH_EDGES: {
      const enabled = !ui.smoothEdges;
      ui.setSmoothEdges(enabled);
      await runCommand(() => useAppStore.getState().updateSettings({ antialiasing: enabled }));
      return;
    }
    case APP_COMMANDS.WINDOW_TOGGLE_OPERATION_WIREFRAME:
      ui.toggleOperationWireframe();
      await persistArtworkDisplayMode(useUiStore.getState().artworkDisplayMode);
      return;
    case APP_COMMANDS.WINDOW_RESET_LAYOUT:
      ui.resetLayout();
      return;
    case APP_COMMANDS.TOOLS_CONNECTION_DIAGNOSTICS:
      ui.showPanel('connection_diagnostics');
      return;
    case APP_COMMANDS.HELP_REPORT_BUG:
      dialogActions.openReportBug?.();
      return;
    default:
      return;
  }
}

export function getAppCommandState(): NativeMenuStateUpdate {
  const ps = useProjectStore.getState();
  const ui = useUiStore.getState();
  const preview = usePreviewStore.getState();
  const undo = useUndoStore.getState();
  const recentFiles = useAppStore.getState().settings?.recent_files ?? [];
  const customHotkeys = useAppStore.getState().settings?.custom_hotkeys ?? {};
  const projectLoaded = ps.project !== null;
  const designMode = ui.workspaceMode === 'design';
  const machine = useMachineStore.getState();
  const galvo = activeMachineIsGalvo(machine);
  const canPositionLaser = ui.workspaceMode === 'run'
    && !galvo
    && machine.sessionState === 'ready'
    && machine.machineStatus?.run_state === 'idle';
  const selectedIds = ps.selectedObjectIds;
  const selectedObjects = ps.project?.objects.filter((object) => selectedIds.includes(object.id)) ?? [];
  const hasSelection = selectedIds.length > 0;
  const unlockedSelection = selectedObjects.length > 0 && selectedObjects.every((object) => !object.locked);
  const hasLockedSelection = selectedObjects.some((object) => object.locked);
  const hasUnlockedSelection = selectedObjects.some((object) => !object.locked);
  const singleSelection = selectedObjects.length === 1 ? selectedObjects[0] : null;
  const allObjects = ps.project?.objects ?? [];
  // Image editing/replacement acts on an owned raster asset. A virtual clone
  // resolves visually to a raster but does not own an asset that these
  // commands can replace, refresh, trace, or adjust.
  const rasterSelected = singleSelection?.data.type === 'raster_image';
  const refreshableRasterSelected = imageObjectHasSourcePath(singleSelection, ps.project?.assets ?? []);
  const vectorSelection = selectedObjects.length > 0
    && selectedObjects.every((object) => {
      const type = resolveEffectiveData(object, allObjects)?.type;
      return type === 'vector_path' || type === 'shape' || type === 'text' || type === 'polygon' || type === 'star';
    });
  const effectiveType = (object: (typeof selectedObjects)[number]) => resolveEffectiveData(object, allObjects)?.type;
  const isVectorType = (type: string | undefined) =>
    type === 'vector_path' || type === 'shape' || type === 'polygon' || type === 'star';
  const selectedTextObject = selectedObjects.find((object) => effectiveType(object) === 'text') ?? null;
  const selectedRasterObject = selectedObjects.find((object) => effectiveType(object) === 'raster_image') ?? null;
  const selectedPathObject = selectedObjects.find((object) => isVectorType(effectiveType(object))) ?? null;
  const selectedMaskObjects = selectedObjects.filter((object) => isVectorType(effectiveType(object)));
  const singleVectorSelection = singleSelection !== null && unlockedSelection && vectorSelection;
  const singleClosedVectorCompatibleSelection =
    singleSelection !== null && isClosedVectorCompatible(singleSelection, allObjects);
  const booleanCompatibleSelection = selectedObjects.length >= 2
    && selectedObjects.every((object) => isBooleanCompatible(object, allObjects));
  const canBoolean = selectedObjects.length === 2 && unlockedSelection && booleanCompatibleSelection;
  const canWeld = unlockedSelection && booleanCompatibleSelection;
  const canApplyPathToText = unlockedSelection && selectedObjects.length === 2
    && Boolean(selectedTextObject && selectedPathObject && selectedTextObject.id !== selectedPathObject.id);
  const canApplyMaskToImage = unlockedSelection && selectedRasterObject !== null
    && selectedMaskObjects.some((object) =>
      object.id !== selectedRasterObject?.id && isClosedVectorCompatible(object, allObjects)
    );
  const canCropImage = unlockedSelection && selectedObjects.length === 2
    && Boolean(selectedRasterObject && selectedPathObject && selectedRasterObject.id !== selectedPathObject.id);
  const deformCompatibleSelection = selectedObjects.length > 0
    && selectedObjects.every((object) => isMeshDeformCompatible(object, allObjects));
  const canAlign = selectedIds.length >= 2 && selectedObjects.some((object) => !object.locked);
  const canDistribute = selectedIds.length >= 3 && selectedObjects.some((object) => !object.locked);
  const canMoveTogether = selectedIds.length >= 2 && selectedObjects.some((object) => !object.locked);
  const canAutoGroup = selectedIds.length >= 2 && findAutoGroupCandidates(ps.project, selectedIds).length > 0;
  const transformLocks = effectiveTransformLocks(selectedObjects);
  const canScale = !isTransformLocked(transformLocks, 'scale');
  const canRotate = !isTransformLocked(transformLocks, 'rotation');
  const accel = (id: AppCommandId) => nativeAcceleratorForCommand(id, customHotkeys);
  const artworkDisplayItems = WINDOW_ARTWORK_DISPLAY_ITEMS.map((item) => ({
    id: item.commandId,
    enabled: true,
    checked: ui.artworkDisplayMode === item.mode,
  }));
  const viewItems = [
    { id: APP_COMMANDS.VIEW_TOGGLE_GRID, enabled: true, checked: ui.gridVisible, accelerator: accel(APP_COMMANDS.VIEW_TOGGLE_GRID) },
    { id: APP_COMMANDS.VIEW_TOGGLE_SNAP_TO_GRID, enabled: true, checked: ui.snapToGrid, accelerator: accel(APP_COMMANDS.VIEW_TOGGLE_SNAP_TO_GRID) },
    { id: APP_COMMANDS.VIEW_TOGGLE_SNAP_TO_OBJECTS, enabled: true, checked: ui.snapToObjects, accelerator: accel(APP_COMMANDS.VIEW_TOGGLE_SNAP_TO_OBJECTS) },
  ];
  const activePanelLayout = getWorkspacePanelLayout(ui.panelLayout, ui.workspaceMode);
  const panelItems = WINDOW_PANEL_MENU_ITEMS.map((item) => ({
    id: item.commandId,
    enabled: !panelUnusedByMachine(item.panelId, galvo),
    checked: !activePanelLayout.hiddenPanelIds.includes(item.panelId),
  }));
  const toolbarItems = WINDOW_TOOLBAR_MENU_ITEMS.map((item) => ({
    id: item.commandId,
    enabled: true,
    checked: ui.panelLayout.toolbarVisibility[item.toolbarId],
  }));
  const toolsSelectAccelerator = accel(APP_COMMANDS.TOOLS_SELECT);
  const displayLanguage = useAppStore.getState().settings?.display_language ?? DEFAULT_LOCALE;
  const languageItems = SUPPORTED_LOCALES.map((code) => ({
    id: `language.${code}` as AppCommandId,
    enabled: true,
    checked: code === displayLanguage,
  }));

  return {
    recentFiles: recentFiles.map((file) => ({ name: file.name, path: file.path })),
    items: [
      ...nativeAcceleratorUpdates(customHotkeys),
      ...viewItems,
      { id: APP_COMMANDS.FILE_SAVE_PROCESSED_BITMAP, enabled: selectedRasterImageId() !== null },
      { id: APP_COMMANDS.ARRANGE_MAKE_SAME_WIDTH, enabled: selectedIds.length >= 2 },
      { id: APP_COMMANDS.ARRANGE_MAKE_SAME_HEIGHT, enabled: selectedIds.length >= 2 },
      { id: APP_COMMANDS.ARRANGE_DISTRIBUTE_HORIZONTAL, enabled: designMode && canDistribute },
      { id: APP_COMMANDS.ARRANGE_DISTRIBUTE_VERTICAL, enabled: designMode && canDistribute },
      { id: APP_COMMANDS.FILE_SAVE, enabled: projectLoaded, accelerator: accel(APP_COMMANDS.FILE_SAVE) },
      { id: APP_COMMANDS.FILE_SAVE_AS, enabled: projectLoaded, accelerator: accel(APP_COMMANDS.FILE_SAVE_AS) },
      {
        id: APP_COMMANDS.FILE_EXPORT,
        enabled: projectLoaded,
        title: i18n.t(hasSelection ? 'menus.file.export_selection' : 'menus.file.export'),
        accelerator: projectLoaded && !ui.textEditObjectId
          ? nativeAcceleratorForCommand(APP_COMMANDS.FILE_EXPORT, customHotkeys)
          : null,
      },
      {
        id: APP_COMMANDS.FILE_SAVE_MACHINE_FILES,
        enabled: !galvo && projectLoaded && preview.state !== 'generating',
        title: (() => {
          const activeProfile = machine.profiles.find((p) => p.id === machine.activeProfileId);
          const exportTarget = machineFileExportTarget(
            activeProfile,
            machine.connectionPreview ? null : machine.runtimeControllerModel,
          );
          return i18n.t(exportTarget?.menuLabelKey ?? 'menus.laser_tools.save_machine_files');
        })(),
        accelerator: accel(APP_COMMANDS.FILE_SAVE_MACHINE_FILES),
      },
      { id: APP_COMMANDS.LASER_FOCUS_TEST, enabled: supportsFocusTest(machine) },
      { id: APP_COMMANDS.LASER_PRINT_AND_CUT, enabled: !galvo && projectLoaded },
      { id: APP_COMMANDS.LASER_PIN_POINT_POSITIONING, enabled: projectLoaded },
      { id: APP_COMMANDS.FILE_PRINT, enabled: projectLoaded, accelerator: accel(APP_COMMANDS.FILE_PRINT) },
      { id: APP_COMMANDS.FILE_IMPORT, enabled: projectLoaded, accelerator: accel(APP_COMMANDS.FILE_IMPORT) },
      { id: APP_COMMANDS.FILE_NOTES, enabled: projectLoaded, title: i18n.t('menus.file.project_notes') },
      { id: APP_COMMANDS.EDIT_UNDO, enabled: designMode && undo.canUndo, accelerator: accel(APP_COMMANDS.EDIT_UNDO) },
      { id: APP_COMMANDS.EDIT_REDO, enabled: designMode && undo.canRedo, accelerator: accel(APP_COMMANDS.EDIT_REDO) },
      { id: APP_COMMANDS.EDIT_SELECT_ALL, enabled: projectLoaded, accelerator: accel(APP_COMMANDS.EDIT_SELECT_ALL) },
      { id: APP_COMMANDS.EDIT_INVERT_SELECTION, enabled: projectLoaded && ui.activeTool !== 'node', accelerator: accel(APP_COMMANDS.EDIT_INVERT_SELECTION) },
      { id: APP_COMMANDS.EDIT_CUT, enabled: designMode && unlockedSelection, accelerator: accel(APP_COMMANDS.EDIT_CUT) },
      { id: APP_COMMANDS.EDIT_COPY, enabled: hasSelection, accelerator: accel(APP_COMMANDS.EDIT_COPY) },
      // Paste must stay enabled whenever a project is open: the system
      // clipboard may hold an image/SVG the app can't detect synchronously,
      // and on macOS a disabled native menu item swallows Cmd+V entirely.
      // The handler falls through to the system clipboard when the in-app
      // clipboard is empty. Paste In Place is in-app-clipboard only.
      { id: APP_COMMANDS.EDIT_PASTE, enabled: designMode && projectLoaded, accelerator: accel(APP_COMMANDS.EDIT_PASTE) },
      { id: APP_COMMANDS.EDIT_PASTE_IN_PLACE, enabled: designMode && projectLoaded && ui.activeTool !== 'node' && ui.hasClipboard, accelerator: accel(APP_COMMANDS.EDIT_PASTE_IN_PLACE) },
      { id: APP_COMMANDS.EDIT_DUPLICATE, enabled: designMode && unlockedSelection, accelerator: accel(APP_COMMANDS.EDIT_DUPLICATE) },
      { id: APP_COMMANDS.EDIT_DELETE, enabled: designMode && unlockedSelection, accelerator: accel(APP_COMMANDS.EDIT_DELETE) },
      { id: APP_COMMANDS.EDIT_SETTINGS, enabled: true },
      { id: APP_COMMANDS.EDIT_CONVERT_TO_PATH, enabled: designMode && singleVectorSelection, accelerator: accel(APP_COMMANDS.EDIT_CONVERT_TO_PATH) },
      { id: APP_COMMANDS.EDIT_CONVERT_TO_BITMAP, enabled: designMode && singleVectorSelection, accelerator: accel(APP_COMMANDS.EDIT_CONVERT_TO_BITMAP) },
      { id: APP_COMMANDS.EDIT_EXTRACT_NODES_TO_PATH, enabled: designMode && ui.activeTool === 'node' && singleVectorSelection },
      { id: APP_COMMANDS.EDIT_CLOSE_PATH, enabled: designMode && unlockedSelection && vectorSelection, accelerator: accel(APP_COMMANDS.EDIT_CLOSE_PATH) },
      { id: APP_COMMANDS.EDIT_CLOSE_SELECTED_PATHS_WITH_TOLERANCE, enabled: designMode && unlockedSelection && vectorSelection },
      { id: APP_COMMANDS.EDIT_AUTO_JOIN_SELECTED_SHAPES, enabled: designMode && unlockedSelection && vectorSelection, accelerator: accel(APP_COMMANDS.EDIT_AUTO_JOIN_SELECTED_SHAPES) },
      { id: APP_COMMANDS.EDIT_CLOSE_AND_JOIN, enabled: designMode && unlockedSelection && selectedObjects.length >= 2 && vectorSelection },
      { id: APP_COMMANDS.EDIT_OPTIMIZE_SELECTED_SHAPES, enabled: designMode && unlockedSelection && vectorSelection, accelerator: accel(APP_COMMANDS.EDIT_OPTIMIZE_SELECTED_SHAPES) },
      { id: APP_COMMANDS.EDIT_DELETE_DUPLICATES, enabled: designMode && projectLoaded, accelerator: accel(APP_COMMANDS.EDIT_DELETE_DUPLICATES) },
      { id: APP_COMMANDS.EDIT_SELECT_OPEN_SHAPES, enabled: projectLoaded },
      { id: APP_COMMANDS.EDIT_SELECT_OPEN_SHAPES_SET_TO_FILL, enabled: projectLoaded },
      { id: APP_COMMANDS.EDIT_SELECT_ALL_SHAPES_IN_CURRENT_LAYER, enabled: projectLoaded && ps.selectedLayerId !== null },
      { id: APP_COMMANDS.EDIT_SELECT_CONTAINED_SHAPES, enabled: singleClosedVectorCompatibleSelection },
      { id: APP_COMMANDS.EDIT_SELECT_SHAPES_SMALLER_THAN_SELECTED, enabled: hasSelection },
      { id: APP_COMMANDS.EDIT_SELECT_SIMILAR_LAYER, enabled: hasSelection },
      { id: APP_COMMANDS.EDIT_SELECT_SIMILAR_TYPE, enabled: hasSelection },
      { id: APP_COMMANDS.EDIT_SELECT_SIMILAR_SIZE, enabled: hasSelection },
      { id: APP_COMMANDS.EDIT_SELECT_SIMILAR_OPERATION, enabled: hasSelection },
      { id: APP_COMMANDS.EDIT_SELECT_SIMILAR_CIRCLE_DIAMETER, enabled: hasSelection },
      { id: APP_COMMANDS.EDIT_SELECT_SIMILAR_OPEN_CLOSED, enabled: hasSelection },
      { id: APP_COMMANDS.EDIT_IMAGE_REFRESH, enabled: designMode && unlockedSelection && refreshableRasterSelected },
      { id: APP_COMMANDS.EDIT_IMAGE_REPLACE, enabled: designMode && unlockedSelection && rasterSelected },
      { id: APP_COMMANDS.EDIT_IMAGE_REPLACE_TO_FIT, enabled: designMode && unlockedSelection && rasterSelected },
      { id: APP_COMMANDS.ARRANGE_GROUP, enabled: designMode && selectedObjects.length >= 2 && unlockedSelection, accelerator: accel(APP_COMMANDS.ARRANGE_GROUP) },
      {
        id: APP_COMMANDS.ARRANGE_UNGROUP,
        enabled: designMode && singleSelection?.data.type === 'group' && unlockedSelection,
        accelerator: accel(APP_COMMANDS.ARRANGE_UNGROUP),
      },
      { id: APP_COMMANDS.ARRANGE_AUTO_GROUP, enabled: designMode && unlockedSelection && canAutoGroup },
      {
        id: APP_COMMANDS.TOOLS_SELECT,
        enabled: projectLoaded,
        accelerator: ui.activeTool === 'node' && toolsSelectAccelerator === 'Esc'
          ? null
          : toolsSelectAccelerator,
      },
      { id: APP_COMMANDS.TOOLS_LINE, enabled: designMode && projectLoaded, accelerator: accel(APP_COMMANDS.TOOLS_LINE) },
      { id: APP_COMMANDS.TOOLS_RECTANGLE, enabled: designMode && projectLoaded, accelerator: accel(APP_COMMANDS.TOOLS_RECTANGLE) },
      { id: APP_COMMANDS.TOOLS_ELLIPSE, enabled: designMode && projectLoaded, accelerator: accel(APP_COMMANDS.TOOLS_ELLIPSE) },
      { id: APP_COMMANDS.TOOLS_TRIANGLE, enabled: designMode && projectLoaded },
      { id: APP_COMMANDS.TOOLS_PENTAGON, enabled: designMode && projectLoaded },
      { id: APP_COMMANDS.TOOLS_POLYGON, enabled: designMode && projectLoaded },
      { id: APP_COMMANDS.TOOLS_OCTAGON, enabled: designMode && projectLoaded },
      { id: APP_COMMANDS.TOOLS_STAR, enabled: designMode && projectLoaded },
      { id: APP_COMMANDS.TOOLS_DUAL_STAR, enabled: designMode && projectLoaded },
      { id: APP_COMMANDS.TOOLS_NODE, enabled: designMode && projectLoaded, accelerator: accel(APP_COMMANDS.TOOLS_NODE) },
      { id: APP_COMMANDS.TOOLS_TRIM, enabled: designMode && projectLoaded, accelerator: accel(APP_COMMANDS.TOOLS_TRIM) },
      { id: APP_COMMANDS.TOOLS_TABS, enabled: designMode && projectLoaded, accelerator: accel(APP_COMMANDS.TOOLS_TABS) },
      { id: APP_COMMANDS.TOOLS_TEXT, enabled: designMode && projectLoaded, accelerator: accel(APP_COMMANDS.TOOLS_TEXT) },
      { id: APP_COMMANDS.TOOLS_POSITION_LASER, enabled: projectLoaded && canPositionLaser, accelerator: accel(APP_COMMANDS.TOOLS_POSITION_LASER) },
      { id: APP_COMMANDS.TOOLS_MEASURE, enabled: projectLoaded, accelerator: accel(APP_COMMANDS.TOOLS_MEASURE) },
      { id: APP_COMMANDS.TOOLS_PERSONALIZE_TEXT, enabled: designMode && singleSelection?.data.type === 'text' && unlockedSelection },
      { id: APP_COMMANDS.TOOLS_BARCODE, enabled: designMode && projectLoaded },
      { id: APP_COMMANDS.TOOLS_OFFSET, enabled: designMode && unlockedSelection, accelerator: accel(APP_COMMANDS.TOOLS_OFFSET) },
      { id: APP_COMMANDS.TOOLS_BOOLEAN_WELD, enabled: designMode && canWeld, accelerator: accel(APP_COMMANDS.TOOLS_BOOLEAN_WELD) },
      { id: APP_COMMANDS.TOOLS_BOOLEAN_UNION, enabled: designMode && canWeld, accelerator: accel(APP_COMMANDS.TOOLS_BOOLEAN_UNION) },
      { id: APP_COMMANDS.TOOLS_BOOLEAN_SUBTRACT, enabled: designMode && canWeld, accelerator: accel(APP_COMMANDS.TOOLS_BOOLEAN_SUBTRACT) },
      { id: APP_COMMANDS.TOOLS_BOOLEAN_INTERSECTION, enabled: designMode && canWeld, accelerator: accel(APP_COMMANDS.TOOLS_BOOLEAN_INTERSECTION) },
      { id: APP_COMMANDS.TOOLS_BOOLEAN_ASSISTANT, enabled: designMode && canBoolean, accelerator: accel(APP_COMMANDS.TOOLS_BOOLEAN_ASSISTANT) },
      { id: APP_COMMANDS.TOOLS_CUT_SHAPES, enabled: designMode && canWeld, accelerator: accel(APP_COMMANDS.TOOLS_CUT_SHAPES) },
      { id: APP_COMMANDS.TOOLS_ADJUST_IMAGE, enabled: designMode && unlockedSelection && rasterSelected, accelerator: accel(APP_COMMANDS.TOOLS_ADJUST_IMAGE) },
      { id: APP_COMMANDS.TOOLS_TRACE_IMAGE, enabled: designMode && unlockedSelection && rasterSelected, accelerator: accel(APP_COMMANDS.TOOLS_TRACE_IMAGE) },
      { id: APP_COMMANDS.TOOLS_APPLY_PATH_TO_TEXT, enabled: designMode && canApplyPathToText },
      { id: APP_COMMANDS.TOOLS_APPLY_MASK_TO_IMAGE, enabled: designMode && canApplyMaskToImage },
      { id: APP_COMMANDS.TOOLS_CROP_IMAGE, enabled: designMode && canCropImage },
      { id: APP_COMMANDS.TOOLS_WARP_SELECTION, enabled: designMode && deformCompatibleSelection && unlockedSelection },
      { id: APP_COMMANDS.TOOLS_DEFORM_SELECTION, enabled: designMode && deformCompatibleSelection && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_ALIGN_CENTERS, enabled: designMode && canAlign },
      { id: APP_COMMANDS.ARRANGE_ALIGN_LEFT, enabled: designMode && canAlign },
      { id: APP_COMMANDS.ARRANGE_ALIGN_RIGHT, enabled: designMode && canAlign },
      { id: APP_COMMANDS.ARRANGE_ALIGN_TOP, enabled: designMode && canAlign },
      { id: APP_COMMANDS.ARRANGE_ALIGN_BOTTOM, enabled: designMode && canAlign },
      { id: APP_COMMANDS.ARRANGE_ALIGN_CENTER_VERTICAL, enabled: designMode && canAlign, accelerator: accel(APP_COMMANDS.ARRANGE_ALIGN_CENTER_VERTICAL) },
      { id: APP_COMMANDS.ARRANGE_ALIGN_CENTER_HORIZONTAL, enabled: designMode && canAlign, accelerator: accel(APP_COMMANDS.ARRANGE_ALIGN_CENTER_HORIZONTAL) },
      { id: APP_COMMANDS.ARRANGE_DISTRIBUTE_V_SPACED, enabled: designMode && canDistribute },
      { id: APP_COMMANDS.ARRANGE_DISTRIBUTE_V_CENTERED, enabled: designMode && canDistribute },
      { id: APP_COMMANDS.ARRANGE_DISTRIBUTE_H_SPACED, enabled: designMode && canDistribute },
      { id: APP_COMMANDS.ARRANGE_DISTRIBUTE_H_CENTERED, enabled: designMode && canDistribute },
      { id: APP_COMMANDS.ARRANGE_FRONT, enabled: designMode && singleSelection !== null && unlockedSelection, accelerator: accel(APP_COMMANDS.ARRANGE_FRONT) },
      { id: APP_COMMANDS.ARRANGE_FORWARD, enabled: designMode && singleSelection !== null && unlockedSelection, accelerator: accel(APP_COMMANDS.ARRANGE_FORWARD) },
      { id: APP_COMMANDS.ARRANGE_BACKWARD, enabled: designMode && singleSelection !== null && unlockedSelection, accelerator: accel(APP_COMMANDS.ARRANGE_BACKWARD) },
      { id: APP_COMMANDS.ARRANGE_BACK, enabled: designMode && singleSelection !== null && unlockedSelection, accelerator: accel(APP_COMMANDS.ARRANGE_BACK) },
      { id: APP_COMMANDS.ARRANGE_FLIP_HORIZONTAL, enabled: designMode && unlockedSelection && canScale, accelerator: accel(APP_COMMANDS.ARRANGE_FLIP_HORIZONTAL) },
      { id: APP_COMMANDS.ARRANGE_FLIP_VERTICAL, enabled: designMode && unlockedSelection && canScale, accelerator: accel(APP_COMMANDS.ARRANGE_FLIP_VERTICAL) },
      { id: APP_COMMANDS.ARRANGE_MIRROR_ACROSS_LINE, enabled: designMode && selectedObjects.length >= 2 && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_ROTATE_CW, enabled: designMode && unlockedSelection && canRotate, accelerator: accel(APP_COMMANDS.ARRANGE_ROTATE_CW) },
      { id: APP_COMMANDS.ARRANGE_ROTATE_CCW, enabled: designMode && unlockedSelection && canRotate, accelerator: accel(APP_COMMANDS.ARRANGE_ROTATE_CCW) },
      { id: APP_COMMANDS.ARRANGE_TWO_POINT_ROTATE_SCALE, enabled: designMode && unlockedSelection && canScale && canRotate, accelerator: accel(APP_COMMANDS.ARRANGE_TWO_POINT_ROTATE_SCALE) },
      { id: APP_COMMANDS.ARRANGE_NEST_SELECTED, enabled: designMode && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_GRID_ARRAY, enabled: designMode && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_CIRCULAR_ARRAY, enabled: designMode && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_H_TOGETHER, enabled: designMode && canMoveTogether, accelerator: accel(APP_COMMANDS.ARRANGE_MOVE_H_TOGETHER) },
      { id: APP_COMMANDS.ARRANGE_MOVE_V_TOGETHER, enabled: designMode && canMoveTogether, accelerator: accel(APP_COMMANDS.ARRANGE_MOVE_V_TOGETHER) },
      { id: APP_COMMANDS.ARRANGE_DOCK_LEFT, enabled: designMode && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_DOCK_RIGHT, enabled: designMode && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_DOCK_UP, enabled: designMode && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_DOCK_DOWN, enabled: designMode && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_TO_LASER_POSITION, enabled: designMode && unlockedSelection && reportedPosition(machine, 'machine_position') !== null },
      { id: APP_COMMANDS.ARRANGE_MOVE_TO_PAGE_CENTER, enabled: designMode && unlockedSelection, accelerator: accel(APP_COMMANDS.ARRANGE_MOVE_TO_PAGE_CENTER) },
      { id: APP_COMMANDS.ARRANGE_MOVE_TO_UPPER_LEFT, enabled: designMode && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_TO_UPPER_RIGHT, enabled: designMode && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_TO_LOWER_LEFT, enabled: designMode && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_TO_LOWER_RIGHT, enabled: designMode && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_TO_LEFT, enabled: designMode && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_TO_RIGHT, enabled: designMode && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_TO_TOP, enabled: designMode && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_TO_BOTTOM, enabled: designMode && unlockedSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_CENTER, enabled: canPositionLaser && hasSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_UPPER_LEFT, enabled: canPositionLaser && hasSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_UPPER_RIGHT, enabled: canPositionLaser && hasSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_LOWER_LEFT, enabled: canPositionLaser && hasSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_LOWER_RIGHT, enabled: canPositionLaser && hasSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_LEFT, enabled: canPositionLaser && hasSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_RIGHT, enabled: canPositionLaser && hasSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_TOP, enabled: canPositionLaser && hasSelection },
      { id: APP_COMMANDS.ARRANGE_MOVE_LASER_TO_SELECTION_BOTTOM, enabled: canPositionLaser && hasSelection },
      { id: APP_COMMANDS.ARRANGE_JOG_LASER_LEFT, enabled: canPositionLaser, accelerator: accel(APP_COMMANDS.ARRANGE_JOG_LASER_LEFT) },
      { id: APP_COMMANDS.ARRANGE_JOG_LASER_RIGHT, enabled: canPositionLaser, accelerator: accel(APP_COMMANDS.ARRANGE_JOG_LASER_RIGHT) },
      { id: APP_COMMANDS.ARRANGE_JOG_LASER_UP, enabled: canPositionLaser, accelerator: accel(APP_COMMANDS.ARRANGE_JOG_LASER_UP) },
      { id: APP_COMMANDS.ARRANGE_JOG_LASER_DOWN, enabled: canPositionLaser, accelerator: accel(APP_COMMANDS.ARRANGE_JOG_LASER_DOWN) },
      { id: APP_COMMANDS.ARRANGE_BREAK_APART, enabled: designMode && singleVectorSelection, accelerator: accel(APP_COMMANDS.ARRANGE_BREAK_APART) },
      { id: APP_COMMANDS.ARRANGE_COPY_ALONG_PATH, enabled: designMode && selectedObjects.length >= 2 && unlockedSelection && vectorSelection },
      { id: APP_COMMANDS.ARRANGE_LOCK, enabled: designMode && hasUnlockedSelection },
      { id: APP_COMMANDS.ARRANGE_UNLOCK, enabled: designMode && hasLockedSelection },
      { id: APP_COMMANDS.WINDOW_SIDE_PANELS, enabled: true, checked: ui.sidePanelsVisible, accelerator: accel(APP_COMMANDS.WINDOW_SIDE_PANELS) },
      { id: APP_COMMANDS.WINDOW_PREVIEW, enabled: projectLoaded, checked: preview.previewWindowOpen, accelerator: accel(APP_COMMANDS.WINDOW_PREVIEW) },
      {
        id: APP_COMMANDS.WINDOW_REFRESH_PREVIEW,
        enabled: projectLoaded && preview.state !== 'generating',
        accelerator: accel(APP_COMMANDS.WINDOW_REFRESH_PREVIEW),
      },
      { id: APP_COMMANDS.WINDOW_ZOOM_TO_PAGE, enabled: projectLoaded, accelerator: accel(APP_COMMANDS.WINDOW_ZOOM_TO_PAGE) },
      { id: APP_COMMANDS.WINDOW_ZOOM_IN, enabled: projectLoaded, accelerator: accel(APP_COMMANDS.WINDOW_ZOOM_IN) },
      { id: APP_COMMANDS.WINDOW_ZOOM_OUT, enabled: projectLoaded, accelerator: accel(APP_COMMANDS.WINDOW_ZOOM_OUT) },
      { id: APP_COMMANDS.WINDOW_FRAME_SELECTION, enabled: hasSelection, accelerator: accel(APP_COMMANDS.WINDOW_FRAME_SELECTION) },
      ...artworkDisplayItems,
      {
        id: APP_COMMANDS.WINDOW_SMOOTH_EDGES,
        enabled: true,
        checked: ui.smoothEdges,
      },
      {
        id: APP_COMMANDS.WINDOW_TOGGLE_OPERATION_WIREFRAME,
        enabled: true,
        accelerator: accel(APP_COMMANDS.WINDOW_TOGGLE_OPERATION_WIREFRAME),
      },
      ...panelItems,
      ...toolbarItems,
      ...languageItems,
    ],
  };
}

export function nativeMenuShortcutKey(event: Pick<KeyboardEvent, 'key' | 'metaKey' | 'altKey' | 'shiftKey'>): string {
  const parts: string[] = [];
  if (event.metaKey) parts.push('meta');
  if (event.altKey) parts.push('alt');
  if (event.shiftKey) parts.push('shift');
  const key = event.key.toLowerCase();
  parts.push(key === '.' ? 'period' : key === ',' ? 'comma' : key.startsWith('arrow') ? key.slice(5) : key);
  return parts.join('+');
}

export function isNativeMenuOwnedShortcut(event: KeyboardEvent, nativeMenuActive = isNativeMenuActive()): boolean {
  if (!nativeMenuActive) return false;
  if (activeElementAcceptsTextInput() || useUiStore.getState().textEditObjectId !== null) return false;
  const customHotkeys = useAppStore.getState().settings?.custom_hotkeys ?? {};
  const commandId = findCommandForKeyboardEvent(event, customHotkeys);
  // The camera capture has no native menu item. A menu shortcut would also
  // take Option+C away from text fields, where it types a letter.
  return commandId !== null && commandId !== APP_COMMANDS.VIEW_CAPTURE_CAMERA;
}

export function setToolFromCommand(tool: ToolType): void {
  useUiStore.getState().setActiveTool(tool);
}

export function resetAppCommandTestState(): void {
  clearClipboard();
}

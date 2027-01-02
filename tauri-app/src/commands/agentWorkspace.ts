import { waitForWorkspacePaint } from '../utils/workspaceFrame';
import { flushSync } from 'react-dom';
import { laserDialogs } from './workspaceControls';
import { runWorkspaceTool } from './agentTools';
import { controlDialog, dialogSnapshot, type DialogRequest } from './dialogControl';
import { getSelectionBounds } from './arrangeActions';
import { withFocusCamera } from '../components/machine/bslUi';
import { expandArrangementSelectionMembers } from '../utils/arrangementSelection';
import { emit } from '@tauri-apps/api/event';
import { getCanvasViewportSize } from '../canvas/canvasViewportRegistry';
import { useNotificationStore } from '../stores/notificationStore';
import { openFeedbackReport } from '../feedbackEvents';
import { useMachineStore } from '../stores/machineStore';
import { useProjectStore } from '../stores/projectStore';
import { useWelcomeStore } from '../stores/welcomeStore';
import { useCameraStore } from '../stores/cameraStore';
import { useUiStore } from '../stores/uiStore';
import { useRemoteHostStore } from '../stores/remoteHostStore';
import { isModalDialogOpen } from '../utils/editableTarget';
import { clipboardCopy, clipboardCut, clipboardPaste, clipboardPasteInPlace, hasClipboardData } from '../utils/clipboard';
import type { AppEvent } from '../types/events';
import { APP_COMMANDS as C, type AppCommandId } from './appCommandIds';
import { executeAppCommand, getAppCommandState, requiresDesignMode } from './appCommands';
import { WINDOW_ARTWORK_DISPLAY_ITEMS, WINDOW_PANEL_MENU_ITEMS, WINDOW_PANEL_NAVIGATION_ITEMS, WINDOW_TOOLBAR_MENU_ITEMS } from './windowMenuDefinitions';

type Action =
  | DialogRequest
  | { kind: 'state' }
  | { kind: 'select'; project_id: string; object_ids: string[]; layer_id?: string | null }
  | { kind: 'view'; show_last_position?: boolean; measured_area?: boolean; flash_layer?: string; zoom?: number; offset?: [number, number]; grid?: boolean; snap_to_grid?: boolean; snap_to_objects?: boolean; side_panels?: boolean; mode?: 'design' | 'run' }
  | { kind: 'action'; project_id: string | null; selected_ids: string[]; action: string };

// Hardware calls go through typed native commands with server-side confirmations.
// Only registered dialog controls can act inside the focused window.
const globalActions = new Set<AppCommandId>([
  C.LANGUAGE_EN, C.LANGUAGE_ENGLISH, C.LANGUAGE_DE, C.LANGUAGE_ES_ES, C.LANGUAGE_ES_419, C.LANGUAGE_FR,
  C.LANGUAGE_IT, C.LANGUAGE_PT_BR, C.LANGUAGE_NL, C.LANGUAGE_PL, C.LANGUAGE_CS, C.LANGUAGE_SV,
  C.LANGUAGE_NB, C.LANGUAGE_DA, C.LANGUAGE_FI, C.LANGUAGE_HU, C.LANGUAGE_TR, C.LANGUAGE_EL,
  C.LANGUAGE_RU, C.LANGUAGE_SL, C.LANGUAGE_JA, C.LANGUAGE_KO, C.LANGUAGE_ZH_CN, C.LANGUAGE_ZH_TW,
  C.APP_ABOUT, C.APP_CHECK_FOR_UPDATES, C.APP_PREFERENCES, C.FILE_OPEN,
  C.EDIT_SETTINGS, C.TOOLS_CONNECTION_DIAGNOSTICS,
  C.HELP_REPORT_BUG, C.HELP_ABOUT, C.HELP_QUICK_HELP, C.HELP_TUTORIALS,
]);
const allowed = new Set<AppCommandId>([
  C.ARRANGE_DOCK, C.EDIT_DELETE_DUPLICATES, C.EDIT_UNDO, C.EDIT_REDO, C.EDIT_DUPLICATE, C.EDIT_DELETE, C.EDIT_CONVERT_TO_PATH,
  C.EDIT_CONVERT_TO_BITMAP, C.EDIT_EXTRACT_NODES_TO_PATH, C.EDIT_CLOSE_PATH,
  C.EDIT_AUTO_JOIN_SELECTED_SHAPES, C.EDIT_CLOSE_AND_JOIN, C.EDIT_OPTIMIZE_SELECTED_SHAPES,
  C.EDIT_CLOSE_SELECTED_PATHS_WITH_TOLERANCE, C.EDIT_SELECT_OPEN_SHAPES_SET_TO_FILL,
  C.EDIT_IMAGE_REFRESH, C.TOOLS_APPLY_PATH_TO_TEXT, C.TOOLS_APPLY_MASK_TO_IMAGE, C.TOOLS_CROP_IMAGE,
  C.TOOLS_WARP_SELECTION, C.TOOLS_DEFORM_SELECTION, C.TOOLS_CUT_SHAPES, C.TOOLS_BOOLEAN_UNION,
  C.TOOLS_BOOLEAN_SUBTRACT, C.TOOLS_BOOLEAN_INTERSECTION, C.TOOLS_BOOLEAN_WELD, C.ARRANGE_GROUP,
  C.ARRANGE_UNGROUP, C.ARRANGE_AUTO_GROUP, C.ARRANGE_TWO_POINT_ROTATE_SCALE, C.ARRANGE_ALIGN_CENTERS,
  C.ARRANGE_ALIGN_LEFT, C.ARRANGE_ALIGN_RIGHT, C.ARRANGE_ALIGN_TOP, C.ARRANGE_ALIGN_BOTTOM,
  C.ARRANGE_ALIGN_CENTER_HORIZONTAL, C.ARRANGE_ALIGN_CENTER_VERTICAL, C.ARRANGE_DISTRIBUTE_HORIZONTAL,
  C.ARRANGE_DISTRIBUTE_VERTICAL, C.ARRANGE_DISTRIBUTE_V_SPACED, C.ARRANGE_DISTRIBUTE_V_CENTERED,
  C.ARRANGE_DISTRIBUTE_H_SPACED, C.ARRANGE_DISTRIBUTE_H_CENTERED, C.ARRANGE_FRONT, C.ARRANGE_FORWARD,
  C.ARRANGE_BACKWARD, C.ARRANGE_BACK, C.ARRANGE_FLIP_HORIZONTAL, C.ARRANGE_FLIP_VERTICAL,
  C.ARRANGE_MIRROR_ACROSS_LINE, C.ARRANGE_ROTATE_CW, C.ARRANGE_ROTATE_CCW, C.ARRANGE_MAKE_SAME_WIDTH,
  C.ARRANGE_MAKE_SAME_HEIGHT, C.ARRANGE_MOVE_H_TOGETHER, C.ARRANGE_MOVE_V_TOGETHER, C.ARRANGE_DOCK_LEFT,
  C.ARRANGE_DOCK_RIGHT, C.ARRANGE_DOCK_UP, C.ARRANGE_DOCK_DOWN, C.ARRANGE_MOVE_TO_LASER_POSITION,
  C.ARRANGE_MOVE_TO_PAGE_CENTER, C.ARRANGE_MOVE_TO_UPPER_LEFT, C.ARRANGE_MOVE_TO_UPPER_RIGHT,
  C.ARRANGE_MOVE_TO_LOWER_LEFT, C.ARRANGE_MOVE_TO_LOWER_RIGHT, C.ARRANGE_MOVE_TO_LEFT,
  C.ARRANGE_MOVE_TO_RIGHT, C.ARRANGE_MOVE_TO_TOP, C.ARRANGE_MOVE_TO_BOTTOM, C.ARRANGE_BREAK_APART,
  C.ARRANGE_COPY_ALONG_PATH, C.ARRANGE_LOCK, C.ARRANGE_UNLOCK,
  C.FILE_SAVE, C.WINDOW_SIDE_PANELS,
  ...globalActions, C.FILE_PRINT, C.FILE_IMPORT, C.FILE_EXPORT, C.FILE_NOTES,
  C.FILE_SAVE_AS, C.FILE_SAVE_PROCESSED_BITMAP, C.FILE_SAVE_MACHINE_FILES,
  C.LASER_MATERIAL_TEST, C.LASER_FOCUS_TEST, C.LASER_INTERVAL_TEST,
  C.LASER_PRINT_AND_CUT, C.LASER_PIN_POINT_POSITIONING,
  C.TOOLS_OFFSET, C.TOOLS_TRACE_IMAGE, C.TOOLS_ADJUST_IMAGE, C.TOOLS_PERSONALIZE_TEXT,
  C.TOOLS_BARCODE, C.TOOLS_BOOLEAN_ASSISTANT, C.ARRANGE_GRID_ARRAY, C.ARRANGE_CIRCULAR_ARRAY,
  C.ARRANGE_NEST_SELECTED, C.EDIT_IMAGE_REPLACE, C.EDIT_IMAGE_REPLACE_TO_FIT,
  C.EDIT_SELECT_OPEN_SHAPES, C.EDIT_SELECT_ALL_SHAPES_IN_CURRENT_LAYER,
  C.EDIT_SELECT_CONTAINED_SHAPES, C.EDIT_SELECT_SHAPES_SMALLER_THAN_SELECTED,
  C.EDIT_SELECT_ALL, C.EDIT_INVERT_SELECTION, C.EDIT_SELECT_SIMILAR_TYPE,
  C.EDIT_SELECT_SIMILAR_LAYER, C.EDIT_SELECT_SIMILAR_SIZE, C.EDIT_SELECT_SIMILAR_OPERATION,
  C.EDIT_SELECT_SIMILAR_CIRCLE_DIAMETER, C.EDIT_SELECT_SIMILAR_OPEN_CLOSED,
  C.EDIT_COPY, C.EDIT_CUT, C.EDIT_PASTE, C.EDIT_PASTE_IN_PLACE,
  C.TOOLS_SELECT, C.TOOLS_LINE, C.TOOLS_RECTANGLE, C.TOOLS_ELLIPSE, C.TOOLS_TRIANGLE,
  C.TOOLS_STAR, C.TOOLS_DUAL_STAR, C.TOOLS_TEXT, C.TOOLS_POLYGON, C.TOOLS_PENTAGON,
  C.TOOLS_OCTAGON, C.TOOLS_NODE, C.TOOLS_MEASURE, C.TOOLS_TRIM, C.TOOLS_TABS,
  C.WINDOW_FRAME_SELECTION, C.WINDOW_ZOOM_TO_PAGE, C.WINDOW_ZOOM_IN, C.WINDOW_ZOOM_OUT,
  C.WINDOW_SMOOTH_EDGES, C.WINDOW_TOGGLE_OPERATION_WIREFRAME,
  C.WINDOW_PREVIEW, C.WINDOW_REFRESH_PREVIEW, C.WINDOW_RESET_LAYOUT,
  ...[...WINDOW_PANEL_MENU_ITEMS, ...WINDOW_PANEL_NAVIGATION_ITEMS, ...WINDOW_TOOLBAR_MENU_ITEMS,
    ...WINDOW_ARTWORK_DISPLAY_ITEMS].map(item => item.commandId),
]);

function savedMachine() {
  const { activeProfileId, profiles } = useMachineStore.getState();
  return profiles.find(profile => profile.id === activeProfileId);
}

let pendingRefreshes = 0;
let lastTransaction: { projectId: string; transactionId: string } | null = null;
let latestDesignRefresh = 0;

// Track work through paint, including the gap after the project request settles.
export async function trackWorkspaceRefresh(refresh: Promise<void>, transactionId?: string) {
  pendingRefreshes += 1;
  const sequence = transactionId ? ++latestDesignRefresh : null;
  try {
    await refresh;
    const { project, error } = useProjectStore.getState();
    if (transactionId && project && !error) {
      await waitForWorkspacePaint();
      if (sequence === latestDesignRefresh && useProjectStore.getState().project === project) {
        lastTransaction = { projectId: project.metadata.project_id, transactionId };
      }
    }
  } finally {
    pendingRefreshes -= 1;
  }
}

function snapshot() {
  const ps = useProjectStore.getState();
  const ui = useUiStore.getState();
  const busyReason = isModalDialogOpen() ? 'dialog' : ui.textEditObjectId ? 'text_edit'
    : ui.nestingInProgress ? 'nesting' : pendingRefreshes ? 'refresh' : ps.loading ? 'loading' : null;
  const busy = busyReason !== null;
  const menu = new Map<AppCommandId, {enabled?: boolean; checked?: boolean}>();
  for (const item of getAppCommandState().items) {
    const prior = menu.get(item.id);
    menu.set(item.id, { enabled: item.enabled ?? prior?.enabled, checked: item.checked ?? prior?.checked });
  }
  const copyable = ps.project && expandArrangementSelectionMembers(ps.project, ps.selectedObjectIds).length > 0;
  const actions = [...allowed].map(id => ({
    id, checked: menu.get(id)?.checked,
    enabled: (!!ps.project || globalActions.has(id)) && !busy && menu.get(id)?.enabled !== false
      && (ui.workspaceMode === 'design' || !requiresDesignMode(id))
      && (ui.activeTool !== 'node' || ![C.EDIT_CUT, C.EDIT_COPY, C.EDIT_PASTE, C.EDIT_PASTE_IN_PLACE].some(item => item === id))
      && (id !== C.ARRANGE_DOCK || ps.selectedObjectIds.length > 0)
      && ((id !== C.EDIT_COPY && id !== C.EDIT_CUT) || !!copyable)
      && ((id !== C.EDIT_PASTE && id !== C.EDIT_PASTE_IN_PLACE) || (ui.workspaceMode === 'design' && hasClipboardData())),
  }));
  return {
    project_id: ps.project?.metadata.project_id ?? null, path: ps.projectPath,
    selected_ids: ps.selectedObjectIds, layer_id: ps.selectedLayerId,
    selection_bounds_mm: getSelectionBounds(ps.project, ps.selectedObjectIds),
    jog_distance_mm: ui.moveWindowJogDistanceMm, jog_feed_mm_min: ui.moveWindowJogFeedRateMmMin,
    object_count: ps.project?.objects.length ?? 0, has_clipboard: hasClipboardData(),
    dialog: dialogSnapshot(),
    // Array and offset tools live in Properties, outside the modal stack.
    modifier_properties: ui.modifierPropertiesSession && {
      kind: ui.modifierPropertiesSession.kind,
      object_ids: ui.modifierPropertiesSession.objectIds,
      workflow: ui.modifierPropertiesSession.kind === 'offset' ? 'offset_shapes' : ui.modifierPropertiesSession.kind,
    },
    busy, busy_reason: busyReason, retry_after_ms: busyReason === 'refresh' ? 100 : null,
    last_rendered_transaction_id: lastTransaction?.projectId === ps.project?.metadata.project_id ? lastTransaction?.transactionId : null,
    mode: ui.workspaceMode, tool: ui.activeTool, zoom: ui.zoom, offset: [ui.viewportOffset.x, ui.viewportOffset.y],
    show_last_position: ui.showLastPosition, measured_area: useCameraStore.getState().measuredArea != null,
    flash_layer: ui.flashedLayerId, viewport: getCanvasViewportSize(), grid: ui.gridVisible, snap_to_grid: ui.snapToGrid,
    snap_to_objects: ui.snapToObjects, side_panels: ui.sidePanelsVisible, artwork_display: ui.artworkDisplayMode,
    welcome_open: useWelcomeStore.getState().dialogOpen,
    remote_host_enabled: useRemoteHostStore.getState().enabled,
    actions: [...actions,
      { id: 'feedback.machine_request', checked: undefined, enabled: !busy },
      { id: 'feedback.machine_test', checked: undefined, enabled: !busy && !!savedMachine() },
      { id: 'app.hotkeys', checked: undefined, enabled: !busy },
      ...['laser.preflight', 'laser.optimization'].map(id => ({ id, checked: undefined,
        enabled: !busy && !!laserDialogs.current && !!ps.project && ui.workspaceMode === 'design' })),
      { id: 'machine.setup', checked: undefined, enabled: !busy }, { id: 'welcome.close', checked: undefined, enabled: useWelcomeStore.getState().dialogOpen }],
  };
}

export async function applyWorkspaceAction(action: Action) {
  const before = snapshot();
  if (action.kind === 'state') return before;
  if (action.kind === 'dialog' || action.kind === 'discard' || action.kind === 'preview') {
    const prior = useNotificationStore.getState().notifications;
    await flushSync(() => controlDialog(action));
    // Updates after an awaited service call (e.g. capturing a point) commit
    // outside flushSync. Give React a turn before reading the new fields.
    if (action.kind !== 'discard') await new Promise(resolve => setTimeout(resolve, 20));
    if (action.kind === 'dialog' && action.command === 'generate_preview') {
      for (let i = 0; i < 25; ++i) {
        const dialog = dialogSnapshot();
        if (dialog?.id !== action.id || !(dialog.fields as { busy?: string } | undefined)?.busy) break;
        await new Promise(resolve => setTimeout(resolve, 20));
      }
    }
    // Some dialogs leave the DOM after an async save or a closing transition.
    const closing = action.kind === 'discard' || (action.kind === 'dialog' && ['close', 'apply', 'save', 'save_pattern', 'create_copies', 'left', 'right', 'up', 'down'].includes(action.command));
    for (let i = 0; closing && i < 25 && dialogSnapshot()?.id === action.id; ++i) {
      await new Promise(resolve => setTimeout(resolve, 20));
    }
    const failure = useNotificationStore.getState().notifications.find(n => n.type === 'error' && !prior.includes(n));
    if (failure) throw new Error(failure.message);
    const after = snapshot();
    if (action.kind === 'dialog' && action.command === 'close' && after.dialog?.id === action.id) {
      throw new Error('The dialog is still open. Inspect its current state.');
    }
    return after;
  }
  if (action.kind === 'action' && action.action === 'welcome.close' && before.welcome_open && action.project_id === before.project_id) {
    useWelcomeStore.getState().closeDialog();
    return snapshot();
  }
  if (before.busy_reason === 'refresh') {
    throw new Error('Workspace is refreshing. Check workspace_state again in 100 ms before retrying the selection.');
  }
  if (before.busy) throw new Error('Finish the current edit or close the dialog first.');
  const ps = useProjectStore.getState();
  const ui = useUiStore.getState();
  if (action.kind === 'view') {
    if (action.mode != null && action.mode !== 'design' && action.mode !== 'run') throw new Error('Unknown workspace mode.');
    if (action.zoom != null && action.zoom <= 0) throw new Error('Zoom must be positive.');
    if (action.flash_layer && !ps.project?.layers.some(l => l.id === action.flash_layer)) throw new Error('Unknown layer ID.');
    if (action.show_last_position != null && action.show_last_position !== ui.showLastPosition) ui.toggleShowLastPosition();
    if (action.measured_area != null) {
      const camera = useCameraStore.getState();
      camera.showMeasuredArea(action.measured_area ? camera.alignment : null);
    }
    if (action.flash_layer) ui.flashLayer(action.flash_layer);
    else if (action.flash_layer === '') useUiStore.setState({ flashedLayerId: null });
    if (action.mode && action.mode !== ui.workspaceMode) ui.setWorkspaceMode(action.mode);
    if (action.zoom != null) ui.setZoom(action.zoom);
    if (action.offset) ui.setViewportOffset({ x: action.offset[0], y: action.offset[1] });
    if (action.grid != null && action.grid !== ui.gridVisible) ui.toggleGrid();
    if (action.snap_to_grid != null && action.snap_to_grid !== ui.snapToGrid) ui.toggleSnap();
    if (action.snap_to_objects != null && action.snap_to_objects !== ui.snapToObjects) ui.toggleSnapToObjects();
    if (action.side_panels != null && action.side_panels !== ui.sidePanelsVisible) ui.toggleSidePanels();
    return snapshot();
  }
  if (action.project_id !== before.project_id) throw new Error('Project changed. Refresh workspace_state.');
  if (action.kind === 'select') {
    if (!ps.project) throw new Error('No project is open.');
    const ids = new Set(ps.project.objects.map(o => o.id));
    if (action.object_ids.some(id => !ids.has(id))) throw new Error('Unknown object ID.');
    if (action.layer_id && !ps.project.layers.some(l => l.id === action.layer_id)) throw new Error('Unknown layer ID.');
    ps.selectObjects(action.object_ids);
    if (action.layer_id) ps.selectLayer(action.layer_id);
    return snapshot();
  }
  if (JSON.stringify(action.selected_ids) !== JSON.stringify(before.selected_ids)) throw new Error('Selection changed. Refresh workspace_state.');
  const command = before.actions.find(a => a.id === action.action && a.enabled);
  if (!command) throw new Error('Unknown or disabled workspace action.');
  switch (command.id) {
    case 'feedback.machine_request': case 'feedback.machine_test': {
      const test = command.id === 'feedback.machine_test';
      openFeedbackReport({
        kind: 'connectivity', presentation: test ? 'machine_test' : 'machine_request',
        title: test ? savedMachine()?.name : undefined,
        sourceContext: { source: 'machine_preset_panel', feature: test ? 'machine_test_report' : 'machine_preset_request' },
      });
      break;
    }
    case 'laser.preflight': case 'laser.optimization': await laserDialogs.run(command.id); break;
    case C.EDIT_COPY: clipboardCopy([...before.selected_ids]); break;
    case C.EDIT_CUT: await clipboardCut([...before.selected_ids]); break;
    case C.EDIT_PASTE: await clipboardPaste(); break;
    case C.EDIT_PASTE_IN_PLACE: await clipboardPasteInPlace(); break;
    default: {
      // Some store actions surface failures only through a toast, including
      // a repeated failure which refreshes an existing notification.
      let reported: string | undefined;
      const unsubscribe = useNotificationStore.subscribe((current, previous) => {
        const error = current.notifications.find(n => n.type === 'error' && !previous.notifications.includes(n));
        if (error) reported = error.message;
      });
      try {
        await executeAppCommand(command.id, {}, { source: 'agent' });
      } finally {
        unsubscribe();
      }
      if (reported) throw new Error(reported);
    }
  }
  const failure = useProjectStore.getState().error;
  if (failure && failure !== ps.error) throw new Error(failure);
  const after = snapshot();
  if (command.id !== C.FILE_OPEN && after.project_id !== before.project_id) throw new Error('Project changed during action.');
  if ((command.id === C.EDIT_CUT || command.id === C.EDIT_PASTE || command.id === C.EDIT_PASTE_IN_PLACE)
    && after.object_count === before.object_count) throw new Error(useProjectStore.getState().error ?? 'Clipboard edit was not applied.');
  return after;
}

// Keep the same exclusive camera ownership and cleanup as the focus wizard.
// The native guard releases the matching session even after a controller error.
type FocusRequest = { kind: 'focus.start' | 'focus.end'; session: string };
const sessions = new Map<string, () => void>();

export function handleWorkspaceRequest(event: AppEvent<{ id: string; action: Action | FocusRequest }>) {
  const { id, action } = event.payload;
  const reply = (state: unknown) => emit('workspace-reply-' + id, { state });
  const fail = (error: unknown) => emit('workspace-reply-' + id, { error: String(error) });
  if (action.kind === 'focus.start') {
    void withFocusCamera(async () => {
      const finished = new Promise<void>(resolve => sessions.set(action.session, resolve));
      await reply(true);
      await finished;
    }).catch(fail).finally(() => sessions.delete(action.session));
  } else if (action.kind === 'focus.end') {
    sessions.get(action.session)?.();
    void reply(true);
  } else if (!['state', 'select', 'view', 'action', 'dialog', 'discard', 'preview'].includes(action.kind)) {
    void runWorkspaceTool(action as Parameters<typeof runWorkspaceTool>[0]).then(reply, fail);
  } else {
    void applyWorkspaceAction(action as Action).then(reply, fail);
  }
}

import { remoteStopOffered, useRemoteHostStore } from '../../stores/remoteHostStore';
import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useProjectStore } from '../../stores/projectStore';
import { useMachineStore } from '../../stores/machineStore';
import { useActiveMachineIsGalvo } from '../../utils/galvoUi';
import { useUiStore } from '../../stores/uiStore';
import { useUndoStore } from '../../stores/undoStore';
import { usePreviewStore } from '../../stores/previewStore';
import { useCameraStore } from '../../stores/cameraStore';
import {
  effectiveTransformLocks,
  isTransformLocked,
  notifyTransformLocked,
  notifyObjectLocked,
} from '../../utils/transformLocks';
import { zoomToFitBounds } from '../../canvas/ViewportTransform';
import { getCanvasViewportSize } from '../../canvas/canvasViewportRegistry';
import { DeviceSettingsDialog } from '../dialogs/DeviceSettingsDialog';
import { ROTARY_SETUP_OPEN_EVENT } from '../../rotaryEvents';
import { MACHINE_PROFILES_OPEN_EVENT } from '../../feedbackEvents';
import { DockDialog } from '../dialogs/DockDialog';
import { Button } from '../shared/Button';
import { IconButton } from '../shared/IconButton';
import { Tooltip } from '../shared/Tooltip';
import { STATE_TONE_DOT_CLASS, STATE_TONE_TEXT_CLASS, movingRunState, stateTone } from '../machine/stateColors';
import type { StateTone } from '../machine/stateColors';
// New and Open go through the app commands so they ask about unsaved changes.
import { executeAppCommand } from '../../commands/appCommands';
import { APP_COMMANDS } from '../../commands/appCommandIds';
import { macroIconName, macroIcons } from '../machine/macroIcons';
import { useMacroStore } from '../../stores/macroStore';
import {
  FilePlus, FolderOpen, Save, SaveAll, Import,
  Undo2, Redo2,
  ZoomIn, ZoomOut, Maximize2,
  Grid3x3, Magnet,
  Eye,
  Camera,
  Settings,
  FlipHorizontal2, FlipVertical2,
  PenLine, Zap, MapPin,
} from '../../icons';
import {
  MirrorAcrossLineIcon,
  DockToEdgeIcon,
} from '../icons/ArrangeIcons';
import { CameraCaptureButton } from './CameraCaptureButton';
import { GridSpacingControl } from './GridSpacingControl';
import { projectDisplayName } from '../../utils/windowTitle';

function Separator() {
  return <div className="w-px h-4 bg-bb-border mx-1.5" />;
}

function MacroToolbarIcon({ number, icon }: { number: number; icon?: string | null }) {
  const Icon = macroIcons[macroIconName(icon)];
  return (
    <span className="relative flex h-6 w-6 items-center justify-center" aria-hidden="true">
      <Icon size={17} />
      <span className="absolute -bottom-1 -right-1 flex h-3.5 min-w-3.5 items-center justify-center rounded-full border border-bb-panel bg-bb-accent px-0.5 text-[9px] font-bold leading-none text-bb-on-accent tabular-nums">
        {number}
      </span>
    </span>
  );
}

/** Design | Run switch: a recessed track with the active side raised. */
function modeButtonClass(active: boolean): string {
  return `flex h-7 items-center gap-1.5 rounded-[6px] pl-2.5 pr-3 text-label transition-colors ${
    active
      ? 'bg-bb-raised font-semibold text-bb-text shadow-bb-raised [&>svg]:text-bb-accent'
      : 'font-medium text-bb-text-muted hover:bg-bb-raised/50 hover:text-bb-text'
  }`;
}

/** The pill stays neutral; only states that need attention colour its label. */
const PILL_LABEL_TONE_CLASS: Partial<Record<StateTone, string>> = {
  alarm: STATE_TONE_TEXT_CLASS.alarm,
  paused: STATE_TONE_TEXT_CLASS.paused,
};

const TOOLBAR_BUTTON_SIZE = 'xs' as const;
const FLIP_HORIZONTAL = 'horizontal' as const;
const FLIP_VERTICAL = 'vertical' as const;
const EMERGENCY_STOP_SYMBOL = '■';
const CONNECTION_SETTINGS_TAB = 'connection' as const;
const MACHINE_SETTINGS_TAB = 'machine' as const;
const PROFILES_SETTINGS_TAB = 'profiles' as const;
const TOOL_SELECT = 'select' as const;
const TOOL_LASER_POSITION = 'laser_position' as const;

export function MainToolbar() {
  const { t } = useTranslation();
  const saveProject = useProjectStore((s) => s.saveProject);
  const saveProjectAs = useProjectStore((s) => s.saveProjectAs);
  const importFiles = useProjectStore((s) => s.importFiles);
  const project = useProjectStore((s) => s.project);
  const projectPath = useProjectStore((s) => s.projectPath);
  const selectedLayerId = useProjectStore((s) => s.selectedLayerId);
  const selectedObjectIds = useProjectStore((s) => s.selectedObjectIds);
  const flipObjects = useProjectStore((s) => s.flipObjects);
  const mirrorAcrossLine = useProjectStore((s) => s.mirrorAcrossLine);
  const computeDockArrangementSelection = useProjectStore((s) => s.computeDockArrangementSelection);
  const computeMirrorAcrossLineSelection = useProjectStore((s) => s.computeMirrorAcrossLineSelection);

  const zoomInFn = useUiStore((s) => s.zoomIn);
  const zoomOutFn = useUiStore((s) => s.zoomOut);
  const gridVisible = useUiStore((s) => s.gridVisible);
  const snapToGrid = useUiStore((s) => s.snapToGrid);
  const toggleGrid = useUiStore((s) => s.toggleGrid);
  const toggleSnap = useUiStore((s) => s.toggleSnap);
  const zoomToFit = useUiStore((s) => s.zoomToFit);
  const toolbarVisibility = useUiStore((s) => s.panelLayout.toolbarVisibility);
  const activeTool = useUiStore((s) => s.activeTool);
  const setActiveTool = useUiStore((s) => s.setActiveTool);

  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const sessionState = useMachineStore((s) => s.sessionState);
  const runState = useMachineStore((s) => s.machineStatus?.run_state ?? null);
  const remoteEnabled = useRemoteHostStore((s) => s.enabled);
  const remoteOnline = useRemoteHostStore((s) => s.online);
  const remoteSnapshot = useRemoteHostStore((s) => s.snapshot);
  const remoteConfigured = useRemoteHostStore((s) => s.configured);
  const emergencyStop = useMachineStore((s) => s.emergencyStop);
  const activeProfileName = useMachineStore(
    (s) => (s.profiles ?? []).find((p) => p.id === s.activeProfileId)?.name ?? null,
  );
  const workspaceMode = useUiStore((s) => s.workspaceMode);
  const setWorkspaceMode = useUiStore((s) => s.setWorkspaceMode);

  const canUndo = useUndoStore((s) => s.canUndo);
  const canRedo = useUndoStore((s) => s.canRedo);
  const undo = useUndoStore((s) => s.undo);
  const redo = useUndoStore((s) => s.redo);

  const togglePreview = usePreviewStore((s) => s.togglePreview);
  const overlayVisible = useCameraStore((s) => s.overlayVisible);
  const toggleOverlayVisible = useCameraStore((s) => s.toggleOverlayVisible);

  const [showDeviceSettings, setShowDeviceSettings] = useState(false);
  const [deviceSettingsInitialTab, setDeviceSettingsInitialTab] = useState<
    typeof CONNECTION_SETTINGS_TAB | typeof MACHINE_SETTINGS_TAB | typeof PROFILES_SETTINGS_TAB
  >(CONNECTION_SETTINGS_TAB);
  const [dockDialogObjectIds, setDockDialogObjectIds] = useState<string[] | null>(null);

  const loadMacros = useMacroStore((s) => s.loadMacros);
  // A galvo takes no G-code macros and has no head to position.
  const galvo = useActiveMachineIsGalvo();
  const toolbarMacros = useMacroStore((s) => s.macros).filter((m) => m.show_in_toolbar && !galvo);
  const runMacro = useMacroStore((s) => s.runMacro);

  useEffect(() => {
    void loadMacros();
  }, [loadMacros]);

  useEffect(() => {
    const openRotary = () => {
      setDeviceSettingsInitialTab(MACHINE_SETTINGS_TAB);
      setShowDeviceSettings(true);
    };
    const openProfiles = () => {
      setDeviceSettingsInitialTab(PROFILES_SETTINGS_TAB);
      setShowDeviceSettings(true);
    };
    window.addEventListener(ROTARY_SETUP_OPEN_EVENT, openRotary);
    window.addEventListener(MACHINE_PROFILES_OPEN_EVENT, openProfiles);
    return () => {
      window.removeEventListener(ROTARY_SETUP_OPEN_EVENT, openRotary);
      window.removeEventListener(MACHINE_PROFILES_OPEN_EVENT, openProfiles);
    };
  }, []);

  const hasSelection = selectedObjectIds.length > 0;
  const selectedObjects = project?.objects.filter((o) => selectedObjectIds.includes(o.id)) ?? [];
  const anyLocked = selectedObjects.some((o) => o.locked);
  const canMutate = hasSelection && !anyLocked;
  const arrangementSelection = computeDockArrangementSelection();
  const mirrorAcrossLineSelection = computeMirrorAcrossLineSelection();
  const canDock = arrangementSelection.length >= 1 && !anyLocked;
  const canMirrorAcrossLine = mirrorAcrossLineSelection.length >= 2 && !anyLocked;

  const blockTransform = (kind: 'position' | 'scale' | 'rotation') => {
    const locks = effectiveTransformLocks(selectedObjects);
    if (isTransformLocked(locks, kind)) {
      notifyTransformLocked(kind);
      return true;
    }
    return false;
  };

  const handleFlip = (direction: 'horizontal' | 'vertical') => {
    if (anyLocked) { notifyObjectLocked(); return; }
    if (blockTransform('position')) return;
    void flipObjects(selectedObjectIds, direction);
  };

  const handleMirrorAcrossLine = async () => {
    if (anyLocked) { notifyObjectLocked(); return; }
    await mirrorAcrossLine();
  };

  const handleOpenDockDialog = () => {
    if (blockTransform('position')) return;
    if (arrangementSelection.length === 0) return;
    setDockDialogObjectIds(arrangementSelection);
  };

  const handleImport = () => {
    if (!project) return;
    const layerId = selectedLayerId ?? project.layers[0]?.id ?? '';
    importFiles(layerId);
  };

  const handleZoomToPage = () => {
    if (!project) return;
    const { bed_width_mm, bed_height_mm } = project.workspace;
    const size = getCanvasViewportSize();
    if (!size) return;
    const result = zoomToFitBounds(
      { min: { x: 0, y: 0 }, max: { x: bed_width_mm, y: bed_height_mm } },
      size.width,
      size.height,
    );
    zoomToFit(result.offset, result.zoom);
  };

  const sz = 16;
  const showMain = toolbarVisibility.main;
  const showMirror = toolbarVisibility.arrange || toolbarVisibility.arrangeLong;
  const showDocking = toolbarVisibility.docking;

  if (!showMain && workspaceMode !== 'design') {
    return null;
  }

  const normalizedSessionState = remoteEnabled ? (remoteOnline ? remoteSnapshot?.machine.session_state ?? 'disconnected' : 'disconnected') : sessionState ?? 'disconnected';
  // In remote mode the pill follows the live link, but Stop follows the last
  // known host state: one missed status request must not hide it mid-job.
  const showEmergencyStop = remoteEnabled
    ? remoteStopOffered(remoteConfigured, remoteSnapshot)
    : normalizedSessionState !== 'disconnected';
  const openRunMode = () => setWorkspaceMode('run');
  // The remote host reports no run state, so its pill follows the session alone.
  const tone = stateTone(normalizedSessionState, remoteEnabled ? null : runState);
  // A ready machine that is moving shows teal, so its label names the run state.
  const pillRunState = movingRunState(normalizedSessionState, remoteEnabled ? null : runState);
  const connectionLabel = pillRunState
    ? t(`panels.machine.status.run_state.${pillRunState}`)
    : t(`status.connection.${normalizedSessionState}`, {
        defaultValue:
          normalizedSessionState.charAt(0).toUpperCase() + normalizedSessionState.slice(1),
      });

  return (
    <div className="no-select relative flex flex-wrap items-center min-h-11 shrink-0 py-1 bg-bb-bg-alt px-3 gap-0.5 text-label border-b border-bb-border">
      {/* Brand + project identity */}
      <span
        aria-hidden="true"
        className="flex h-6 w-6 flex-shrink-0 items-center justify-center rounded-[6px] bg-bb-accent text-title font-extrabold text-bb-on-accent"
      >
        B
      </span>
      <span className="mx-2 max-w-64 truncate text-title text-bb-text">
        {projectDisplayName(projectPath, project?.metadata.project_name ?? null) ??
          t('toolbars.main.untitled_project')}
        {project?.dirty ? (
          <Tooltip label={t('status.unsaved_changes')}>
            <span className="text-bb-accent ml-1">*</span>
          </Tooltip>
        ) : null}
      </span>
      {/* Design | Run workspace switch — the app's primary navigation */}
      <div
        className="mx-1.5 flex flex-shrink-0 rounded-[8px] bg-bb-track p-0.5 shadow-[inset_0_0_0_1px_rgb(var(--bb-border))]"
        data-testid="mode-switch"
      >
        <Tooltip label={t('toolbars.main.mode_design_hint')}>
          <button data-testid="mode-design"
            className={modeButtonClass(workspaceMode === 'design')}
            onClick={() => setWorkspaceMode('design')}
          >
            <PenLine size={20} />
            {t('toolbars.main.mode_design')}
          </button>
        </Tooltip>
        <Tooltip label={t('toolbars.main.mode_run_hint')}>
          <button data-testid="mode-run"
            className={modeButtonClass(workspaceMode === 'run')}
            onClick={() => setWorkspaceMode('run')}
          >
            <Zap size={20} />
            {t('toolbars.main.mode_run')}
          </button>
        </Tooltip>
      </div>
      <Separator />
      {showMain && (
        <>
      {/* File group */}
      <IconButton size={TOOLBAR_BUTTON_SIZE} commandId={APP_COMMANDS.FILE_NEW} icon={<FilePlus size={sz} />} label={t('toolbars.main.new')} onClick={() => void executeAppCommand(APP_COMMANDS.FILE_NEW)} />
      <IconButton size={TOOLBAR_BUTTON_SIZE} commandId={APP_COMMANDS.FILE_OPEN} icon={<FolderOpen size={sz} />} label={t('toolbars.main.open')} onClick={() => void executeAppCommand(APP_COMMANDS.FILE_OPEN)} />
      <IconButton size={TOOLBAR_BUTTON_SIZE} commandId={APP_COMMANDS.FILE_SAVE} icon={<Save size={sz} />} label={t('toolbars.main.save')} onClick={() => void saveProject()} disabled={!project} />
      <IconButton size={TOOLBAR_BUTTON_SIZE} commandId={APP_COMMANDS.FILE_SAVE_AS} icon={<SaveAll size={sz} />} label={t('toolbars.main.save_as')} onClick={() => void saveProjectAs()} disabled={!project} />
      <IconButton size={TOOLBAR_BUTTON_SIZE} commandId={APP_COMMANDS.FILE_IMPORT} icon={<Import size={sz} />} label={t('toolbars.main.import')} onClick={handleImport} disabled={!project || workspaceMode === 'run'} />
      <Separator />

      {/* Undo/Redo */}
      <IconButton size={TOOLBAR_BUTTON_SIZE} commandId={APP_COMMANDS.EDIT_UNDO} icon={<Undo2 size={sz} />} label={t('toolbars.main.undo')} onClick={() => void undo()} disabled={!canUndo} />
      <IconButton size={TOOLBAR_BUTTON_SIZE} commandId={APP_COMMANDS.EDIT_REDO} icon={<Redo2 size={sz} />} label={t('toolbars.main.redo')} onClick={() => void redo()} disabled={!canRedo} />
      <Separator />

      {/* Zoom group */}
      <IconButton size={TOOLBAR_BUTTON_SIZE} commandId={APP_COMMANDS.WINDOW_ZOOM_OUT} icon={<ZoomOut size={sz} />} label={t('toolbars.main.zoom_out')} onClick={zoomOutFn} />
      <IconButton size={TOOLBAR_BUTTON_SIZE} commandId={APP_COMMANDS.WINDOW_ZOOM_IN} icon={<ZoomIn size={sz} />} label={t('toolbars.main.zoom_in')} onClick={zoomInFn} />
      <IconButton size={TOOLBAR_BUTTON_SIZE} commandId={APP_COMMANDS.WINDOW_ZOOM_TO_PAGE}
        icon={<Maximize2 size={sz} />}
        label={t('toolbars.main.fit_page')}
        onClick={handleZoomToPage}
        disabled={!project}
      />
      <Separator />

      {/* Grid/Snap */}
      <div className="flex flex-shrink-0 items-center gap-0.5">
        <IconButton size={TOOLBAR_BUTTON_SIZE} commandId={APP_COMMANDS.VIEW_TOGGLE_GRID} icon={<Grid3x3 size={sz} />} label={t('toolbars.main.grid')} onClick={toggleGrid} active={gridVisible} />
        <GridSpacingControl label={t('dialog.settings.grid_spacing')} />
        <IconButton size={TOOLBAR_BUTTON_SIZE} commandId={APP_COMMANDS.VIEW_TOGGLE_SNAP_TO_GRID} icon={<Magnet size={sz} />} label={t('toolbars.main.snap')} onClick={toggleSnap} active={snapToGrid} />
      </div>
      <Separator />

      {/* Preview */}
      <IconButton size={TOOLBAR_BUTTON_SIZE} commandId={APP_COMMANDS.WINDOW_PREVIEW} icon={<Eye size={sz} />} label={t('toolbars.main.preview')} onClick={() => void togglePreview()} disabled={!project} />
      <IconButton size={TOOLBAR_BUTTON_SIZE}
        icon={<Camera size={sz} />}
        label={activeProfileId === null
          ? t('panels.machine.camera.select_profile_for_camera')
          : t('toolbars.main.camera_overlay')}
        onClick={toggleOverlayVisible}
        disabled={activeProfileId === null}
        active={activeProfileId !== null && overlayVisible}
      />
      <CameraCaptureButton iconSize={sz} />
      <Separator />

      {/* Settings */}
      <IconButton size={TOOLBAR_BUTTON_SIZE} icon={<Settings size={sz} />} label={t('toolbars.main.device_settings')} onClick={() => {
        setDeviceSettingsInitialTab(CONNECTION_SETTINGS_TAB);
        setShowDeviceSettings(true);
      }} />
        </>
      )}

      {workspaceMode === 'design' && (
        <>
          <Separator />
          <IconButton size={TOOLBAR_BUTTON_SIZE} icon={<FlipHorizontal2 size={sz} />} label={t('toolbars.main.flip_horizontal')} onClick={() => handleFlip(FLIP_HORIZONTAL)} disabled={!canMutate} />
          <IconButton size={TOOLBAR_BUTTON_SIZE} icon={<FlipVertical2 size={sz} />} label={t('toolbars.main.flip_vertical')} onClick={() => handleFlip(FLIP_VERTICAL)} disabled={!canMutate} />
          {showMirror && (
            <IconButton size={TOOLBAR_BUTTON_SIZE} commandId={APP_COMMANDS.ARRANGE_MIRROR_ACROSS_LINE} icon={<MirrorAcrossLineIcon size={sz} />} label={t('toolbars.main.mirror_across_line')} onClick={() => void handleMirrorAcrossLine()} disabled={!canMirrorAcrossLine} />
          )}
          {showDocking && (
            <IconButton size={TOOLBAR_BUTTON_SIZE} icon={<DockToEdgeIcon size={sz} />} label={t('toolbars.main.dock')} onClick={handleOpenDockDialog} disabled={!canDock} />
          )}
          <div className="w-3" />
        </>
      )}

      {workspaceMode === 'run' && !galvo && (
        <>
          <Separator />
          <IconButton size={TOOLBAR_BUTTON_SIZE}
            icon={<MapPin size={sz} />}
            label={t('toolbars.creation.laser_position')}
            onClick={() => setActiveTool(
              activeTool === TOOL_LASER_POSITION ? TOOL_SELECT : TOOL_LASER_POSITION,
            )}
            active={activeTool === TOOL_LASER_POSITION}
          />
        </>
      )}

      {showMain && toolbarMacros.length > 0 && (
        <>
          <Separator />
          {toolbarMacros.map((macro, index) => {
            const number = index + 1;
            return (
              <IconButton size={TOOLBAR_BUTTON_SIZE}
                key={macro.id}
                icon={<MacroToolbarIcon number={number} icon={macro.toolbar_icon} />}
                label={`${number}. ${macro.name}`}
                onClick={() => void runMacro(macro.id)}
                data-testid={`toolbar-macro-${macro.id}`}
              />
            );
          })}
        </>
      )}

      {/* Right side: emergency stop (whenever a machine session exists) + connection pill */}
      <div className="flex-1" />
      {showEmergencyStop && (
        <button data-testid="toolbar-emergency-stop"
          className="mr-1.5 flex h-7 flex-shrink-0 items-center gap-1.5 rounded-bb-control bg-bb-error px-3 text-label font-semibold text-bb-on-error shadow-bb-raised hover:bg-bb-error-hover"
          onClick={() => void emergencyStop()}
        >
          {EMERGENCY_STOP_SYMBOL} {t('panels.machine.laser.stop')}
        </button>
      )}
      <Tooltip label={t('toolbars.main.mode_run_hint')}>
        <Button
          className="gap-2 pr-3"
          onClick={openRunMode}
          data-testid="connection-pill"
          data-tone={tone}
        >
          <span className={`h-2 w-2 flex-shrink-0 rounded-full ${STATE_TONE_DOT_CLASS[tone]}`} data-testid="connection-dot" />
          <span className={PILL_LABEL_TONE_CLASS[tone] ?? ''} data-testid="connection-pill-label">
            {remoteEnabled ? t('remote_host.host_title', { state: remoteOnline ? connectionLabel : t('remote_host.connection_lost') }) : connectionLabel}
            {!remoteEnabled && normalizedSessionState !== 'disconnected' && activeProfileName ? ` · ${activeProfileName}` : ''}
          </span>
        </Button>
      </Tooltip>

      {/* The sweep marks a job, not a jog or homing move of a ready machine. */}
      {tone === 'running' && normalizedSessionState !== 'ready' && (
        <div
          aria-hidden="true"
          data-testid="running-sweep"
          className="pointer-events-none absolute inset-x-0 -bottom-px h-0.5 overflow-hidden motion-reduce:hidden"
        >
          <div className="h-full w-[30%] animate-bb-sweep bg-gradient-to-r from-transparent via-bb-accent to-transparent" />
        </div>
      )}

      {showDeviceSettings && (
        <DeviceSettingsDialog
          initialTab={deviceSettingsInitialTab}
          onClose={() => setShowDeviceSettings(false)}
        />
      )}
      {dockDialogObjectIds && (
        <DockDialog objectIds={dockDialogObjectIds} onClose={() => setDockDialogObjectIds(null)} />
      )}
    </div>
  );
}

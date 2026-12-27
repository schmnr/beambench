import * as firstUse from '../services/firstUse';
import { loadGrblBackups } from '../components/dialogs/grblSettingsMetadata';
import { loadRuidaBackups } from '../components/dialogs/ruidaSettingsMetadata';
import { useAutoStartStore } from '../stores/autoStartStore';
import { useFootPedalStore } from '../stores/footPedalStore';
import { useUiStore } from '../stores/uiStore';
import { useProjectStore } from '../stores/projectStore';
import { useMeasurementStore } from '../stores/measurementStore';
import { useUpdateStore } from '../stores/updateStore';
import { useCameraStore } from '../stores/cameraStore';
import { useMachineStore } from '../stores/machineStore';
import { remoteJobActive, useRemoteHostStore } from '../stores/remoteHostStore';
import { getUpdateInstallBlocker } from '../services/updateService';
import { loadBslWorkLightState, saveBslWorkLightState } from '../services/bslWorkLight';
import { buildDragMeasurement, buildAngleMeasurement, buildObjectMeasurementMetrics, buildLinearMeasurement, buildGapMeasurement, buildRadiusMeasurement } from '../canvas/measurement';
import { ALL_PHYSICAL_DOCK_ZONES, PANEL_REGISTRY } from '../panels/panelRegistry';
import { getWorkspacePanelLayout } from '../panels/layoutState';
import { isModalDialogOpen } from '../utils/editableTarget';
import { canvasControl, cameraControl, productionPanel } from './workspaceControls';

type XY = [number, number];
type Ui = ReturnType<typeof useUiStore.getState>;
interface Request {
  kind: string;
  task?: string;
  input?: unknown;
  enabled?: boolean;
  delay?: number;
  advisories?: boolean;
  pedal?: boolean;
  repeat?: boolean;
  submitted?: boolean;
  observed?: firstUse.Observation;
  notes?: string;
  raw?: boolean;
  physical?: firstUse.PhysicalChecks;
  command?: string;
  remote?: boolean;
  watch?: boolean;
  exposure?: number;
  shadows?: number;
  panel?: string;
  zone?: string;
  index?: number;
  rect?: [number, number, number, number];
  left?: number;
  right?: number;
  bottom?: number;
  jog_mm?: number;
  jog_feed?: number;
  text_defaults?: Partial<Ui['textDefaults']>;
  job_options?: Partial<Ui['jobOptions']>;
  nest_settings?: Partial<Ui['nestSettings']>;
  dock_settings?: Partial<Ui['dockSettings']>;
  drawer?: boolean;
  tab?: Ui['libraryDrawerTab'];
  favorite_fonts?: string[];
  recent_fonts?: string[];
  collapsed_materials?: string[];
  thumbnail_size?: number;
  profile_id?: string;
  brightness?: number;
  on?: boolean;
  mode?: string;
  points?: XY[];
  object_ids?: string[];
  project_id?: string;
  tool?: string;
  path?: string[];
  shift?: boolean;
  ctrl?: boolean;
  alt?: boolean;
}

function measure(r: Request) {
  if (!r.mode) return useMeasurementStore.getState();
  const points = (r.points ?? []).map(([x, y]) => ({ x, y }));
  const all = useProjectStore.getState().project?.objects ?? [];
  const objects = (r.object_ids ?? []).map(id => {
    const object = all.find(o => o.id === id);
    if (!object) throw new Error('Unknown object ' + id);
    return object;
  });
  const segment = (i: number) => ({ ...buildDragMeasurement(points[i], points[i+1]), segmentIndex: i / 2, t: 0 });
  if (r.mode === 'linear' && points.length === 2) return buildLinearMeasurement(points[0], points[1]);
  if (r.mode === 'angle' && points.length === 4) return buildAngleMeasurement(segment(0), segment(2));
  if (r.mode === 'objects' && objects.length) return objects.map(o => buildObjectMeasurementMetrics(o, all));
  if (r.mode === 'radius' && objects.length === 1) {
    const radius = buildRadiusMeasurement(objects[0]);
    if (radius) return radius;
  }
  if (r.mode === 'gap' && objects.length === 2) {
    const gap = buildGapMeasurement(objects[0], objects[1], all);
    if (gap) return gap;
  }
  throw new Error('Check the measurement mode, point count and object geometry.');
}

function layout(r: Request) {
  const ui = useUiStore.getState();
  const panel = r.panel;
  if (r.command) {
    if (!panel || !PANEL_REGISTRY.some(p => p.id === panel)) throw new Error('Unknown panel.');
    const zone = ALL_PHYSICAL_DOCK_ZONES.find(z => z === r.zone);
    if (r.command === 'float' && r.rect && r.rect[2] > 0 && r.rect[3] > 0) ui.floatPanel(panel, ...r.rect);
    else if (r.command === 'dock' && zone) ui.dockPanel(panel, zone, r.index ?? undefined);
    else if (r.command === 'activate' && zone && getWorkspacePanelLayout(ui.panelLayout, ui.workspaceMode).zones[zone]?.panelIds.includes(panel)) ui.setZoneActiveTab(zone, panel);
    else throw new Error('Use float with [x, y, width, height], dock with a zone, or activate an existing tab.');
  }
  if (r.left != null) ui.setLeftPanelWidth(r.left);
  if (r.right != null) ui.setRightPanelWidth(r.right);
  if (r.bottom != null) ui.setBottomPanelHeight(r.bottom);
  return useUiStore.getState().panelLayout;
}

const storage = {
  favorite_fonts: 'beambench.favorite-fonts', recent_fonts: 'beambench.recent-fonts',
  collapsed_materials: 'beam-bench.material-library.collapsed-groups', thumbnail_size: 'beam-bench.art-library.icon-size',
};

function preferences(r: Request) {
  const ui = useUiStore.getState();
  for (const [changes, original] of [[r.text_defaults, ui.textDefaults], [r.job_options, ui.jobOptions],
    [r.dock_settings, ui.dockSettings], [r.nest_settings, ui.nestSettings]] as const) {
    if (changes == null) continue;
    if (typeof changes !== 'object' || Array.isArray(changes)) throw new Error('Expected an object of preferences.');
    for (const [key, value] of Object.entries(changes)) {
      if (original === ui.textDefaults && key === 'max_width'
          && (value === null || (typeof value === 'number' && Number.isFinite(value)))) continue;
      if (!Object.prototype.hasOwnProperty.call(original, key) || typeof value !== typeof Reflect.get(original, key)) {
        throw new Error('Unknown preference or wrong type for ' + key);
      }
    }
  }
  if (r.tab && !['art', 'materials', 'craftgineer', 'printcutcarve', 'connections'].includes(r.tab)) throw new Error('Unknown library tab.');
  if ((r.jog_mm ?? 1) <= 0 || (r.jog_feed ?? 1) <= 0) throw new Error('Jog distance and speed must be positive.');
  if (r.job_options) {
    if (r.job_options.cut_selected_graphics != null || r.job_options.use_selection_origin != null) {
      useUiStore.setState({ showSelectionJobOptions: true });
    }
    const options = { ...r.job_options };
    if (options.use_selection_origin && options.cut_selected_graphics === false) {
      throw new Error('Selection origin requires cutting the selection.');
    }
    if (options.use_selection_origin) options.cut_selected_graphics = true;
    if (options.cut_selected_graphics === false) options.use_selection_origin = false;
    ui.updateJobOptions(options);
  }
  if (r.text_defaults) ui.updateTextDefaults(r.text_defaults);
  if (r.dock_settings) ui.updateDockSettings(r.dock_settings);
  if (r.nest_settings) ui.updateNestSettings(r.nest_settings);
  if (r.jog_mm != null) ui.setMoveWindowJogDistanceMm(r.jog_mm);
  if (r.jog_feed != null) ui.setMoveWindowJogFeedRateMmMin(r.jog_feed);
  if (r.tab) ui.setLibraryDrawerTab(r.tab);
  if (r.drawer != null && r.drawer !== ui.libraryDrawerOpen) ui.toggleLibraryDrawer();
  const choices: Record<string, unknown> = {};
  let changed = false;
  for (const key of Object.keys(storage) as (keyof typeof storage)[]) {
    const value = r[key];
    if (value != null) {
      const normalized = typeof value === 'number' ? Math.max(96, Math.min(160, value))
        : [...new Set(value)].slice(0, key === 'recent_fonts' ? 6 : undefined);
      localStorage.setItem(storage[key], JSON.stringify(normalized));
      changed = true;
    }
    try { choices[key] = JSON.parse(localStorage.getItem(storage[key]) ?? (key === 'thumbnail_size' ? '128' : '[]')); }
    catch { choices[key] = null; }
  }
  if (changed) window.dispatchEvent(new Event('beambench:library-preferences'));
  const state = useUiStore.getState();
  return { ...choices, job_options: state.jobOptions, jog_mm: state.moveWindowJogDistanceMm, jog_feed: state.moveWindowJogFeedRateMmMin,
    text_defaults: state.textDefaults, nest_settings: state.nestSettings, dock_settings: state.dockSettings, layout: state.panelLayout,
    drawer: state.libraryDrawerOpen, tab: state.libraryDrawerTab, isolation: state.selectionIsolationPath, tool: state.activeTool,
    node_mode: state.nodeSubMode, nodes: state.nodeEditNodeCount, editing: state.textEditObjectId, caret: state.textEditCaretIndex,
    panels: PANEL_REGISTRY.map(p => p.id), zones: ALL_PHYSICAL_DOCK_ZONES, remote: useRemoteHostStore.getState().enabled };
}

async function update(command?: string) {
  const s = useUpdateStore.getState();
  if (command === 'check') await s.checkForUpdates();
  else if (command === 'close') s.closeDialog();
  else if (command === 'open') s.openDialog();
  else if (command) {
    if (!s.availableUpdate || s.status === 'installing' || s.status === 'downloading') throw new Error('No update is ready.');
    if (command === 'snooze') await s.snoozeAvailableUpdate();
    else if (command === 'skip') await s.skipAvailableUpdate();
    else if (command === 'install') {
      if (useProjectStore.getState().project?.dirty) throw new Error('Save or close the project before installing the update.');
      const blocker = getUpdateInstallBlocker();
      if (blocker) throw new Error(blocker);
      void s.installAvailableUpdate();
    } else throw new Error('Unknown update command.');
  }
  const { status, progress, error, dialogOpen, availableUpdate } = useUpdateStore.getState();
  return { status, progress, error, dialogOpen, availableUpdate, blocker: getUpdateInstallBlocker() };
}

export async function runWorkspaceTool(r: Request) {
  switch (r.kind) {
    case 'assist': return (await import('./dialogAssist')).dialogAssist(r.task, r.input);
    case 'production': {
      const auto = useAutoStartStore.getState();
      const pedal = useFootPedalStore.getState();
      if (r.enabled || r.pedal) {
        if (useRemoteHostStore.getState().enabled || !productionPanel.current) throw new Error('Open the local Laser panel before arming.');
        const run = useProjectStore.getState().project?.production;
        if (r.enabled && (!run || run.parts_done >= run.parts_wanted)) throw new Error('Set a target with remaining parts first.');
      }
      if (r.enabled && r.delay != null) auto.setDelaySecs(r.delay);
      if (r.enabled != null) auto.setEnabled(r.enabled, r.advisories === true);
      if (r.pedal != null) {
        await pedal.setArmed(r.pedal, r.advisories === true);
        if (useFootPedalStore.getState().armed !== r.pedal) throw new Error('Pedal did not reach the requested state.');
      }
      const { enabled, countdown, delaySecs } = useAutoStartStore.getState();
      return { enabled, delay_secs: delaySecs, countdown, remaining_ms: countdown ? Math.max(0, countdown.endsAt - Date.now()) : null, pedal: useFootPedalStore.getState().armed };
    }
    case 'backups': return { grbl: loadGrblBackups(), ruida: loadRuidaBackups() };
    case 'firstUseFinish':
      firstUse.discard(r.submitted ? 'submitted' : 'discarded');
      return firstUse.useFirstUse.getState();
    case 'firstUseReport': {
      const { review, traffic } = firstUse.useFirstUse.getState();
      if (!review || !r.observed || !['unobserved', 'matched', 'different', 'noOutput'].includes(r.observed)) throw new Error('Supply observations for a completed driver check.');
      return firstUse.reportInput(review, traffic, r.observed, r.notes ?? '', !!r.raw, firstUse.lastDiscovery() ?? '', r.physical ?? {});
    }
    case 'firstUse': {
      const m = useMachineStore.getState();
      const profile = m.profiles.find(p => p.id === m.activeProfileId);
      if (r.command === 'cancel') {
        firstUse.arm();
        if (firstUse.useFirstUse.getState().current) firstUse.finish('interrupted');
      } else if (r.command) {
        if (!m.firstUseRuntime || !profile || m.sessionState !== 'ready' || m.connectionPreview || m.activeJobPurpose) throw new Error('Connect the driver and wait until ready.');
        const id = firstUse.identity(profile.id, m.firstUseRuntime, profile.preset_id, profile.preset_version);
        if (r.command === 'decline') firstUse.decline(id);
        else if (r.command === 'arm' || r.command === 'begin') {
          firstUse.arm(id, r.repeat);
          if (firstUse.useFirstUse.getState().armed?.key !== id.key) throw new Error('Finish the previous review first.');
          if (r.command === 'begin') firstUse.begin(profile.id, false);
        } else throw new Error('Unknown driver check command.');
      }
      return { ...firstUse.useFirstUse.getState(), diagnostic_ms: firstUse.captureArgs()[0] };
    }
    case 'measure': return measure(r);
    case 'layout': return layout(r);
    case 'preferences': return preferences(r);
    case 'update': return update(r.command);
    case 'light': {
      const light = loadBslWorkLightState(r.profile_id);
      if (r.on != null) light.on = r.on;
      if (r.brightness != null) light.brightness = Math.min(100, r.brightness);
      saveBslWorkLightState(light, r.profile_id);
      return loadBslWorkLightState(r.profile_id);
    }
    case 'remoteMode': {
      const s = useRemoteHostStore.getState();
      if (s.enabled !== r.remote) {
        if (s.busy || (s.enabled ? remoteJobActive(s.snapshot) : useMachineStore.getState().sessionState !== 'disconnected')) throw new Error('Connection mode is locked.');
        useRemoteHostStore.setState({ enabled: r.remote });
      }
      return { remote: useRemoteHostStore.getState().enabled };
    }
    case 'live': {
      const camera = useCameraStore.getState();
      if (r.watch != null) cameraControl.run(r.watch);
      if (r.exposure != null || r.shadows != null) camera.setOverlayTone({
        exposure: r.exposure ?? camera.overlayTone.exposure, shadows: r.shadows ?? camera.overlayTone.shadows,
      });
      await new Promise(resolve => setTimeout(resolve, 0));
      return { tone: useCameraStore.getState().overlayTone, live: cameraControl.current?.() ?? null };
    }
    case 'canvas': {
      const ps = useProjectStore.getState();
      const ui = useUiStore.getState();
      if (ps.project?.metadata.project_id !== r.project_id || !ps.project || isModalDialogOpen() || ps.loading || ui.nestingInProgress || ui.workspaceMode !== 'design') throw new Error('Open the matching design and finish other edits first.');
      if (r.command === 'isolate') {
        if (r.path?.some(id => !ps.project?.objects.some(o => o.id === id && o.data.type === 'group'))) throw new Error('Unknown group.');
        ui.setSelectionIsolationPath(r.path ?? []);
        return useUiStore.getState().selectionIsolationPath;
      }
      const tool = r.tool === 'rectangle' ? 'rect' : r.tool === 'two_point' ? 'two_point_rotate_scale' : r.tool;
      if (ui.activeTool !== tool || tool === 'laser_position' || ui.textEditObjectId) throw new Error('Select the requested artwork tool first.');
      return canvasControl.run({ command: r.command ?? '', tool, points: r.points ?? [], shift: !!r.shift, alt: !!r.alt, ctrl: !!r.ctrl });
    }
    default: throw new Error('Unknown workspace tool.');
  }
}

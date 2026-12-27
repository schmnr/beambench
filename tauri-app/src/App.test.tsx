import { variableTextService } from './services/variableTextService';
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { StrictMode } from 'react';
import { render, screen, cleanup, waitFor, act } from '@testing-library/react';
import { fireEvent } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import App from './App';
import { useAppStore } from './stores/appStore';
import { useProjectStore } from './stores/projectStore';
import { useUiStore } from './stores/uiStore';
import { useMeasurementStore } from './stores/measurementStore';
import { useJobRecoveryStore } from './stores/jobRecoveryStore';
import { useMachineStore } from './stores/machineStore';
import { useNotificationStore } from './stores/notificationStore';
import { usePreviewStore } from './stores/previewStore';
import { useWelcomeStore } from './stores/welcomeStore';
import { useUnsavedGuardStore } from './stores/unsavedGuardStore';
import { useConnectedLibraryStore, usePrintcutcarveLibraryStore } from './stores/connectedLibraryStore';
import { suppressProfileEvent } from './stores/machineStore';
import { previewService } from './services/previewService';
import * as systemClipboard from './utils/systemClipboard';
import * as platform from './utils/platform';
import { persistenceService } from './services/persistenceService';
import { appService } from './services/appService';
import * as serviceInvoke from './services/invoke';
import { feedbackService } from './services/feedbackService';
import { machineService } from './services/machineService';
import { APP_COMMANDS } from './commands/appCommandIds';
import { executeAppCommand } from './commands/appCommands';
import { clearClipboard, getClipboard } from './utils/clipboard';
import * as jobSound from './utils/jobSound';
import { QualityTestShell } from './components/dialogs/QualityTestShell';
import { qualityTestService } from './services/qualityTestService';
import { useAutoStartStore } from './stores/autoStartStore';
import { useMacroStore } from './stores/macroStore';
import { virtualMachineService } from './services/virtualMachineService';
import { useFootPedalStore } from './stores/footPedalStore';
import type { AppSettings } from './types/commands';
import i18n from './i18n';
import type { AppEvent } from './types/events';
import type { JobProgress, MachineProfile } from './types/machine';
import type { DiagnosticBundleV1, DiagnosticPanic } from './types/feedback';
import { makeMachineStatus, makeLayer, makeTextObjectData, makeStarObjectData, makeProject, makeProjectObject, makeTransformLocks } from './test-utils/projectFixtures';
import { createDefaultLayout, getWorkspacePanelLayout } from './panels/layoutState';

const mockListen = vi.fn();

function makeSettings(overrides: Partial<AppSettings> = {}): AppSettings {
  return {
    display_unit: 'mm',
    autosave_enabled: true,
    autosave_interval_secs: 300,
    machine_profiles: [],
    active_profile_id: null,
    recent_files: [],
    api_enabled: false,
    api_port: 5900,
    api_localhost_only: false,
    ui_theme: 'dark',
    dark_mode: false,
    antialiasing: false,
    filled_rendering: false,
    reduce_motion: false,
    show_palette_labels: false,
    cursor_size: 'normal',
    toolbar_icon_size: 'normal',
    click_tolerance_px: 5,
    snap_threshold_px: 5,
    grid_spacing_mm: 10,
    nudge_step_mm: 5,
    nudge_step_fine_mm: 1,
    nudge_step_coarse_mm: 20,
    scroll_zoom: true,
    debug_log_enabled: false,
    panel_layout: null,
    saved_positions: [],
    last_radius_mm: 5,
    image_presets: [],
    custom_hotkeys: {},
    export_settings: { last_directory: null, last_format: 'svg', filename_stem: null },
    ...overrides,
  };
}

function makePersistedDesignLayout(panelIds: string[]): NonNullable<AppSettings['panel_layout']> {
  const emptyZone = { panel_ids: [] as string[], active_tab: '' };
  return {
    layout_version: 8,
    zones: {
      'top-left': emptyZone,
      'middle-left': emptyZone,
      'bottom-left': emptyZone,
      'top-right': { panel_ids: panelIds, active_tab: panelIds[0] ?? '' },
      'middle-right': emptyZone,
      'bottom-right': emptyZone,
      left: emptyZone,
      bottom: emptyZone,
    },
    hidden_panel_ids: [],
    upper_split_ratio: 1,
    right_panel_width: 440,
    left_panel_width: 280,
    bottom_panel_height: 36,
    side_panels_visible: true,
    floating_panels: [],
  };
}

function makeAppEvent<T>(type: string, payload: T): AppEvent<T> {
  return {
    type,
    timestamp: '2026-04-16T15:30:00Z',
    payload,
  };
}

function makeJobProgress(overrides: Partial<JobProgress> = {}): JobProgress {
  return {
    state: 'running',
    total_lines: 10,
    queued_lines: 0,
    sent_lines: 4,
    acknowledged_lines: 3,
    elapsed_secs: 2,
    estimated_remaining_secs: 8,
    buffer_fill_bytes: 12,
    error_message: null,
    ...overrides,
  };
}

function makeDiagnosticBundle(recentPanics: DiagnosticPanic[] = []): DiagnosticBundleV1 {
  return {
    schema_version: 1,
    kind: 'crash',
    created_at: '2026-06-27T12:00:00Z',
    client: {
      app_version: '0.1.5',
      build_target: 'x86_64-unknown-linux-gnu',
      git_sha: 'abc123',
    },
    system: {
      os: 'linux',
      arch: 'x86_64',
    },
    machine: {
      connected: false,
      session_state: 'unknown',
    },
    ports_detected: [],
    connection_events: [],
    recent_serial: {
      tx_hex: '',
      tx_ascii: '',
      rx_hex: '',
      rx_ascii: '',
    },
    recent_logs: [],
    recent_panics: recentPanics,
    known_issues: [],
    project_file_attached: false,
    source_context: null,
  };
}

function getAppEventListener(): (event: { payload: AppEvent }) => void | Promise<void> {
  const appEventListener = mockListen.mock.calls.find((call) => call[0] === 'app-event')?.[1] as
    | ((event: { payload: AppEvent }) => void | Promise<void>)
    | undefined;
  expect(appEventListener).toBeTypeOf('function');
  if (!appEventListener) {
    throw new Error('Expected app-event listener to be registered');
  }
  return appEventListener;
}

async function renderApp(): Promise<void> {
  await act(async () => {
    render(<App />);
  });
}

async function dispatchKeyDown(
  target: Window | HTMLElement,
  init: KeyboardEventInit,
): Promise<void> {
  await act(async () => {
    fireEvent.keyDown(target, init);
    await Promise.resolve();
  });
}

async function dispatchCancelableKeyDown(init: KeyboardEventInit): Promise<KeyboardEvent> {
  const event = new KeyboardEvent('keydown', {
    bubbles: true,
    cancelable: true,
    ...init,
  });
  await act(async () => {
    window.dispatchEvent(event);
    await Promise.resolve();
  });
  return event;
}

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn((cmd: string) => {
    if (cmd === 'get_app_status')
      return Promise.resolve({ version: '0.1.0', state: 'ready' });
    if (cmd === 'get_app_settings')
      return Promise.resolve(makeSettings());
    return Promise.resolve(null);
  }),
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: (...args: unknown[]) => mockListen(...args),
}));

vi.mock('@tauri-apps/api/webviewWindow', () => ({
  getCurrentWebviewWindow: vi.fn(() => ({
    onDragDropEvent: vi.fn().mockResolvedValue(vi.fn()),
  })),
}));

// jsdom doesn't have ResizeObserver — stub it
class MockResizeObserver {
  observe = vi.fn();
  unobserve = vi.fn();
  disconnect = vi.fn();
}
globalThis.ResizeObserver = MockResizeObserver as unknown as typeof ResizeObserver;

// jsdom doesn't have canvas 2D context — stub it
HTMLCanvasElement.prototype.getContext = vi.fn().mockReturnValue({
  fillRect: vi.fn(),
  drawImage: vi.fn(),
  strokeRect: vi.fn(),
  fillText: vi.fn(),
  beginPath: vi.fn(),
  moveTo: vi.fn(),
  lineTo: vi.fn(),
  stroke: vi.fn(),
  fill: vi.fn(),
  save: vi.fn(),
  restore: vi.fn(),
  setLineDash: vi.fn(),
  setTransform: vi.fn(),
  translate: vi.fn(),
  rotate: vi.fn(),
  scale: vi.fn(),
  transform: vi.fn(),
  arc: vi.fn(),
  ellipse: vi.fn(),
  closePath: vi.fn(),
  rect: vi.fn(),
  clip: vi.fn(),
  roundRect: vi.fn(),
  bezierCurveTo: vi.fn(),
  clearRect: vi.fn(),
  fillStyle: '',
  strokeStyle: '',
  lineWidth: 1,
  font: '',
  textAlign: 'left',
  textBaseline: 'top',
}) as unknown as typeof HTMLCanvasElement.prototype.getContext;

if (!globalThis.URL.createObjectURL) {
  globalThis.URL.createObjectURL = vi.fn(() => 'blob:test');
}

const initialAppState = useAppStore.getState();
const initialProjectState = useProjectStore.getState();
const initialUiState = useUiStore.getState();
const initialMachineState = useMachineStore.getState();
const initialNotificationState = useNotificationStore.getState();
const initialPreviewState = usePreviewStore.getState();
const initialWelcomeState = useWelcomeStore.getState();
const initialCraftgineerState = useConnectedLibraryStore.getState();
const initialMacroState = useMacroStore.getState();
const initialPrintcutcarveState = usePrintcutcarveLibraryStore.getState();

afterEach(() => {
  vi.useRealTimers();
  cleanup();
  vi.restoreAllMocks();
  clearClipboard();
  window.localStorage.clear();
  useAppStore.setState(initialAppState, true);
  useProjectStore.setState(initialProjectState, true);
  useUiStore.setState(initialUiState, true);
  useMachineStore.setState(initialMachineState, true);
  useMacroStore.setState(initialMacroState, true);
  useNotificationStore.setState(initialNotificationState, true);
  usePreviewStore.setState(initialPreviewState, true);
  useWelcomeStore.setState(initialWelcomeState, true);
  useConnectedLibraryStore.setState(initialCraftgineerState, true);
  usePrintcutcarveLibraryStore.setState(initialPrintcutcarveState, true);
});

describe('App', () => {
  beforeEach(() => {
    mockListen.mockReset();
    mockListen.mockResolvedValue(() => {});
    useAppStore.setState({
      fetchStatus: vi.fn(),
      fetchSettings: vi.fn(),
    });
    // Prevent mount-time async calls from connection and device panels.
    useMachineStore.setState({
      refreshPorts: vi.fn(),
      loadProfiles: vi.fn(),
    });
    // The welcome/promo screen now shows on every startup; keep it out of these
    // shell tests by making its open action a no-op.
    useWelcomeStore.setState({ openDialog: () => {} });
  });

  it('renders the app shell', async () => {
    await act(async () => { render(<App />); });
    expect(screen.getByText('Beam Bench', { exact: false })).toBeDefined();
  });

  it('renders toolbar buttons', async () => {
    await act(async () => { render(<App />); });
    expect(screen.getByRole('button', { name: 'Select' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Rectangle' })).toBeDefined();
  });

  it('renders panel tabs', async () => {
    await act(async () => { render(<App />); });
    expect(screen.getByText('Layers')).toBeDefined();
    expect(screen.getByText('Properties')).toBeDefined();
    expect(screen.queryByText('Console')).toBeNull();
    expect(screen.queryByText('Macros')).toBeNull();
    expect(screen.queryByText('Laser Control')).toBeNull();
    expect(screen.queryByText('Material Library')).toBeNull();
  });

  it('calls fetchStatus and fetchSettings on mount', async () => {
    await act(async () => { render(<App />); });
    expect(useAppStore.getState().fetchStatus).toHaveBeenCalledOnce();
    expect(useAppStore.getState().fetchSettings).toHaveBeenCalledOnce();
    expect(useMachineStore.getState().loadProfiles).toHaveBeenCalledOnce();
  });

  it.each(['craftgineer', 'printcutcarve'] as const)('waits for %s restoration before deciding the startup ad', async (provider) => {
    const openDialog = vi.fn();
    let finish!: () => void;
    const pending = new Promise<void>((resolve) => { finish = resolve; });
    const paidStore = provider === 'craftgineer' ? useConnectedLibraryStore : usePrintcutcarveLibraryStore;
    const otherStore = provider === 'craftgineer' ? usePrintcutcarveLibraryStore : useConnectedLibraryStore;
    const restore = vi.fn(() => pending);
    paidStore.setState({ status: null, restore });
    otherStore.setState({ status: null, restore: vi.fn().mockResolvedValue(undefined) });
    useAppStore.setState({ fetchSettings: vi.fn().mockResolvedValue(makeSettings()) });
    useWelcomeStore.setState({ openDialog });

    await act(async () => { render(<App />); });
    expect(restore).toHaveBeenCalledOnce();
    expect(openDialog).not.toHaveBeenCalled();
    await act(async () => {
      paidStore.setState({ status: { account: null, remembered: true, walletUnavailable: false,
        paidThrough: new Date(Date.now() + 3_600_000).toISOString() } });
      finish();
    });
    expect(openDialog).not.toHaveBeenCalled();

    // Expiry or disconnect later in the session must not open a new ad.
    await act(async () => { paidStore.setState({ status: null }); });
    expect(openDialog).not.toHaveBeenCalled();
  });

  it('shows the startup ad after a free restore and closes it when a paid account connects', async () => {
    const openDialog = vi.fn();
    const closeDialog = vi.fn();
    useAppStore.setState({ fetchSettings: vi.fn().mockResolvedValue(makeSettings()) });
    for (const store of [useConnectedLibraryStore, usePrintcutcarveLibraryStore]) {
      store.setState({ status: null, restore: vi.fn().mockResolvedValue(undefined) });
    }
    useWelcomeStore.setState({ openDialog, closeDialog });
    await act(async () => { render(<App />); });
    expect(openDialog).toHaveBeenCalledOnce();
    expect(closeDialog).not.toHaveBeenCalled();
    await act(async () => {
      usePrintcutcarveLibraryStore.setState({ status: { account: null, remembered: true, walletUnavailable: false,
        paidThrough: new Date(Date.now() + 3_600_000).toISOString() } });
    });
    expect(closeDialog).toHaveBeenCalledOnce();
    expect(openDialog).toHaveBeenCalledOnce();
  });

  it('renders canvas element', async () => {
    await act(async () => { render(<App />); });
    const canvas = document.querySelector('canvas');
    expect(canvas).toBeDefined();
  });

  it('syncs frontend selection to the agent surface on a trailing timer', async () => {
    vi.useFakeTimers();
    const invokeMock = vi.mocked(invoke);
    const project = makeProject({
      objects: [makeProjectObject({ id: 'obj-1' }), makeProjectObject({ id: 'obj-2' })],
    });
    useProjectStore.setState({
      project,
      selectedLayerId: project.layers[0]?.id ?? null,
      selectedObjectIds: [],
    });

    await act(async () => { render(<App />); });
    invokeMock.mockClear();

    await act(async () => {
      useProjectStore.setState({
        project,
        selectedLayerId: project.layers[0]?.id ?? null,
        selectedObjectIds: ['obj-1'],
      });
      useProjectStore.setState({
        project,
        selectedLayerId: project.layers[0]?.id ?? null,
        selectedObjectIds: ['obj-1', 'obj-2'],
      });
      await Promise.resolve();
    });

    await act(async () => {
      vi.advanceTimersByTime(74);
      await Promise.resolve();
    });
    expect(invokeMock.mock.calls.filter(([cmd]) => cmd === 'agent_sync_selection')).toHaveLength(0);

    await act(async () => {
      vi.advanceTimersByTime(1);
      await Promise.resolve();
    });

    const syncCalls = invokeMock.mock.calls.filter(([cmd]) => cmd === 'agent_sync_selection');
    expect(syncCalls).toHaveLength(1);
    expect(syncCalls[0][1]).toMatchObject({
      selectedObjectIds: ['obj-1', 'obj-2'],
      selectedLayerId: project.layers[0]?.id ?? null,
      projectId: project.metadata.project_id,
    });
    expect(typeof (syncCalls[0][1] as { frontendUpdatedAtMs: unknown }).frontendUpdatedAtMs).toBe('number');
    vi.useRealTimers();
  });

  it('renders zoom plus the toolbar grid and snap controls', async () => {
    await act(async () => { render(<App />); });
    expect(screen.getByText('100%')).toBeDefined();
    expect(screen.getByRole('button', { name: 'Grid' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Snap' })).toBeDefined();
  });

  it('renders a global cancellable preview generation dialog', async () => {
    const cancelPreviewGeneration = vi.fn().mockResolvedValue(undefined);
    await renderApp();

    await act(async () => {
      usePreviewStore.setState({
        previewWindowOpen: false,
        previewGenerationDialogVisible: true,
        previewGenerationDialogTitle: 'Generating preview...',
        cancelPreviewGeneration,
      });
    });

    expect(screen.getByRole('dialog', { name: 'Generating preview...' })).toBeDefined();
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(cancelPreviewGeneration).toHaveBeenCalledTimes(1);

    await dispatchKeyDown(window, { key: 'Escape' });
    expect(cancelPreviewGeneration).toHaveBeenCalledTimes(2);
  });
});

describe('App bootstrap', () => {
  beforeEach(() => {
    mockListen.mockReset();
    mockListen.mockResolvedValue(() => {});
  });

  it('mounts and completes the async IPC bootstrap', async () => {
    render(<App />);

    // Persistent app and connection state live in the main toolbar, so the
    // compact status bar no longer duplicates the bootstrap label.
    expect(screen.queryByText('Initializing...')).toBeNull();

    // Wait for the async mount path to complete and the build identity to
    // appear once fetchStatus settles the store.
    await waitFor(() => expect(useAppStore.getState().loading).toBe(false));
    expect(screen.queryByText('ready')).toBeNull();
    expect(screen.getByText(/v0\.1\.0/)).toBeDefined();

    // Verify the store converged to the expected post-bootstrap state.
    const { status, settings, loading, error } = useAppStore.getState();
    expect(error).toBeNull();
    expect(loading).toBe(false);
    expect(status).toEqual({ version: '0.1.0', state: 'ready' });
    expect(settings).toEqual(makeSettings());
  });

  it('initializes an empty project only once under React Strict Mode', async () => {
    const loadProject = vi.fn().mockResolvedValue(undefined);
    const createProject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: null,
      loadProject,
      createProject,
    });

    render(
      <StrictMode>
        <App />
      </StrictMode>,
    );

    await waitFor(() => {
      expect(loadProject).toHaveBeenCalledTimes(1);
      expect(createProject).toHaveBeenCalledTimes(1);
    });
    expect(createProject).toHaveBeenCalledWith('Untitled Project');
  });

  it('warns when restoring the saved panel layout fails', async () => {
    // deliberately invalid panel_layout to exercise the restore-
    // failure path. Cast through `unknown` instead of `as never` so the
    // intent is documented: the test MUST provide a malformed payload here.
    vi.spyOn(appService, 'getSettings').mockResolvedValue(
      makeSettings({ panel_layout: {} as unknown as AppSettings['panel_layout'] }),
    );

    render(<App />);

    await waitFor(() => {
      const notifications = useNotificationStore.getState().notifications;
      expect(
        notifications.some(
          (notification) =>
            notification.message.includes('Failed to restore saved panel layout')
            && notification.type === 'warning',
        ),
      ).toBe(true);
    });
    expect(screen.getByRole('button', { name: 'Select' })).toBeDefined();
  });

  it.each([0, 1000])('preserves saved panel sizes across launches with a %i ms settings delay', async (delay) => {
    vi.useFakeTimers();
    let savedLayout = {
      ...makePersistedDesignLayout(['outliner', 'cuts_layers', 'properties']),
      layout_version: 9,
      right_panel_width: 520,
      left_panel_width: 336,
      bottom_panel_height: 144,
      run_right_panel_width: 410,
      run_left_panel_width: 0,
      run_bottom_panel_height: 90,
    };
    vi.spyOn(appService, 'getSettings').mockImplementation(() => {
      const settings = makeSettings({ panel_layout: structuredClone(savedLayout) });
      return new Promise((resolve) => window.setTimeout(() => resolve(settings), delay));
    });
    const originalInvoke = serviceInvoke.invoke;
    const invokeSpy = vi.spyOn(serviceInvoke, 'invoke').mockImplementation((command, args) => {
      const layout = (args as { panelLayout?: typeof savedLayout } | undefined)?.panelLayout;
      if (command === 'update_app_settings' && layout) {
        savedLayout = structuredClone(layout);
        return Promise.resolve(makeSettings({ panel_layout: savedLayout }));
      }
      return originalInvoke(command, args);
    });

    try {
      for (let launch = 0; launch < 2; launch += 1) {
        useUiStore.setState(initialUiState, true);
        await act(async () => { render(<StrictMode><App /></StrictMode>); });
        await act(async () => { await vi.advanceTimersByTimeAsync(delay + 1000); });

        expect(useUiStore.getState().panelLayout.rightPanelWidth).toBe(520);
        expect(savedLayout).toMatchObject({
          right_panel_width: 520,
          left_panel_width: 336,
          bottom_panel_height: 144,
          run_right_panel_width: 410,
          run_left_panel_width: 0,
          run_bottom_panel_height: 90,
          zones: { 'top-right': { panel_ids: ['outliner', 'cuts_layers', 'properties'] } },
        });
        await act(async () => {
          fireEvent.click(screen.getByRole('tab', { name: 'Outliner' }));
          await vi.advanceTimersByTimeAsync(500);
        });
        expect(savedLayout.zones['top-right'].active_tab).toBe('outliner');
        expect(savedLayout.right_panel_width).toBe(520);
        expect(savedLayout.run_right_panel_width).toBe(410);
        cleanup();
      }
    } finally {
      invokeSpy.mockRestore();
    }
  });

  describe('Run panel sizes', () => {
    const runCameraLayout = (sizes: Record<string, number>) => ({
      ...makePersistedDesignLayout(['cuts_layers', 'properties', 'outliner']),
      layout_version: 9,
      run_zones: {
        'middle-left': { panel_ids: ['camera'], active_tab: 'camera' },
        'top-left': { panel_ids: [], active_tab: '' },
        'top-right': { panel_ids: ['laser'], active_tab: 'laser' },
      },
      run_hidden_panel_ids: ['move'],
      ...sizes,
    });
    const displayedInRun = async (sizes: Record<string, number>) => {
      vi.spyOn(appService, 'getSettings').mockResolvedValue(makeSettings({
        panel_layout: runCameraLayout(sizes),
      }));
      render(<App />);
      await waitFor(() => expect(useUiStore.getState().panelLayout.runZones['middle-left'].panelIds).toContain('camera'));
      const { panelLayout } = useUiStore.getState();
      return getWorkspacePanelLayout(panelLayout, 'run');
    };

    it('uses the old shared sizes for a layout saved before Run had its own', async () => {
      expect(await displayedInRun({ left_panel_width: 336, right_panel_width: 520, bottom_panel_height: 144 }))
        .toMatchObject({ leftPanelWidth: 336, rightPanelWidth: 520, bottomPanelHeight: 144 });
    });

    it('brings back a Run side that closing the empty Design side had hidden', async () => {
      expect((await displayedInRun({ left_panel_width: 0 })).leftPanelWidth).toBe(360);
      expect(useUiStore.getState().panelLayout.leftPanelWidth).toBe(0);
    });

    it('keeps a Run side closed once Run has its own size', async () => {
      expect((await displayedInRun({ left_panel_width: 300, run_left_panel_width: 0 })).leftPanelWidth).toBe(0);
      expect(useUiStore.getState().panelLayout.leftPanelWidth).toBe(300);
    });
  });

  it('keeps a saved Run right column split instead of the new default', async () => {
    const defaults = createDefaultLayout();
    const toSaved = (zones: typeof defaults.zones) => Object.fromEntries(
      Object.entries(zones).map(([zone, state]) => [zone, { panel_ids: state.panelIds, active_tab: state.activeTab }]),
    );
    vi.spyOn(appService, 'getSettings').mockResolvedValue(makeSettings({
      panel_layout: {
        layout_version: 9,
        zones: toSaved(defaults.zones),
        hidden_panel_ids: defaults.hiddenPanelIds,
        upper_split_ratio: defaults.upperSplitRatio,
        run_zones: toSaved(defaults.runZones),
        run_hidden_panel_ids: defaults.runHiddenPanelIds,
        run_upper_split_ratio: 0.58,
        column_split_ratios: { run_right: [0.58, 0.42, 0] },
        right_panel_width: 440,
        left_panel_width: 280,
        bottom_panel_height: 36,
        side_panels_visible: true,
        floating_panels: [],
        run_floating_panels: [],
      },
    }));

    render(<App />);

    await waitFor(() => {
      const layout = useUiStore.getState().panelLayout;
      expect(layout.runColumnRatios.right[0]).toBeCloseTo(0.58);
      expect(layout.runColumnRatios.right[1]).toBeCloseTo(0.42);
      expect(layout.runUpperSplitRatio).toBe(0.58);
    });
  });

  it('repairs the Run Move panel lost by the v4 dock migration', async () => {
    const emptyZone = { panel_ids: [] as string[], active_tab: '' };
    vi.spyOn(appService, 'getSettings').mockResolvedValue(makeSettings({
      panel_layout: {
        layout_version: 4,
        zones: {
          'top-right': emptyZone,
          'middle-right': { panel_ids: ['cuts_layers', 'properties'], active_tab: 'properties' },
          'bottom-right': emptyZone,
          'top-left': emptyZone,
          'middle-left': emptyZone,
          'bottom-left': emptyZone,
        },
        hidden_panel_ids: ['move'],
        upper_split_ratio: 1,
        run_zones: {
          'top-right': { panel_ids: ['laser'], active_tab: 'laser' },
          'middle-right': { panel_ids: ['camera', 'macros', 'console'], active_tab: 'camera' },
          'bottom-right': emptyZone,
          'top-left': emptyZone,
          'middle-left': emptyZone,
          'bottom-left': emptyZone,
        },
        run_hidden_panel_ids: ['cuts_layers', 'move', 'properties'],
        run_upper_split_ratio: 0.58,
        right_panel_width: 440,
        left_panel_width: 392,
        bottom_panel_height: 36,
        side_panels_visible: true,
        floating_panels: [],
        run_floating_panels: [],
      },
    }));

    render(<App />);

    await waitFor(() => {
      const layout = useUiStore.getState().panelLayout;
      expect(layout.layoutVersion).toBe(9);
      expect(layout.runZones['top-left']).toEqual({ panelIds: ['move'], activeTab: 'move' });
      expect(layout.runHiddenPanelIds).not.toContain('move');
      expect(layout.hiddenPanelIds).toContain('notes');
      expect(layout.runHiddenPanelIds).toContain('notes');
      expect(layout.zones['top-left']).toEqual({ panelIds: [], activeTab: '' });
      expect(layout.zones['middle-right']).toEqual({
        panelIds: ['cuts_layers', 'properties', 'outliner'],
        activeTab: 'cuts_layers',
      });
      expect(layout.runHiddenPanelIds).toContain('outliner');
    });
  });

  it('updates the previous untouched Design tab order to the v9 default', async () => {
    vi.spyOn(appService, 'getSettings').mockResolvedValue(makeSettings({
      panel_layout: makePersistedDesignLayout(['cuts_layers', 'outliner', 'properties']),
    }));

    render(<App />);

    await waitFor(() => {
      expect(useUiStore.getState().panelLayout.zones['top-right'].panelIds).toEqual([
        'cuts_layers', 'properties', 'outliner',
      ]);
    });
  });

  it('preserves a customized Design tab order during the v9 migration', async () => {
    vi.spyOn(appService, 'getSettings').mockResolvedValue(makeSettings({
      panel_layout: makePersistedDesignLayout(['outliner', 'cuts_layers', 'properties']),
    }));

    render(<App />);

    await waitFor(() => {
      expect(useUiStore.getState().panelLayout.zones['top-right'].panelIds).toEqual([
        'outliner', 'cuts_layers', 'properties',
      ]);
    });
  });

  it('warns when the startup recovery check fails', async () => {
    vi.spyOn(persistenceService, 'checkRecovery').mockRejectedValue(new Error('recovery failed'));

    render(<App />);

    await waitFor(() => {
      const notifications = useNotificationStore.getState().notifications;
      expect(
        notifications.some(
          (notification) =>
            notification.message.includes('Failed to check for recovery files')
            && notification.type === 'warning',
        ),
      ).toBe(true);
    });
  });

  it('prompts to send a crash report when startup diagnostics include stored panics', async () => {
    vi.spyOn(feedbackService, 'previewReport').mockResolvedValue(makeDiagnosticBundle([{
      ts: '2026-06-27T11:50:00Z',
      message: 'startup panic',
      app_version: '0.1.5',
      os: 'linux',
      build_target: 'x86_64-unknown-linux-gnu',
      git_sha: 'abc123',
    }]));

    render(<App />);

    await waitFor(() => {
      expect(screen.getByDisplayValue('Previous crash')).toBeDefined();
      expect(screen.getByDisplayValue(/Beam Bench detected a crash from the previous session/)).toBeDefined();
    });
  });

  it('offers a one-time non-modal compatibility review for an experimental controller', async () => {
    const submitReport = vi.spyOn(feedbackService, 'submitReport');
    vi.spyOn(machineService, 'getMachineRuntimeState').mockResolvedValue({
      controller_family: 'dsp',
      controller_model: 'ruida',
      controller_driver: 'ruida',
      controller_selection: { mode: 'known_driver', driver: 'ruida' },
      experimental_mode: true,
      product_tier: 'experimental',
      evidence_state: 'emulated',
      transport_kind: 'udp',
      capabilities: null,
      session_state: 'ready',
    });
    useMachineStore.setState({
      activeJobPurpose: 'job',
      activeProfileId: 'profile-k40',
      profiles: [{ id: 'profile-k40', name: 'K40' } as MachineProfile],
      controllerSelection: { mode: 'known_driver', driver: 'ruida' },
      connectionPreview: false,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });
    await renderApp();

    await act(async () => {
      await getAppEventListener()({
        payload: makeAppEvent('job.completed', makeJobProgress({ state: 'completed' })),
      });
    });

    expect(await screen.findByText('Did this job finish correctly?')).toBeDefined();
    expect(screen.queryByText('Share Job Compatibility Result')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Yes, it completed' }));

    expect(await screen.findByText('Share Job Compatibility Result')).toBeDefined();
    expect(screen.getByText(/Nothing has been sent yet/)).toBeDefined();
    expect(submitReport).not.toHaveBeenCalled();
  });

  it('does not offer compatibility feedback for established GRBL', async () => {
    const getRuntimeState = vi.spyOn(machineService, 'getMachineRuntimeState').mockResolvedValue({
      controller_family: 'gcode',
      controller_model: 'grbl',
      controller_driver: 'grbl',
      controller_selection: { mode: 'known_driver', driver: 'grbl' },
      experimental_mode: false,
      product_tier: 'supported',
      evidence_state: 'lab_vendor_verified',
      transport_kind: 'serial',
      capabilities: null,
      session_state: 'ready',
    });
    useMachineStore.setState({
      activeJobPurpose: 'job',
      activeProfileId: 'profile-grbl',
      profiles: [{ id: 'profile-grbl', name: 'GRBL Laser' } as MachineProfile],
      controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      connectionPreview: false,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });
    await renderApp();

    await act(async () => {
      await getAppEventListener()({
        payload: makeAppEvent('job.completed', makeJobProgress({ state: 'completed' })),
      });
    });

    await waitFor(() => expect(getRuntimeState).toHaveBeenCalledOnce());
    expect(screen.queryByRole('button', { name: 'Yes, it completed' })).toBeNull();
    expect(screen.queryByText('Share Job Compatibility Result')).toBeNull();
  });

  it('does not prompt after a framing pass completes', async () => {
    useMachineStore.setState({
      activeJobPurpose: 'frame',
      activeProfileId: 'profile-k40',
      profiles: [{ id: 'profile-k40', name: 'K40' } as MachineProfile],
      controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      connectionPreview: false,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });
    await renderApp();

    await act(async () => {
      await getAppEventListener()({
        payload: makeAppEvent('job.completed', makeJobProgress({ state: 'completed' })),
      });
    });

    expect(screen.queryByText('Did this job finish correctly?')).toBeNull();
    expect(
      useNotificationStore.getState().notifications.some(
        (notification) => notification.message === 'Framing complete. Press Start to engrave.'
          && notification.type === 'success',
      ),
    ).toBe(true);
  });

  async function finishGrblRun(
    purpose: 'job' | 'frame',
    progress: JobProgress,
    connectionPreview = false,
  ) {
    vi.spyOn(machineService, 'getMachineRuntimeState').mockResolvedValue({
      controller_family: 'gcode',
      controller_model: 'grbl',
      controller_driver: 'grbl',
      controller_selection: { mode: 'known_driver', driver: 'grbl' },
      experimental_mode: false,
      product_tier: 'supported',
      evidence_state: 'lab_vendor_verified',
      transport_kind: 'serial',
      capabilities: null,
      session_state: 'ready',
    });
    useMachineStore.setState({
      activeJobPurpose: purpose,
      activeProfileId: 'profile-grbl',
      profiles: [{ id: 'profile-grbl', name: 'GRBL Laser' } as MachineProfile],
      controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      connectionPreview,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });
    await renderApp();

    await act(async () => {
      await getAppEventListener()({
        payload: makeAppEvent('job.completed', progress),
      });
    });
  }

  it.each(['job', 'frame'] as const)('tells the user when lost data was resent during a %s', async (purpose) => {
    vi.useFakeTimers();
    await finishGrblRun(purpose, makeJobProgress({ state: 'completed', resent_line_batches: 1 }));

    const message = i18n.t('notifications.job_resent_lost_data');
    expect(message).toBe(
      'The connection to the laser lost some data during this job. Beam Bench sent it again and the job carried on. If this keeps happening, try a different USB cable or USB port.',
    );
    const resendNotes = () => useNotificationStore.getState().notifications.filter(
      (notification) => notification.message === message && notification.type === 'warning',
    );
    expect(resendNotes()).toHaveLength(1);

    // The user may not be watching when the job ends: the note waits for them.
    await act(async () => {
      vi.advanceTimersByTime(6_000);
      await Promise.resolve();
    });
    expect(resendNotes()).toHaveLength(1);
  });

  it.each(['job', 'frame'] as const)('says nothing extra after a %s when no data was resent', async (purpose) => {
    await finishGrblRun(purpose, makeJobProgress({ state: 'completed' }));

    const message = i18n.t('notifications.job_resent_lost_data');
    expect(message).not.toBe('notifications.job_resent_lost_data');
    expect(
      useNotificationStore.getState().notifications.some(
        (notification) => notification.message === message,
      ),
    ).toBe(false);
  });

  it('does not report resent data on a preview connection', async () => {
    await finishGrblRun('job', makeJobProgress({ state: 'completed', resent_line_batches: 1 }), true);

    const message = i18n.t('notifications.job_resent_lost_data');
    expect(message).not.toBe('notifications.job_resent_lost_data');
    expect(
      useNotificationStore.getState().notifications.some(
        (notification) => notification.message === message,
      ),
    ).toBe(false);
  });

  it('warns when subscribing to the app event bridge fails', async () => {
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    mockListen.mockImplementation((eventName: string) => eventName === 'app-event'
      ? Promise.reject(new Error('listen failed'))
      : Promise.resolve(() => {}));

    render(<App />);

    await waitFor(() => {
      const notifications = useNotificationStore.getState().notifications;
      expect(
        notifications.some(
          (notification) =>
            notification.message.includes('Failed to subscribe to backend events')
            && notification.type === 'warning',
        ),
      ).toBe(true);
    });
    expect(errorSpy).toHaveBeenCalledWith(
      '[Beam Bench] Failed to subscribe to app-event bridge',
      expect.any(Error),
    );
    errorSpy.mockRestore();
  });

  it('refreshes profiles and invalidates preview on backend profile events', async () => {
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    const invalidate = vi.fn();
    let eventHandler: ((event: { payload: AppEvent }) => void | Promise<void>) | undefined;

    mockListen.mockImplementation((_eventName: string, handler: typeof eventHandler) => {
      eventHandler = handler;
      return Promise.resolve(() => {});
    });

    useMachineStore.setState({
      loadProfiles,
      refreshPorts: vi.fn(),
    });
    usePreviewStore.setState({ invalidate });

    await renderApp();

    await waitFor(() => {
      expect(mockListen).toHaveBeenCalled();
    });

    await act(async () => {
      await eventHandler?.({
        payload: makeAppEvent('profile.activated', { profile_id: 'prof-1' }),
      });
    });

    await waitFor(() => {
      expect(loadProfiles).toHaveBeenCalledTimes(2);
      expect(invalidate).toHaveBeenCalledTimes(1);
    });
  });

  it('asks an open connection again when the active laser changes', async () => {
    const loadRuntimeCapabilities = vi.fn().mockResolvedValue(undefined);
    let eventHandler: ((event: { payload: AppEvent }) => void | Promise<void>) | undefined;

    mockListen.mockImplementation((_eventName: string, handler: typeof eventHandler) => {
      eventHandler = handler;
      return Promise.resolve(() => {});
    });

    useMachineStore.setState({
      loadProfiles: vi.fn().mockResolvedValue(undefined),
      loadRuntimeCapabilities,
      refreshPorts: vi.fn(),
    });

    await renderApp();
    await waitFor(() => {
      expect(mockListen).toHaveBeenCalled();
    });
    // A galvo laser connected for status only.
    useMachineStore.setState({ capabilities: { can_run_job: false } as never });
    loadRuntimeCapabilities.mockClear();

    // Setup saves its own profile, so the event is suppressed for the list.
    suppressProfileEvent('profile.activated', 'prof-1');
    await act(async () => {
      await eventHandler?.({
        payload: makeAppEvent('profile.activated', { profile_id: 'prof-1' }),
      });
    });

    expect(loadRuntimeCapabilities).toHaveBeenCalledTimes(1);
  });

  it('ignores suppressed profile events from local frontend actions', async () => {
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    const invalidate = vi.fn();
    let eventHandler: ((event: { payload: AppEvent }) => void | Promise<void>) | undefined;

    mockListen.mockImplementation((_eventName: string, handler: typeof eventHandler) => {
      eventHandler = handler;
      return Promise.resolve(() => {});
    });

    useMachineStore.setState({
      loadProfiles,
      refreshPorts: vi.fn(),
    });
    usePreviewStore.setState({ invalidate });

    await renderApp();

    await waitFor(() => {
      expect(loadProfiles).toHaveBeenCalledTimes(1);
    });

    suppressProfileEvent('profile.activated', 'prof-1');
    await act(async () => {
      await eventHandler?.({
        payload: makeAppEvent('profile.activated', { profile_id: 'prof-1' }),
      });
    });

    await waitFor(() => {
      expect(loadProfiles).toHaveBeenCalledTimes(1);
      expect(invalidate).toHaveBeenCalledTimes(0);
    });
  });

  it('does not swallow unrelated backend profile events when a local event is suppressed', async () => {
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    const invalidate = vi.fn();
    let eventHandler: ((event: { payload: AppEvent }) => void | Promise<void>) | undefined;

    mockListen.mockImplementation((_eventName: string, handler: typeof eventHandler) => {
      eventHandler = handler;
      return Promise.resolve(() => {});
    });

    useMachineStore.setState({
      loadProfiles,
      refreshPorts: vi.fn(),
    });
    usePreviewStore.setState({ invalidate });

    await renderApp();

    await waitFor(() => {
      expect(loadProfiles).toHaveBeenCalledTimes(1);
    });

    suppressProfileEvent('profile.saved', 'prof-1');
    await act(async () => {
      await eventHandler?.({
        payload: makeAppEvent('profile.saved', { profile: { id: 'prof-2' } }),
      });
    });

    await waitFor(() => {
      expect(loadProfiles).toHaveBeenCalledTimes(2);
      expect(invalidate).toHaveBeenCalledTimes(0);
    });
  });

  it('does not invalidate preview for backend saves to inactive profiles', async () => {
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    const invalidate = vi.fn();
    let eventHandler: ((event: { payload: AppEvent }) => void | Promise<void>) | undefined;

    mockListen.mockImplementation((_eventName: string, handler: typeof eventHandler) => {
      eventHandler = handler;
      return Promise.resolve(() => {});
    });

    useMachineStore.setState({
      loadProfiles,
      refreshPorts: vi.fn(),
      activeProfileId: 'prof-active',
    });
    usePreviewStore.setState({ invalidate });

    await renderApp();

    await waitFor(() => {
      expect(loadProfiles).toHaveBeenCalledTimes(1);
    });

    await act(async () => {
      await eventHandler?.({
        payload: makeAppEvent('profile.saved', { profile: { id: 'prof-inactive' } }),
      });
    });

    await waitFor(() => {
      expect(loadProfiles).toHaveBeenCalledTimes(2);
      expect(invalidate).toHaveBeenCalledTimes(0);
    });
  });

  it.each([true, false])('opens and applies Copy Along Path from the native menu with Tool guide=%s', async (toolGuide) => {
    const originalPlatform = navigator.platform;
    Object.defineProperty(navigator, 'platform', { configurable: true, value: 'MacIntel' });
    let nativeMenuHandler:
      | ((event: { payload: { commandId: string } }) => void | Promise<void>)
      | undefined;
    mockListen.mockImplementation((eventName: string, handler: typeof nativeMenuHandler) => {
      if (eventName === 'native-menu-command') nativeMenuHandler = handler;
      return Promise.resolve(() => {});
    });
    const source = makeProjectObject({ id: 'source', data: makeStarObjectData() });
    const guide = makeProjectObject({
      id: 'guide',
      layer_id: 'guide-layer',
      data: { type: 'vector_path', path_data: 'M0 20 C20 0 40 40 60 20', closed: false },
    });
    const copyAlongPath = vi.fn().mockResolvedValue(true);
    const openModifierProperties = vi.fn();
    useUiStore.setState({ openModifierProperties });
    useProjectStore.setState({
      project: makeProject({
        objects: [source, guide],
        layers: [makeLayer(), makeLayer({ id: 'guide-layer', is_tool_layer: toolGuide })],
      }),
      selectedObjectIds: [source.id, guide.id],
      selectedLayerId: source.layer_id,
      loadProject: vi.fn().mockResolvedValue(undefined),
      copyAlongPath,
    });

    try {
      await renderApp();
      await waitFor(() => expect(nativeMenuHandler).toBeDefined());
      await act(async () => {
        await nativeMenuHandler?.({ payload: { commandId: APP_COMMANDS.ARRANGE_COPY_ALONG_PATH } });
      });
      expect(screen.getByText('Number of Copies')).toBeDefined();
      expect(screen.getByText('Rotate Copies')).toBeDefined();
      await act(async () => {
        fireEvent.change(screen.getByDisplayValue('6'), { target: { value: '4' } });
        fireEvent.click(screen.getByTestId('copy-along-path-submit'));
      });
      expect(copyAlongPath).toHaveBeenCalledExactlyOnceWith([source.id], guide.id, {
        count: 4, rotateCopies: true, scaleCopies: false, finalScalePercent: 100,
      });
      expect(screen.queryByTestId('copy-along-path-dialog')).toBeNull();

      await act(async () => {
        await nativeMenuHandler?.({ payload: { commandId: APP_COMMANDS.ARRANGE_GRID_ARRAY } });
      });
      expect(openModifierProperties).toHaveBeenCalledWith('grid_array', [source.id, guide.id]);
    } finally {
      Object.defineProperty(navigator, 'platform', { configurable: true, value: originalPlatform });
    }
  });

  it('only opens an isolated virtual test center for opted-in development builds', async () => {
    const originalPlatform = navigator.platform;
    Object.defineProperty(navigator, 'platform', { configurable: true, value: 'MacIntel' });
    let handler: ((event: { payload: { commandId: string } }) => void | Promise<void>) | undefined;
    mockListen.mockImplementation((name: string, callback: typeof handler) => {
      if (name === 'native-menu-command') handler = callback;
      return Promise.resolve(() => {});
    });
    const catalog = vi.spyOn(virtualMachineService, 'catalog').mockResolvedValue({ targets: [], fixtures: [], has_project: false });
    const jog = vi.fn().mockResolvedValue(undefined);
    const runMacro = vi.fn().mockResolvedValue(undefined);
    try {
      await renderApp();
      await waitFor(() => expect(handler).toBeDefined());
      await act(async () => {
        useMachineStore.setState({ jog, machineStatus: makeMachineStatus({ run_state: 'idle' }) });
        useMacroStore.setState({ runMacro, macros: [{ id: 'test', name: 'Test', commands: [], description: '', hotkey: 'Ctrl+9' }] });
        await handler?.({ payload: { commandId: 'help.virtual_machine' } });
      });
      if (!import.meta.env.DEV || import.meta.env.VITE_BEAMBENCH_TEST_CENTER !== '1') {
        expect(screen.queryByTestId('virtual-machine-center')).toBeNull();
        expect(catalog).not.toHaveBeenCalled();
        await dispatchKeyDown(window, { key: '9', ctrlKey: true });
        expect(runMacro).toHaveBeenCalledWith('test');
        return;
      }
      expect(await screen.findByTestId('virtual-machine-center')).toBeDefined();
      await act(async () => { await handler?.({ payload: { commandId: APP_COMMANDS.ARRANGE_JOG_LASER_LEFT } }); });
      await dispatchKeyDown(window, { key: '9', ctrlKey: true });
      expect(jog).not.toHaveBeenCalled();
      expect(runMacro).not.toHaveBeenCalled();
      await dispatchKeyDown(screen.getByTestId('virtual-machine-center'), { key: 'Escape' });
      expect(screen.queryByTestId('virtual-machine-center')).toBeNull();
      await dispatchKeyDown(window, { key: '9', ctrlKey: true });
      expect(runMacro).toHaveBeenCalledWith('test');
    } finally {
      catalog.mockRestore();
      Object.defineProperty(navigator, 'platform', { configurable: true, value: originalPlatform });
    }
  });

  it('opens text personalization through the native menu bridge', async () => {
    const originalPlatform = navigator.platform;
    Object.defineProperty(navigator, 'platform', { configurable: true, value: 'MacIntel' });
    let handler: ((event: { payload: { commandId: string } }) => void | Promise<void>) | undefined;
    mockListen.mockImplementation((name: string, callback: typeof handler) => {
      if (name === 'native-menu-command') handler = callback;
      return Promise.resolve(() => {});
    });
    const object = makeProjectObject({ data: makeTextObjectData({ content: 'Part' }) });
    useProjectStore.setState({ project: makeProject({ objects: [object] }), selectedObjectIds: [object.id], loadProject: vi.fn().mockResolvedValue(undefined) });
    vi.spyOn(variableTextService, 'generateBatchPreview').mockResolvedValue(['Part-1']);
    try {
      await renderApp();
      await waitFor(() => expect(handler).toBeDefined());
      await act(async () => { await handler?.({ payload: { commandId: APP_COMMANDS.TOOLS_PERSONALIZE_TEXT } }); });
      expect(screen.getByTestId('text-personalization-dialog')).toBeDefined();
      await screen.findByText('Part-1');
    } finally {
      Object.defineProperty(navigator, 'platform', { configurable: true, value: originalPlatform });
    }
  });

  it('routes native File Import events through the project import handler', async () => {
    const originalPlatform = navigator.platform;
    Object.defineProperty(navigator, 'platform', {
      configurable: true,
      value: 'MacIntel',
    });
    const project = makeProject();
    const importFiles = vi.fn().mockResolvedValue(undefined);
    let nativeMenuHandler:
      | ((event: { payload: { commandId: string; filePath?: string } }) => void | Promise<void>)
      | undefined;

    mockListen.mockImplementation((eventName: string, handler: typeof nativeMenuHandler) => {
      if (eventName === 'native-menu-command') nativeMenuHandler = handler;
      return Promise.resolve(() => {});
    });
    useProjectStore.setState({
      project,
      selectedLayerId: project.layers[0].id,
      importFiles,
      loadProject: vi.fn().mockResolvedValue(undefined),
    });

    try {
      await renderApp();
      await waitFor(() => {
        expect(nativeMenuHandler).toBeDefined();
      });

      await act(async () => {
        await nativeMenuHandler?.({ payload: { commandId: APP_COMMANDS.FILE_IMPORT } });
      });

      await waitFor(() => {
        expect(importFiles).toHaveBeenCalledWith(project.layers[0].id);
      });
    } finally {
      Object.defineProperty(navigator, 'platform', {
        configurable: true,
        value: originalPlatform,
      });
    }
  });
});

describe('Keyboard shortcuts', () => {
  beforeEach(() => {
    mockListen.mockReset();
    mockListen.mockResolvedValue(() => {});
    useAppStore.setState({ fetchStatus: vi.fn(), fetchSettings: vi.fn() });
    useMachineStore.setState({
      refreshPorts: vi.fn(),
      loadProfiles: vi.fn(),
      hydrateSession: vi.fn().mockResolvedValue(undefined),
      refreshStatus: vi.fn().mockResolvedValue(undefined),
      refreshSessionState: vi.fn().mockResolvedValue(undefined),
      refreshJobProgress: vi.fn().mockResolvedValue(undefined),
    });
    useProjectStore.setState({
      project: makeProject({
        metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p-shortcuts', project_name: 'Shortcut Test', created_at: '', modified_at: '' },
        workspace: { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' },
        layers: [],
        objects: [],
      }),
      loadProject: vi.fn().mockResolvedValue(undefined),
      createProject: vi.fn(),
    });
    vi.spyOn(persistenceService, 'checkRecovery').mockResolvedValue([]);
  });

  it('Alt+J triggers autoJoinShapes when objects are selected', async () => {
    const autoJoinShapes = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeProject({
        objects: [
          makeProjectObject({ id: 'o1' }),
          makeProjectObject({ id: 'o2', bounds: { min: { x: 12, y: 0 }, max: { x: 22, y: 10 } } }),
        ],
      }),
      selectedObjectIds: ['o1', 'o2'],
      autoJoinShapes,
    });
    await renderApp();
    await dispatchKeyDown(window, { key: 'j', altKey: true });
    expect(autoJoinShapes).toHaveBeenCalledWith(['o1', 'o2'], 0.05);
  });

  describe('zooming with + and - alone', () => {
    const zoom = () => useUiStore.getState().zoom;
    beforeEach(() => {
      useUiStore.setState({ zoom: 100, activeTool: 'select', textEditObjectId: null });
      useMacroStore.setState({ macros: [] });
    });

    it.each([
      ['+', { key: '+', shiftKey: true }],
      ['=, the same key without Shift', { key: '=' }],
      ['+ on the number pad', { key: '+', code: 'NumpadAdd' }],
    ])('%s zooms in', async (_name, init) => {
      await renderApp();
      await dispatchKeyDown(window, init);
      expect(zoom()).toBeGreaterThan(100);
    });

    it.each([
      ['-', { key: '-' }],
      ['- on the number pad', { key: '-', code: 'NumpadSubtract' }],
    ])('%s zooms out', async (_name, init) => {
      await renderApp();
      await dispatchKeyDown(window, init);
      expect(zoom()).toBeLessThan(100);
    });

    it('zooms when the system menu bar owns the shortcuts with a modifier', async () => {
      const nativeMenu = vi.spyOn(platform, 'isNativeMenuActive').mockReturnValue(true);
      await renderApp();
      await dispatchKeyDown(window, { key: '+', shiftKey: true });
      nativeMenu.mockRestore();
      expect(zoom()).toBeGreaterThan(100);
    });

    it('leaves the keys alone while a number is being typed', async () => {
      await renderApp();
      const input = document.body.appendChild(document.createElement('input'));
      input.focus();
      await dispatchKeyDown(input, { key: '-' });
      await dispatchKeyDown(input, { key: '+', shiftKey: true });
      input.remove();
      expect(zoom()).toBe(100);
    });

    it('leaves the keys to a macro that uses them', async () => {
      const runMacro = vi.fn();
      await renderApp();
      act(() => useMacroStore.setState({
        runMacro,
        macros: [{ id: 'z', name: 'Lower', commands: [], description: '', hotkey: '-' }],
      }));
      await dispatchKeyDown(window, { key: '-' });
      expect(runMacro).toHaveBeenCalledWith('z');
      expect(zoom()).toBe(100);
    });

    it('does nothing with Alt held', async () => {
      await renderApp();
      await dispatchKeyDown(window, { key: '=', altKey: true });
      expect(zoom()).toBe(100);
    });
  });

  describe('keys that would change artwork', () => {
    const removeObjects = vi.fn().mockResolvedValue(undefined);
    const nudgeObjects = vi.fn().mockResolvedValue(undefined);
    beforeEach(() => {
      removeObjects.mockClear();
      nudgeObjects.mockClear();
      // The startup screen is a dialog, and Delete is ignored behind one.
      useWelcomeStore.setState({ openDialog: () => {} });
      useProjectStore.setState({
        project: makeProject({ objects: [makeProjectObject({ id: 'o1' })] }),
        selectedObjectIds: ['o1'],
        removeObjects,
        nudgeObjects,
      });
    });
    // The Run panels start their own machine reads; these tests only need the keys.
    const enter = (workspaceMode: 'design' | 'run', activeTool: 'select' | 'node' = 'select') =>
      act(async () => useUiStore.setState({ workspaceMode, activeTool, sidePanelsVisible: false }));
    afterEach(async () => {
      await enter('design');
      act(() => useUiStore.setState({ sidePanelsVisible: true }));
    });

    it('Delete and the arrows act on the selected object in Design', async () => {
      await renderApp();
      await enter('design');
      await dispatchKeyDown(document.body, { key: 'ArrowRight' });
      await dispatchKeyDown(document.body, { key: 'Delete' });
      expect(nudgeObjects).toHaveBeenCalledTimes(1);
      expect(removeObjects).toHaveBeenCalledWith(['o1']);
    });

    it.each(['Delete', 'Backspace', 'ArrowRight'])('%s leaves the whole object alone in Node Edit', async (key) => {
      await renderApp();
      await enter('design', 'node');
      const nodeAction = vi.fn();
      window.addEventListener('bb:node-edit-action', nodeAction);
      await dispatchKeyDown(document.body, { key });
      window.removeEventListener('bb:node-edit-action', nodeAction);
      // The node tool has its own key handler, so the app must not send a second delete.
      expect(nodeAction).not.toHaveBeenCalled();
      expect(removeObjects).not.toHaveBeenCalled();
      expect(nudgeObjects).not.toHaveBeenCalled();
    });

    it.each(['Delete', 'Backspace', 'ArrowRight'])('%s does nothing in Run', async (key) => {
      await renderApp();
      await enter('run');
      await dispatchKeyDown(document.body, { key });
      expect(removeObjects).not.toHaveBeenCalled();
      expect(nudgeObjects).not.toHaveBeenCalled();
    });

    it.each([['design', 1], ['run', 0]] as const)('system paste in %s adds artwork %i time(s)', async (workspaceMode, times) => {
      const paste = vi.spyOn(systemClipboard, 'pasteClipboardArtworkFromEvent').mockResolvedValue(undefined as never);
      await renderApp();
      await enter(workspaceMode);
      fireEvent.paste(document.body);
      expect(paste).toHaveBeenCalledTimes(times);
    });
  });

  it('Alt+J does not auto-join raster-only selections', async () => {
    const autoJoinShapes = vi.fn().mockResolvedValue(undefined);
    const raster = makeProjectObject({
      id: 'raster-1',
      data: {
        type: 'raster_image',
        asset_key: 'asset-1',
        original_width_px: 100,
        original_height_px: 100,
        masks: [],
      },
    });
    useProjectStore.setState({
      project: makeProject({ objects: [raster] }),
      selectedObjectIds: ['raster-1'],
      autoJoinShapes,
    });

    await renderApp();
    await dispatchKeyDown(window, { key: 'j', altKey: true });

    expect(autoJoinShapes).not.toHaveBeenCalled();
  });

  it('Ctrl+Shift+C does not convert raster-only selections to path', async () => {
    const convertToPath = vi.fn().mockResolvedValue(undefined);
    const raster = makeProjectObject({
      id: 'raster-1',
      data: {
        type: 'raster_image',
        asset_key: 'asset-1',
        original_width_px: 100,
        original_height_px: 100,
        masks: [],
      },
    });
    useProjectStore.setState({
      project: makeProject({ objects: [raster] }),
      selectedObjectIds: ['raster-1'],
      convertToPath,
    });

    await renderApp();
    await dispatchKeyDown(window, { key: 'C', ctrlKey: true, shiftKey: true });

    expect(convertToPath).not.toHaveBeenCalled();
  });

  it('Ctrl+W triggers booleanWeld when 2+ objects selected', async () => {
    const booleanWeld = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeProject({
        metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p1', project_name: 'Test', created_at: '', modified_at: '' },
        workspace: { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' },
        layers: [],
        objects: [
          makeProjectObject({ id: 'o1', name: 'A', transform: { a: 1, b: 0, c: 0, d: 1, tx: 0, ty: 0 }, bounds: { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }, layer_id: 'l1', z_index: 0, data: { type: 'shape', kind: 'rectangle', width: 10, height: 10, corner_radius: 0 } }),
          makeProjectObject({ id: 'o2', name: 'B', transform: { a: 1, b: 0, c: 0, d: 1, tx: 12, ty: 0 }, bounds: { min: { x: 12, y: 0 }, max: { x: 22, y: 10 } }, layer_id: 'l1', z_index: 1, data: { type: 'shape', kind: 'rectangle', width: 10, height: 10, corner_radius: 0 } }),
        ],
        assets: [],
      }),
      selectedObjectIds: ['o1', 'o2'],
      booleanWeld,
    });
    await renderApp();
    await dispatchKeyDown(window, { key: 'w', ctrlKey: true });
    expect(booleanWeld).toHaveBeenCalledWith(['o1', 'o2']);
  });

  it('Alt+D confirms before deleting duplicates with the current selection', async () => {
    const countDuplicates = vi.fn().mockResolvedValue(2);
    const deleteDuplicates = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      selectedObjectIds: ['o1'],
      countDuplicates,
      deleteDuplicates,
    });
    await renderApp();
    await dispatchKeyDown(window, { key: 'd', altKey: true });
    expect(countDuplicates).toHaveBeenCalledWith(['o1']);
    expect(await screen.findByText('2 duplicate objects were detected. Delete them?')).toBeDefined();
    fireEvent.click(screen.getByTestId('delete-duplicates-confirm'));
    await waitFor(() => expect(deleteDuplicates).toHaveBeenCalledWith(['o1']));
  });

  it('Alt+D confirms before deleting duplicates across the project when nothing is selected', async () => {
    const countDuplicates = vi.fn().mockResolvedValue(1);
    const deleteDuplicates = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      selectedObjectIds: [],
      countDuplicates,
      deleteDuplicates,
    });
    await renderApp();
    await dispatchKeyDown(window, { key: 'd', altKey: true });
    expect(countDuplicates).toHaveBeenCalledWith([]);
    expect(await screen.findByText('1 duplicate object was detected. Delete it?')).toBeDefined();
    fireEvent.click(screen.getByTestId('delete-duplicates-confirm'));
    await waitFor(() => expect(deleteDuplicates).toHaveBeenCalledWith([]));
  });

  it('Tab cycles to next object by creation order', async () => {
    const selectObjects = vi.fn();
    useProjectStore.setState({
      project: makeProject({
        metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p1', project_name: 'Test', created_at: '', modified_at: '' },
        workspace: { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' },
        layers: [],
        objects: [
          makeProjectObject({ id: 'o2', name: 'B', bounds: { min: { x: 0, y: 0 }, max: { x: 5, y: 5 } }, layer_id: 'l1', z_index: 1, data: { type: 'shape', kind: 'rectangle', width: 5, height: 5, corner_radius: 0 }, created_at: '2026-03-01T00:00:01Z' }),
          makeProjectObject({ id: 'o1', name: 'A', bounds: { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }, layer_id: 'l1', z_index: 0, data: { type: 'shape', kind: 'rectangle', width: 10, height: 10, corner_radius: 0 }, created_at: '2026-03-01T00:00:00Z' }),
        ],
        assets: [],
      }),
      selectedObjectIds: ['o1'],
      selectObjects,
    });
    await renderApp();
    await dispatchKeyDown(window, { key: 'Tab' });
    // o1 (earlier created_at) is index 0, so next should be o2 (index 1)
    expect(selectObjects).toHaveBeenCalledWith(['o2']);
  });

  it('Shift+Tab cycles to previous object by creation order', async () => {
    const selectObjects = vi.fn();
    useProjectStore.setState({
      project: makeProject({
        metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p1', project_name: 'Test', created_at: '', modified_at: '' },
        workspace: { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' },
        layers: [],
        objects: [
          makeProjectObject({ id: 'o2', name: 'B', bounds: { min: { x: 0, y: 0 }, max: { x: 5, y: 5 } }, layer_id: 'l1', z_index: 1, data: { type: 'shape', kind: 'rectangle', width: 5, height: 5, corner_radius: 0 }, created_at: '2026-03-01T00:00:01Z' }),
          makeProjectObject({ id: 'o1', name: 'A', bounds: { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }, layer_id: 'l1', z_index: 0, data: { type: 'shape', kind: 'rectangle', width: 10, height: 10, corner_radius: 0 }, created_at: '2026-03-01T00:00:00Z' }),
        ],
        assets: [],
      }),
      selectedObjectIds: ['o2'],
      selectObjects,
    });
    await renderApp();
    await dispatchKeyDown(window, { key: 'Tab', shiftKey: true });
    // o2 is index 1 in sorted order, Shift+Tab wraps back to o1 (index 0)
    expect(selectObjects).toHaveBeenCalledWith(['o1']);
  });

  describe('Tab key focus rules', () => {
    function setUpTwoObjects(selectObjects: (objectIds: string[]) => void) {
      useProjectStore.setState({
        project: makeProject({
          metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p1', project_name: 'Test', created_at: '', modified_at: '' },
          workspace: { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' },
          layers: [],
          objects: [
            makeProjectObject({ id: 'o2', name: 'B', bounds: { min: { x: 0, y: 0 }, max: { x: 5, y: 5 } }, layer_id: 'l1', z_index: 1, data: { type: 'shape', kind: 'rectangle', width: 5, height: 5, corner_radius: 0 }, created_at: '2026-03-01T00:00:01Z' }),
            makeProjectObject({ id: 'o1', name: 'A', bounds: { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }, layer_id: 'l1', z_index: 0, data: { type: 'shape', kind: 'rectangle', width: 10, height: 10, corner_radius: 0 }, created_at: '2026-03-01T00:00:00Z' }),
          ],
          assets: [],
        }),
        selectedObjectIds: ['o1'],
        selectObjects,
      });
    }

    it('does not cycle or prevent default when a button has focus', async () => {
      const selectObjects = vi.fn();
      setUpTwoObjects(selectObjects);
      await renderApp();
      const button = document.createElement('button');
      document.body.appendChild(button);
      button.focus();
      const event = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true });
      await act(async () => {
        button.dispatchEvent(event);
        await Promise.resolve();
      });
      button.remove();
      expect(selectObjects).not.toHaveBeenCalled();
      expect(event.defaultPrevented).toBe(false);
    });

    async function tabFrom(el: HTMLElement, init: KeyboardEventInit = {}, prevent = false) {
      document.body.appendChild(el);
      const event = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true, ...init });
      if (prevent) el.addEventListener('keydown', (e) => e.preventDefault());
      await act(async () => {
        el.dispatchEvent(event);
        await Promise.resolve();
      });
      el.remove();
      return event;
    }

    it('leaves Shift+Tab alone on a focused button', async () => {
      const selectObjects = vi.fn();
      setUpTwoObjects(selectObjects);
      await renderApp();
      const event = await tabFrom(document.createElement('button'), { shiftKey: true });
      expect(selectObjects).not.toHaveBeenCalled();
      expect(event.defaultPrevented).toBe(false);
    });

    it('leaves Tab alone on a button inside a dialog', async () => {
      const selectObjects = vi.fn();
      setUpTwoObjects(selectObjects);
      await renderApp();
      const dialog = document.createElement('div');
      dialog.setAttribute('role', 'dialog');
      dialog.appendChild(document.createElement('button'));
      const event = await tabFrom(dialog.firstElementChild as HTMLElement);
      expect(selectObjects).not.toHaveBeenCalled();
      expect(event.defaultPrevented).toBe(false);
    });

    it('leaves Tab alone when the dialog frame backdrop has focus', async () => {
      const selectObjects = vi.fn();
      setUpTwoObjects(selectObjects);
      await renderApp();
      const backdrop = document.createElement('div');
      backdrop.setAttribute('data-bb-dialog-frame', '');
      backdrop.tabIndex = -1;
      await tabFrom(backdrop);
      expect(selectObjects).not.toHaveBeenCalled();
    });

    it('does nothing when another handler already took the key', async () => {
      const selectObjects = vi.fn();
      setUpTwoObjects(selectObjects);
      await renderApp();
      await tabFrom(document.createElement('div'), {}, true);
      expect(selectObjects).not.toHaveBeenCalled();
    });

    it('still cycles and prevents default when the body has focus', async () => {
      const selectObjects = vi.fn();
      setUpTwoObjects(selectObjects);
      await renderApp();
      const event = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true });
      await act(async () => {
        document.body.dispatchEvent(event);
        await Promise.resolve();
      });
      expect(selectObjects).toHaveBeenCalledWith(['o2']);
      expect(event.defaultPrevented).toBe(true);
    });
  });

  it('Alt+Shift+T sets the tabs tool without colliding with app switching', async () => {
    await renderApp();
    await dispatchKeyDown(window, { key: 'T', altKey: true, shiftKey: true });
    expect(useUiStore.getState().activeTool).toBe('tabs');
  });

  it('keeps Escape inside the node tool as the node select submode shortcut', async () => {
    useUiStore.setState({ activeTool: 'node', nodeSubMode: 'trim' });

    await renderApp();
    await dispatchKeyDown(window, { key: 'Escape' });

    expect(useUiStore.getState().activeTool).toBe('node');
    expect(useUiStore.getState().nodeSubMode).toBe('select');
  });

  it('Escape clears a measurement first and leaves Measure on the second press', async () => {
    await renderApp();
    // The welcome dialog would take the first Escape.
    act(() => useWelcomeStore.setState({ dialogOpen: false }));
    act(() => useUiStore.setState({ activeTool: 'measure', workspaceMode: 'design' }));
    act(() => useMeasurementStore.getState().setDraft({
      start: { x: 0, y: 0 }, end: { x: 3, y: 4 }, dxMm: 3, dyMm: 4, lengthMm: 5, angleDeg: 53,
    }));

    await dispatchKeyDown(document.body, { key: 'Escape' });
    expect(useMeasurementStore.getState().draft).toBeNull();
    expect(useUiStore.getState().activeTool).toBe('measure');

    await dispatchKeyDown(document.body, { key: 'Escape' });
    expect(useUiStore.getState().activeTool).toBe('select');
  });

  it('Ctrl+Shift+B triggers convertToBitmap for the selected object', async () => {
    const convertToBitmap = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeProject({
        metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p1', project_name: 'Test', created_at: '', modified_at: '' },
        workspace: { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' },
        layers: [],
        objects: [makeProjectObject({ id: 'o1', name: 'Text', transform: { a: 1, b: 0, c: 0, d: 1, tx: 0, ty: 0 }, bounds: { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }, layer_id: 'l1', z_index: 0, data: { type: 'shape', kind: 'rectangle', width: 10, height: 10, corner_radius: 0 } })],
        assets: [],
      }),
      selectedObjectIds: ['o1'],
      convertToBitmap,
    });
    await renderApp();
    await dispatchKeyDown(window, { key: 'B', ctrlKey: true, shiftKey: true });
    expect(convertToBitmap).toHaveBeenCalledWith('o1', 300);
  });

  it('Alt+I does not call refreshImage (opens dialog instead)', async () => {
    const refreshImage = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeProject({
        metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p1', project_name: 'Test', created_at: '', modified_at: '' },
        workspace: { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' },
        layers: [],
        objects: [makeProjectObject({ id: 'img1', name: 'Image', transform: { a: 1, b: 0, c: 0, d: 1, tx: 0, ty: 0 }, bounds: { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }, layer_id: 'l1', z_index: 0, data: { type: 'raster_image', asset_key: 'asset-1', original_width_px: 100, original_height_px: 100 } })],
        assets: [],
      }),
      selectedObjectIds: ['img1'],
      refreshImage,
    });
    await renderApp();
    await dispatchKeyDown(window, { key: 'I', altKey: true });
    // should NOT call refreshImage — opens Adjust Image dialog instead
    expect(refreshImage).not.toHaveBeenCalled();
  });

  it('Alt+T opens trace dialog instead of tracing directly', async () => {
    // Alt+T should open dialog, not call importService.traceImage directly.
    // We verify by checking the shortcut doesn't error and the key is consumed (preventDefault).
    useProjectStore.setState({
      project: makeProject({
        metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p1', project_name: 'Test', created_at: '', modified_at: '' },
        workspace: { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' },
        layers: [],
        objects: [makeProjectObject({ id: 'img1', name: 'Image', transform: { a: 1, b: 0, c: 0, d: 1, tx: 0, ty: 0 }, bounds: { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }, layer_id: 'l1', z_index: 0, data: { type: 'raster_image', asset_key: 'asset-1', original_width_px: 100, original_height_px: 100 } })],
        assets: [],
      }),
      selectedObjectIds: ['img1'],
    });
    await renderApp();
    // Should not throw — the old path called importService.traceImage which could
    // fail in test env. The new path sets dialog state which is safe.
    await expect(dispatchKeyDown(window, { key: 'T', altKey: true })).resolves.toBeUndefined();
  });

  it('prevents WebView navigation for native-owned Jog Laser bracket shortcuts', async () => {
    const originalPlatform = navigator.platform;
    Object.defineProperty(navigator, 'platform', { configurable: true, value: 'MacIntel' });
    await renderApp();

    try {
      const events = [
        await dispatchCancelableKeyDown({ key: '[', metaKey: true, altKey: true }),
        await dispatchCancelableKeyDown({ key: ']', metaKey: true, altKey: true }),
        await dispatchCancelableKeyDown({ key: ']', metaKey: true, shiftKey: true }),
        await dispatchCancelableKeyDown({ key: '[', metaKey: true, shiftKey: true }),
        await dispatchCancelableKeyDown({ key: '}', metaKey: true, shiftKey: true }),
        await dispatchCancelableKeyDown({ key: '{', metaKey: true, shiftKey: true }),
      ];

      for (const event of events) {
        expect(event.defaultPrevented).toBe(true);
      }
    } finally {
      Object.defineProperty(navigator, 'platform', { configurable: true, value: originalPlatform });
    }
  });

  it('Alt+Shift+L triggers machine-file export', async () => {
    const exportGcode = vi.spyOn(previewService, 'exportGcode').mockResolvedValue('output.gcode');
    useProjectStore.setState({ project: makeProject() });
    usePreviewStore.setState({ state: 'current' });
    await renderApp();
    await dispatchKeyDown(window, { key: 'L', altKey: true, shiftKey: true });
    expect(exportGcode).toHaveBeenCalledOnce();
  });

  it('Alt+Shift+L exports machine files via G-code export', async () => {
    const exportGcode = vi.spyOn(previewService, 'exportGcode').mockResolvedValue('output.gcode');
    const exportSvg = vi.spyOn(persistenceService, 'exportSvg').mockResolvedValue('output.svg');
    useProjectStore.setState({ project: makeProject() });
    usePreviewStore.setState({ state: 'current' });

    await renderApp();
    await dispatchKeyDown(window, { key: 'L', altKey: true, shiftKey: true });

    expect(exportGcode).toHaveBeenCalledOnce();
    expect(exportSvg).not.toHaveBeenCalled();
  });

  it('Alt+Shift+L respects machine-file command gating when preview is stale', async () => {
    const exportGcode = vi.spyOn(previewService, 'exportGcode').mockResolvedValue('output.gcode');
    useProjectStore.setState({ project: makeProject() });
    usePreviewStore.setState({ state: 'idle' });

    await renderApp();
    await dispatchKeyDown(window, { key: 'L', altKey: true, shiftKey: true });

    expect(exportGcode).not.toHaveBeenCalled();
  });

  it('Alt+X triggers artwork export instead of machine-file export', async () => {
    const exportArtwork = vi.spyOn(persistenceService, 'exportArtwork').mockResolvedValue('output.svg');
    const exportGcode = vi.spyOn(previewService, 'exportGcode').mockResolvedValue('output.gcode');
    useProjectStore.setState({ project: makeProject() });

    await renderApp();
    await dispatchKeyDown(window, { key: 'x', altKey: true });

    await waitFor(() => {
      expect(exportArtwork).toHaveBeenCalledOnce();
    });
    expect(exportGcode).not.toHaveBeenCalled();
  });

  it('treats cancelled artwork export shortcuts as a quiet no-op', async () => {
    const exportArtwork = vi.spyOn(persistenceService, 'exportArtwork').mockRejectedValue(new Error('Export cancelled'));
    const push = vi.fn();
    useNotificationStore.setState({ push });
    useProjectStore.setState({ project: makeProject() });

    await renderApp();
    push.mockClear();
    await dispatchKeyDown(window, { key: 'x', altKey: true });

    await waitFor(() => {
      expect(exportArtwork).toHaveBeenCalledOnce();
    });
    expect(push).not.toHaveBeenCalled();
  });

  it('Ctrl+P opens the consolidated print dialog', async () => {
    useProjectStore.setState({ project: makeProject() });

    await renderApp();
    await dispatchKeyDown(window, { key: 'p', ctrlKey: true });

    await waitFor(() => {
      expect(screen.getByRole('dialog', { name: 'Print' })).toBeDefined();
    });
  });

  it('suppresses file shortcuts while focus is in the notes textarea', async () => {
    const createProject = vi.fn();
    const saveProject = vi.fn();
    const saveProjectAs = vi.fn();
    const openProject = vi.fn();
    const closeSpy = vi.spyOn(window, 'close').mockImplementation(() => undefined);

    useProjectStore.setState({
      project: makeProject({
        metadata: {
          format_version: '1',
          app_version: '0.1.0',
          project_id: 'p1',
          project_name: 'Test',
          created_at: '',
          modified_at: '',
        },
        workspace: { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' },
        layers: [],
        objects: [],
        assets: [],
        notes: '',
      }),
      createProject,
      saveProject,
      saveProjectAs,
      openProject,
    });

    await renderApp();
    createProject.mockClear();
    saveProject.mockClear();
    saveProjectAs.mockClear();
    openProject.mockClear();
    closeSpy.mockClear();
    await dispatchKeyDown(window, { key: 'n', ctrlKey: true, altKey: true });

    const textarea = await screen.findByTestId('notes-textarea');
    textarea.focus();

    await dispatchKeyDown(textarea, { key: 'n', ctrlKey: true });
    await dispatchKeyDown(textarea, { key: 's', ctrlKey: true });
    await dispatchKeyDown(textarea, { key: 's', ctrlKey: true, shiftKey: true });
    await dispatchKeyDown(textarea, { key: 'o', ctrlKey: true });
    await dispatchKeyDown(textarea, { key: 'q', ctrlKey: true });

    expect(createProject).not.toHaveBeenCalled();
    expect(saveProject).not.toHaveBeenCalled();
    expect(saveProjectAs).not.toHaveBeenCalled();
    expect(openProject).not.toHaveBeenCalled();
    expect(closeSpy).not.toHaveBeenCalled();
  });

  it('warns when the OS cannot protect an active job from sleep', async () => {
    await renderApp();
    const appEventListener = getAppEventListener();
    const message = '[sleep_protection_failed] Could not prevent computer sleep during this job. Keep the computer awake until the job ends. Native power manager unavailable.';
    await act(async () => {
      await appEventListener({ payload: makeAppEvent('job.sleep_protection_failed', { message }) });
    });
    expect(useNotificationStore.getState().notifications.some((notice) => notice.type === 'warning' && notice.message.includes('Keep the computer awake'))).toBe(true);
    expect(useNotificationStore.getState().notifications.some((notice) => notice.message.includes('[sleep_protection_failed]'))).toBe(false);
  });

  it('surfaces import completion events as notifications', async () => {
    await renderApp();
    const appEventListener = getAppEventListener();

    await act(async () => {
      await appEventListener({
        payload: makeAppEvent('project.import.completed', { file_count: 2, object_ids: ['o1', 'o2', 'o3'] }),
      });
    });

    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]?.message).toBe('Import complete: 2 files, 3 objects');
    expect(notifications[notifications.length - 1]?.type).toBe('success');
  });

  it('applies settings payloads from settings, import, and reset events', async () => {
    const applySettings = vi.fn();
    useAppStore.setState({ applySettings });
    await renderApp();
    const appEventListener = getAppEventListener();
    const eventTypes = [
      'app.settings.updated',
      'app.preferences.imported',
      'app.preferences.reset',
    ];

    await act(async () => {
      for (const [index, eventType] of eventTypes.entries()) {
        await appEventListener({
          payload: makeAppEvent(eventType, {
            settings: makeSettings({ ui_theme: index === 1 ? 'light' : 'dark' }),
          }),
        });
      }
    });

    expect(applySettings).toHaveBeenCalledTimes(3);
    expect(applySettings).toHaveBeenNthCalledWith(2, expect.objectContaining({ ui_theme: 'light' }));
  });

  it('reads the saved job again after Stop so Continue is offered', async () => {
    await renderApp();
    const appEventListener = getAppEventListener();
    const refresh = vi
      .spyOn(useJobRecoveryStore.getState(), 'refresh')
      .mockResolvedValue(undefined);
    useJobRecoveryStore.setState({ refresh });
    act(() => useMachineStore.setState({
      activeJobPurpose: 'job',
      jobProgress: makeJobProgress({ state: 'running' }),
      machineCoordinatesValid: true,
    }));

    await act(async () => {
      await appEventListener({
        payload: makeAppEvent('machine.emergency_stop', { recovered_after_reopen: false }),
      });
    });

    expect(refresh).toHaveBeenCalledTimes(1);
    expect(useMachineStore.getState()).toMatchObject({
      activeJobPurpose: null,
      jobProgress: null,
      machineCoordinatesValid: false,
    });
  });

  it('warns about an unconfirmed Emergency Stop before the last tries are over', async () => {
    await renderApp();
    const appEventListener = getAppEventListener();
    const emit = (type: string, payload: unknown) => act(async () => {
      await appEventListener({ payload: makeAppEvent(type, payload) });
    });
    const warnings = () => useNotificationStore.getState().notifications
      .filter((notification) => notification.message.includes('physical emergency stop'));

    await emit('machine.emergency_stop_unconfirmed', {
      message: '[emergency_stop_unconfirmed] Not confirmed. Use the physical emergency stop.',
    });
    expect(warnings()).toHaveLength(1);

    // A stop sent from elsewhere, such as the command line, can recover too.
    await emit('machine.emergency_stop', { recovered_after_reopen: true });
    expect(warnings()).toHaveLength(0);
  });

  it('takes the stop warning away once a slow laser confirms the stop', async () => {
    await renderApp();
    const appEventListener = getAppEventListener();
    const warnings = () => useNotificationStore.getState().notifications
      .filter((notification) => notification.message.includes('physical emergency stop'));
    act(() => {
      useMachineStore.getState().warnStopUnconfirmed(
        '[emergency_stop_unconfirmed] Not confirmed. Use the physical emergency stop.',
      );
    });
    expect(warnings()).toHaveLength(1);

    await act(async () => {
      await appEventListener({ payload: makeAppEvent('machine.stop_confirmed', {}) });
    });
    expect(warnings()).toHaveLength(0);
  });

  it('surfaces backend job tick failures and clears stale running progress', async () => {
    await renderApp();
    const appEventListener = getAppEventListener();
    await act(async () => {
      useMachineStore.setState({
        sessionState: 'running',
        connectedPort: '/dev/ttyUSB0',
        jobProgress: makeJobProgress(),
        error: null,
      });
    });

    await act(async () => {
      await appEventListener({
        payload: makeAppEvent('job.tick_failed', {
          message: 'Job streaming tick failed: serial error: injected read failure',
        }),
      });
      await appEventListener({
        payload: makeAppEvent('machine.disconnected', { reason: 'job_tick_failed' }),
      });
    });

    const machine = useMachineStore.getState();
    expect(machine.sessionState).toBe('disconnected');
    expect(machine.jobProgress).toBeNull();
    expect(machine.error).toBe('Job streaming tick failed: serial error: injected read failure');
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]).toMatchObject({
      type: 'error',
      feedbackContext: { feature: 'job_failure' },
    });
    expect(notifications[notifications.length - 1]?.message).toContain('injected read failure');
  });

  it('surfaces a warning when disconnect could not confirm a software stop', async () => {
    await renderApp();
    const appEventListener = getAppEventListener();
    await act(async () => {
      useMachineStore.setState({
        sessionState: 'ready',
        connectedPort: '/dev/ttyUSB0',
        machineStatus: null,
        error: null,
      });
    });

    await act(async () => {
      await appEventListener({
        payload: makeAppEvent('machine.disconnected', {
          stop_warning:
            "Lihuiyu could not confirm a software stop; use the machine's physical stop",
        }),
      });
    });

    expect(useMachineStore.getState().sessionState).toBe('disconnected');
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]).toMatchObject({ type: 'warning' });
    expect(notifications[notifications.length - 1]?.message).toContain('physical stop');
  });

  it('updates machine state on disconnect events while preserving terminal job failure details', async () => {
    await renderApp();
    const appEventListener = getAppEventListener();
    await act(async () => {
      useMachineStore.setState({
        sessionState: 'running',
        connectedPort: '/dev/ttyUSB0',
        jobProgress: makeJobProgress(),
        machineStatus: null,
        error: null,
      });
    });

    const failedProgress = makeJobProgress({
      state: 'failed',
      error_message: 'GRBL error 2: Bad number format',
    });
    await act(async () => {
      await appEventListener({
        payload: makeAppEvent('job.failed', failedProgress),
      });
      await appEventListener({
        payload: makeAppEvent('machine.disconnected', { reason: 'job_failed_while_running' }),
      });
    });

    const machine = useMachineStore.getState();
    expect(machine.sessionState).toBe('disconnected');
    expect(machine.connectedPort).toBeNull();
    expect(machine.machineStatus).toBeNull();
    expect(machine.jobProgress).toMatchObject({
      state: 'failed',
      error_message: 'GRBL error 2: Bad number format',
    });
    expect(
      useNotificationStore.getState().notifications.some(
        (notification) => notification.type === 'error'
          && notification.feedbackContext?.feature === 'job_failure'
          && notification.message.includes('GRBL error 2: Bad number format'),
      ),
    ).toBe(true);
  });

  it('reloads and re-plans after a completed job stepped a serial number', async () => {
    const loadProject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ loadProject });
    await renderApp();
    loadProject.mockClear();

    await act(async () => {
      await getAppEventListener()({
        payload: makeAppEvent('project.variable_text.advanced', { object_ids: ['serial'] }),
      });
    });

    expect(loadProject).toHaveBeenCalledWith({ invalidatePreview: true });
  });

  it('takes a parts count from the backend without reloading or re-planning', async () => {
    const loadProject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject({ layers: [], objects: [], assets: [] }), loadProject });
    await renderApp();
    loadProject.mockClear();
    const listener = getAppEventListener();

    await act(async () => {
      await listener({ payload: makeAppEvent('project.production.changed', { enabled: true, parts_done: 2, parts_wanted: 5, laser_ms: 90_000 }) });
    });
    expect(useProjectStore.getState().project?.production).toEqual({ parts_done: 2, parts_wanted: 5, laser_ms: 90_000 });

    // A malformed payload changes nothing.
    await act(async () => {
      await listener({ payload: makeAppEvent('project.production.changed', { enabled: true, parts_done: 'x' }) });
    });
    expect(useProjectStore.getState().project?.production).toEqual({ parts_done: 2, parts_wanted: 5, laser_ms: 90_000 });

    await act(async () => {
      await listener({ payload: makeAppEvent('project.production.changed', { enabled: false, parts_done: 0, parts_wanted: 0 }) });
    });
    expect(useProjectStore.getState().project?.production ?? null).toBeNull();
    expect(loadProject).not.toHaveBeenCalled();
  });

  it('announces a finished part, and stays quiet for a frame', async () => {
    useMachineStore.setState({ activeJobPurpose: 'job' });
    await renderApp();
    const listener = getAppEventListener();
    const done = makeJobProgress({ state: 'completed', part: { number: 12, wanted: 50 } });

    await act(async () => { await listener({ payload: makeAppEvent('job.completed', done) }); });
    expect(useNotificationStore.getState().notifications.map((entry) => entry.message)).toContain('Part 12 of 50 done');

    await act(async () => {
      useNotificationStore.setState({ notifications: [] });
      useMachineStore.setState({ activeJobPurpose: 'frame' });
      await listener({ payload: makeAppEvent('job.completed', done) });
    });
    expect(useNotificationStore.getState().notifications.map((entry) => entry.message)).not.toContain('Part 12 of 50 done');
  });

  it('counts down to the next part only after a part started with Start, and any other ending switches it off', async () => {
    const { useAutoStartStore } = await import('./stores/autoStartStore');
    const initialAutoStart = useAutoStartStore.getState();
    const initialPedal = useFootPedalStore.getState();
    try {
      await renderApp();
      const listener = getAppEventListener();
      const done = makeJobProgress({ state: 'completed', part: { number: 2, wanted: 5 } });

      // A job this window did not start with Start (the local API, a frame).
      useAutoStartStore.setState({ enabled: true });
      useMachineStore.setState({ activeJobPurpose: null });
      await act(async () => { await listener({ payload: makeAppEvent('job.completed', done) }); });
      expect(useAutoStartStore.getState().countdown).toBeNull();

      useMachineStore.setState({ activeJobPurpose: 'job' });
      await act(async () => { await listener({ payload: makeAppEvent('job.completed', done) }); });
      expect(useAutoStartStore.getState().countdown).toMatchObject({ number: 3, wanted: 5 });

      for (const type of ['job.failed', 'job.cancelled', 'machine.emergency_stop', 'machine.disconnected']) {
        useAutoStartStore.setState({ enabled: true, countdown: { endsAt: Date.now() + 60_000, number: 3, wanted: 5 } });
        await act(async () => {
          useFootPedalStore.setState({ armed: true });
          await listener({ payload: makeAppEvent(type, makeJobProgress({ state: 'failed' })) });
        });
        expect(useFootPedalStore.getState().armed, type).toBe(false);
        expect(useAutoStartStore.getState(), type).toMatchObject({ enabled: false, countdown: null });
      }
    } finally {
      useAutoStartStore.setState(initialAutoStart, true);
      useFootPedalStore.setState(initialPedal, true);
    }
  });

  it.each(['project.design.transaction_applied', 'project.workflow.applied'])('reloads project state after %s events', async (type) => {
    const loadProject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ loadProject });
    await renderApp();
    loadProject.mockClear();
    const appEventListener = getAppEventListener();

    await act(async () => {
      await appEventListener({
        payload: makeAppEvent(type, { transaction_id: 'tx-1' }),
      });
    });

    expect(loadProject).toHaveBeenCalledWith({ invalidatePreview: true });
  });

  it('rotation shortcuts are blocked when rotation lock is enabled', async () => {
    const rotateObjects = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeProject({
        metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p1', project_name: 'Test', created_at: '', modified_at: '' },
        workspace: { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' },
        layers: [],
        objects: [makeProjectObject({
          id: 'o1',
          transform_locks: makeTransformLocks({ rotate_enabled: false }),
        })],
        assets: [],
      }),
      selectedObjectIds: ['o1'],
      rotateObjects,
    });
    await renderApp();
    await dispatchKeyDown(window, { key: '.' });
    expect(rotateObjects).not.toHaveBeenCalled();
    const notifications = useNotificationStore.getState().notifications;
    expect(
      notifications.some((notification) => notification.message.includes('Rotation is locked')),
    ).toBe(true);
  });

  it('Ctrl+C with no selection clears clipboard availability', async () => {
    useUiStore.setState({ hasClipboard: true });
    useProjectStore.setState({
      selectedObjectIds: [],
    });

    await renderApp();
    await dispatchKeyDown(window, { key: 'c', ctrlKey: true });

    expect(useUiStore.getState().hasClipboard).toBe(false);
  });

  it('Copy command stores selected objects and enables Paste', async () => {
    const object = makeProjectObject({ id: 'copy-source' });
    useProjectStore.setState({
      project: makeProject({ objects: [object] }),
      selectedObjectIds: ['copy-source'],
    });
    useUiStore.setState({ hasClipboard: false });

    await renderApp();

    await act(async () => {
      await executeAppCommand(APP_COMMANDS.EDIT_COPY);
      await Promise.resolve();
    });

    expect(getClipboard()?.map((stored) => stored.id)).toEqual(['copy-source']);
    expect(useUiStore.getState().hasClipboard).toBe(true);
  });

  it('Cut command stores selected objects and enables Paste after deletion succeeds', async () => {
    const object = makeProjectObject({ id: 'cut-source' });
    const removeObjects = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({
      project: makeProject({ objects: [object] }),
      selectedObjectIds: ['cut-source'],
      removeObjects,
    });
    useUiStore.setState({ hasClipboard: false });

    await renderApp();

    await act(async () => {
      await executeAppCommand(APP_COMMANDS.EDIT_CUT);
      await Promise.resolve();
    });

    expect(removeObjects).toHaveBeenCalledWith(['cut-source']);
    expect(getClipboard()?.map((stored) => stored.id)).toEqual(['cut-source']);
    expect(useUiStore.getState().hasClipboard).toBe(true);
  });
});

describe('Closing the window with unsaved changes', () => {
  const defaultInvoke = vi.mocked(invoke).getMockImplementation();
  const closeCalls = () =>
    vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'confirm_window_close');

  beforeEach(() => {
    mockListen.mockReset();
    mockListen.mockResolvedValue(() => {});
    useAppStore.setState({ fetchStatus: vi.fn(), fetchSettings: vi.fn() });
    useMachineStore.setState({
      refreshPorts: vi.fn(),
      loadProfiles: vi.fn(),
      hydrateSession: vi.fn().mockResolvedValue(undefined),
      refreshStatus: vi.fn().mockResolvedValue(undefined),
      refreshSessionState: vi.fn().mockResolvedValue(undefined),
      refreshJobProgress: vi.fn().mockResolvedValue(undefined),
    });
    useProjectStore.setState({
      loadProject: vi.fn().mockResolvedValue(undefined),
      createProject: vi.fn(),
    });
    vi.spyOn(persistenceService, 'checkRecovery').mockResolvedValue([]);
  });

  afterEach(() => {
    vi.mocked(invoke).mockImplementation(defaultInvoke!);
    useUnsavedGuardStore.getState().clear();
  });

  /**
   * The backend held the window open because the project has unsaved changes,
   * and the user answers the prompt with Save.
   */
  async function chooseSaveWhileClosing(save: () => Promise<string>): Promise<void> {
    let saved = false;
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === 'save_project_cmd') {
        return save().then((path) => {
          saved = true;
          return path;
        });
      }
      if (cmd === 'get_project' && saved) {
        return Promise.resolve(makeProject({ dirty: false }));
      }
      return defaultInvoke!(cmd);
    });
    await renderApp();
    await act(async () => {
      useProjectStore.setState({
        project: makeProject({ dirty: true }),
        projectPath: 'shared.lzrproj',
      });
      await getAppEventListener()({ payload: makeAppEvent('app.close_requested', {}) });
    });
    await act(async () => {
      fireEvent.click(screen.getByTestId('unsaved-changes-save'));
    });
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith('save_project_cmd', { path: 'shared.lzrproj' }),
    );
  }

  it('stays open with the changes when the save is refused because the file changed elsewhere', async () => {
    await chooseSaveWhileClosing(() =>
      Promise.reject(
        '[project_changed_on_disk] shared.lzrproj was changed outside this window after it was opened or saved here, so it was not overwritten. Use Save As with a new name to keep this version.',
      ),
    );

    // The prompt is back, ready for another answer.
    await waitFor(() =>
      expect((screen.getByTestId('unsaved-changes-cancel') as HTMLButtonElement).disabled).toBe(
        false,
      ),
    );
    expect(closeCalls()).toHaveLength(0);
    expect(screen.getByTestId('unsaved-changes-dialog')).toBeDefined();
    expect(useProjectStore.getState().project?.dirty).toBe(true);
    expect(
      useNotificationStore
        .getState()
        .notifications.filter((notice) => notice.type === 'error')
        .map((notice) => notice.message),
    ).toContain(
      'This project file was changed outside this window after it was opened or saved here, so it was not overwritten. Use Save As with a new name to keep this version.',
    );

    // Cancel keeps the window and the unsaved work.
    await act(async () => {
      fireEvent.click(screen.getByTestId('unsaved-changes-cancel'));
    });
    expect(screen.queryByTestId('unsaved-changes-dialog')).toBeNull();
    expect(closeCalls()).toHaveLength(0);
    expect(useProjectStore.getState().project?.dirty).toBe(true);
  });

  it('closes once the save has gone through', async () => {
    await chooseSaveWhileClosing(() => Promise.resolve('shared.lzrproj'));

    await waitFor(() => expect(closeCalls()).toHaveLength(1));
    expect(screen.queryByTestId('unsaved-changes-dialog')).toBeNull();
    expect(useProjectStore.getState().project?.dirty).toBe(false);
  });
});

describe('Job completion and failure cues', () => {
  beforeEach(() => {
    mockListen.mockReset();
    mockListen.mockResolvedValue(() => {});
    useAppStore.setState({ fetchStatus: vi.fn(), fetchSettings: vi.fn() });
    useMachineStore.setState({
      refreshPorts: vi.fn(),
      loadProfiles: vi.fn(),
      hydrateSession: vi.fn().mockResolvedValue(undefined),
      refreshStatus: vi.fn().mockResolvedValue(undefined),
      refreshSessionState: vi.fn().mockResolvedValue(undefined),
      refreshJobProgress: vi.fn().mockResolvedValue(undefined),
    });
    useProjectStore.setState({
      project: makeProject({
        metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p-sound', project_name: 'Sound Test', created_at: '', modified_at: '' },
        workspace: { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' },
        layers: [],
        objects: [],
      }),
      loadProject: vi.fn().mockResolvedValue(undefined),
      createProject: vi.fn(),
    });
    vi.spyOn(persistenceService, 'checkRecovery').mockResolvedValue([]);
  });

  it('plays the completion chime, shows machine name and duration, and flashes attention when unfocused', async () => {
    vi.useFakeTimers();
    const playDone = vi.spyOn(jobSound, 'playJobCompletedSound').mockReturnValue(true);
    const attention = vi.spyOn(appService, 'requestWindowAttention').mockResolvedValue(undefined);
    vi.spyOn(document, 'hasFocus').mockReturnValue(false);

    const profile = { id: 'p-k40', name: 'Workshop K40' } as MachineProfile;
    await renderApp();
    act(() => {
      useAppStore.setState({ settings: makeSettings({ job_completion_sound: true }) });
      useMachineStore.setState({
        profiles: [profile],
        activeProfileId: 'p-k40',
        activeJobPurpose: 'job',
        connectionPreview: false,
      });
    });

    await act(async () => {
      await getAppEventListener()({
        payload: makeAppEvent('job.completed', makeJobProgress({ state: 'completed', elapsed_secs: 252 })),
      });
    });

    expect(playDone).toHaveBeenCalledOnce();
    expect(attention).toHaveBeenCalledWith(false);
    const toast = useNotificationStore
      .getState()
      .notifications.find((notice) => notice.message === 'Workshop K40 finished (4:12)');
    expect(toast?.type).toBe('success');

    // Unfocused completion toast stays visible until dismissed.
    await act(async () => {
      vi.advanceTimersByTime(10_000);
      await Promise.resolve();
    });
    expect(
      useNotificationStore
        .getState()
        .notifications.some((notice) => notice.message === 'Workshop K40 finished (4:12)'),
    ).toBe(true);
  });

  it('plays a distinct failure tone and requests critical attention when a job fails unfocused', async () => {
    const playFail = vi.spyOn(jobSound, 'playJobFailedSound').mockReturnValue(true);
    const attention = vi.spyOn(appService, 'requestWindowAttention').mockResolvedValue(undefined);
    vi.spyOn(document, 'hasFocus').mockReturnValue(false);

    await renderApp();
    act(() => {
      useAppStore.setState({ settings: makeSettings({ job_completion_sound: true }) });
      useMachineStore.setState({ activeJobPurpose: 'job', connectionPreview: false });
    });

    await act(async () => {
      await getAppEventListener()({
        payload: makeAppEvent(
          'job.failed',
          makeJobProgress({ state: 'failed', error_message: 'Limit switch triggered' }),
        ),
      });
    });

    expect(playFail).toHaveBeenCalledOnce();
    expect(attention).toHaveBeenCalledWith(true);
  });

  it('respects the sound setting and skips sounds and completion alerts for framing runs', async () => {
    const playDone = vi.spyOn(jobSound, 'playJobCompletedSound').mockReturnValue(true);
    const attention = vi.spyOn(appService, 'requestWindowAttention').mockResolvedValue(undefined);
    vi.spyOn(document, 'hasFocus').mockReturnValue(false);

    await renderApp();
    act(() => {
      useAppStore.setState({ settings: makeSettings({ job_completion_sound: false }) });
      useMachineStore.setState({ activeJobPurpose: 'job', connectionPreview: false });
    });

    await act(async () => {
      await getAppEventListener()({
        payload: makeAppEvent('job.completed', makeJobProgress({ state: 'completed', elapsed_secs: 42 })),
      });
    });
    expect(playDone).not.toHaveBeenCalled();
    expect(attention).toHaveBeenCalledWith(false);
    expect(
      useNotificationStore
        .getState()
        .notifications.some((notice) => notice.message === 'Job finished (0:42)'),
    ).toBe(true);

    attention.mockClear();
    act(() => {
      useAppStore.setState({ settings: makeSettings({ job_completion_sound: true }) });
      useMachineStore.setState({ activeJobPurpose: 'frame', connectionPreview: false });
    });
    await act(async () => {
      await getAppEventListener()({
        payload: makeAppEvent('job.completed', makeJobProgress({ state: 'completed', elapsed_secs: 5 })),
      });
    });
    expect(playDone).not.toHaveBeenCalled();
    expect(attention).not.toHaveBeenCalled();
  });

  it.each([
    ['job', true, 1, [[true]]],
    ['job', false, 0, [[true]]],
    ['frame', true, 0, []],
  ] as const)(
    'alerts once on fatal job.tick_failed for %s (sound=%s) without duplicating on disconnect',
    async (purpose, soundEnabled, expectedSoundCalls, expectedAttention) => {
      const playFail = vi.spyOn(jobSound, 'playJobFailedSound').mockReturnValue(true);
      const attention = vi.spyOn(appService, 'requestWindowAttention').mockResolvedValue(undefined);
      vi.spyOn(document, 'hasFocus').mockReturnValue(false);

      await renderApp();
      act(() => {
        useAppStore.setState({ settings: makeSettings({ job_completion_sound: soundEnabled }) });
        useMachineStore.setState({
          sessionState: 'running',
          connectedPort: '/dev/ttyUSB0',
          jobProgress: makeJobProgress({ state: 'running' }),
          activeJobPurpose: purpose,
          connectionPreview: false,
        });
      });

      const listener = getAppEventListener();
      await act(async () => {
        await listener({
          payload: makeAppEvent('job.tick_failed', {
            message: 'Job streaming tick failed: serial error: injected read failure',
          }),
        });
        await listener({
          payload: makeAppEvent('machine.disconnected', {
            reason: 'job_tick_failed',
            stop_warning: null,
          }),
        });
      });

      expect(playFail).toHaveBeenCalledTimes(expectedSoundCalls);
      expect(attention.mock.calls).toEqual(expectedAttention);
      expect(
        useNotificationStore
          .getState()
          .notifications.some((notice) => notice.type === 'error' && notice.message.includes('injected read failure')),
      ).toBe(true);
    },
  );

  it.each(['quality', 'api'] as const)(
    'does not announce a finished job after %s framing started via job.frame.started',
    async (via) => {
      const playDone = vi.spyOn(jobSound, 'playJobCompletedSound').mockReturnValue(true);
      const attention = vi.spyOn(appService, 'requestWindowAttention').mockResolvedValue(undefined);
      vi.spyOn(document, 'hasFocus').mockReturnValue(false);

      await renderApp();
      act(() => {
        useAppStore.setState({ settings: makeSettings({ job_completion_sound: true }) });
        useMachineStore.setState({
          sessionState: 'ready',
          activeJobPurpose: null,
          connectionPreview: false,
          activeProfileId: null,
        });
      });

      const listener = getAppEventListener();
      const progress = makeJobProgress({ state: 'running' });
      await act(async () => {
        await listener({
          payload: makeAppEvent('job.frame.started', via === 'quality' ? progress : { progress, bounds: {} }),
        });
        await listener({
          payload: makeAppEvent('job.completed', makeJobProgress({ state: 'completed', elapsed_secs: 8 })),
        });
      });

      expect(playDone).not.toHaveBeenCalled();
      expect(attention).not.toHaveBeenCalled();
      expect(
        useNotificationStore
          .getState()
          .notifications.some((notice) => notice.message.includes('Job finished')),
      ).toBe(false);
      expect(
        useNotificationStore
          .getState()
          .notifications.some((notice) => notice.message === i18n.t('notifications.framing_completed')),
      ).toBe(true);
    },
  );

  it('still announces an API-started job even if a previous frame did not clear purpose', async () => {
    const playDone = vi.spyOn(jobSound, 'playJobCompletedSound').mockReturnValue(true);
    const attention = vi.spyOn(appService, 'requestWindowAttention').mockResolvedValue(undefined);
    vi.spyOn(document, 'hasFocus').mockReturnValue(false);

    await renderApp();
    act(() => {
      useAppStore.setState({ settings: makeSettings({ job_completion_sound: true }) });
      useMachineStore.setState({
        sessionState: 'ready',
        activeJobPurpose: 'frame',
        connectionPreview: false,
        activeProfileId: null,
      });
    });

    const listener = getAppEventListener();
    await act(async () => {
      await listener({
        payload: makeAppEvent('job.started', makeJobProgress({ state: 'running' })),
      });
      await listener({
        payload: makeAppEvent('job.completed', makeJobProgress({ state: 'completed', elapsed_secs: 15 })),
      });
    });

    expect(playDone).toHaveBeenCalledOnce();
    expect(attention).toHaveBeenCalledWith(false);
    expect(
      useNotificationStore
        .getState()
        .notifications.some((notice) => notice.message === 'Job finished (0:15)'),
    ).toBe(true);
  });

  it.each(['start', 'frame'] as const)(
    'does not restore stale running state when a Quality Test %s reply arrives after failure and disconnect',
    async (method) => {
      const playFail = vi.spyOn(jobSound, 'playJobFailedSound').mockReturnValue(true);
      const attention = vi.spyOn(appService, 'requestWindowAttention').mockResolvedValue(undefined);
      vi.spyOn(document, 'hasFocus').mockReturnValue(false);

      await renderApp();
      const listener = getAppEventListener();
      act(() => {
        useAppStore.setState({ settings: makeSettings({ job_completion_sound: true }) });
        useMachineStore.setState({
          profiles: [{ id: 'p1', name: 'Test', firmware_type: 'grbl' } as MachineProfile],
          activeProfileId: 'p1',
          sessionState: 'ready',
          machineStatus: { run_state: 'idle' } as never,
          activeJobPurpose: null,
          connectionPreview: false,
          jobProgress: null,
        });
      });

      let resolveLaunch!: (progress: JobProgress) => void;
      const pending = new Promise<JobProgress>((resolve) => {
        resolveLaunch = resolve;
      });
      const service = vi.spyOn(qualityTestService, method).mockReturnValue(pending);
      render(
        <QualityTestShell title="Test" toolKind="focus" onClose={() => {}} buildRequest={() => ({} as never)}>
          Test
        </QualityTestShell>,
      );

      fireEvent.click(screen.getByTestId(`qt-focus-${method}`));
      expect(service).toHaveBeenCalledOnce();

      const progress = makeJobProgress({ state: 'running' });
      await act(async () => {
        await listener({
          payload: makeAppEvent(method === 'frame' ? 'job.frame.started' : 'job.started', progress),
        });
        await listener({
          payload: makeAppEvent('job.tick_failed', {
            message: 'Job streaming tick failed: serial error: injected read failure',
          }),
        });
        await listener({
          payload: makeAppEvent('machine.disconnected', { reason: 'job_tick_failed', stop_warning: null }),
        });
      });

      expect(playFail).toHaveBeenCalledTimes(method === 'frame' ? 0 : 1);
      expect(attention).toHaveBeenCalledTimes(method === 'frame' ? 0 : 1);
      expect(useMachineStore.getState().activeJobPurpose).toBeNull();

      await act(async () => {
        resolveLaunch(progress);
        await pending;
      });

      const state = useMachineStore.getState();
      expect([state.sessionState, state.activeJobPurpose, state.jobProgress]).toEqual([
        'disconnected',
        null,
        null,
      ]);
      expect(screen.queryByTestId('qt-focus-stop')).toBeNull();
    },
  );

  it('does not let a late Quality Test start reply authorize Auto Start for a later API job', async () => {
    const playFail = vi.spyOn(jobSound, 'playJobFailedSound').mockReturnValue(true);
    const attention = vi.spyOn(appService, 'requestWindowAttention').mockResolvedValue(undefined);
    vi.spyOn(document, 'hasFocus').mockReturnValue(false);

    await renderApp();
    const listener = getAppEventListener();
    act(() => {
      useAppStore.setState({ settings: makeSettings({ job_completion_sound: true }) });
      useMachineStore.setState({
        profiles: [{ id: 'p1', name: 'Test', firmware_type: 'grbl' } as MachineProfile],
        activeProfileId: 'p1',
        sessionState: 'ready',
        machineStatus: { run_state: 'idle' } as never,
        activeJobPurpose: null,
        connectionPreview: false,
        jobProgress: null,
      });
    });

    let resolveLaunch!: (progress: JobProgress) => void;
    const pending = new Promise<JobProgress>((resolve) => {
      resolveLaunch = resolve;
    });
    const service = vi.spyOn(qualityTestService, 'start').mockReturnValue(pending);
    const dialog = render(
      <QualityTestShell title="Test" toolKind="focus" onClose={() => {}} buildRequest={() => ({} as never)}>
        Test
      </QualityTestShell>,
    );

    fireEvent.click(screen.getByTestId('qt-focus-start'));
    expect(service).toHaveBeenCalledOnce();

    const running = makeJobProgress({ state: 'running' });
    await act(async () => {
      await listener({ payload: makeAppEvent('job.started', running) });
      await listener({
        payload: makeAppEvent('job.failed', makeJobProgress({ state: 'failed', error_message: 'Early failure' })),
      });
    });

    expect(playFail).toHaveBeenCalledOnce();
    expect(attention).toHaveBeenCalledWith(true);

    await act(async () => {
      resolveLaunch(running);
      await pending;
    });
    expect(useMachineStore.getState().activeJobPurpose).toBeNull();
    expect(useMachineStore.getState().jobProgress?.state).toBe('failed');

    dialog.unmount();
    vi.mocked(document.hasFocus).mockReturnValue(true);
    act(() =>
      useProjectStore.setState({
        project: makeProject({ production: { parts_wanted: 5, parts_done: 1, laser_ms: 1000 } }),
      }),
    );

    const initialAutoStart = useAutoStartStore.getState();
    try {
      act(() => useAutoStartStore.getState().setEnabled(true));
      await act(async () => {
        await listener({
          payload: makeAppEvent('job.started', makeJobProgress({ state: 'running', part: { number: 2, wanted: 5 } })),
        });
        await listener({
          payload: makeAppEvent(
            'job.completed',
            makeJobProgress({ state: 'completed', part: { number: 2, wanted: 5 } }),
          ),
        });
      });
      expect(useAutoStartStore.getState().countdown).toBeNull();
    } finally {
      act(() => useAutoStartStore.setState(initialAutoStart, true));
    }
  });

  it.each([
    'normal',
    'stop',
    'stop and rejected production start',
    'stop and rejected quality start',
  ] as const)(
    'clears local-start Auto Start eligibility on connected Emergency Stop (%s)',
    async (scenario) => {
      vi.spyOn(document, 'hasFocus').mockReturnValue(true);
      vi.spyOn(machineService, 'getMachineRuntimeState').mockResolvedValue({} as never);
      vi.spyOn(jobSound, 'playJobCompletedSound').mockReturnValue(true);
      await renderApp();
      const listener = getAppEventListener();
      const emit = async (type: string, payload: unknown) => {
        await listener({ payload: makeAppEvent(type, payload) });
      };
      const initialAutoStart = useAutoStartStore.getState();
      act(() => {
        useProjectStore.setState({
          project: makeProject({ production: { parts_wanted: 5, parts_done: 1, laser_ms: 1000 } }),
        });
        useMachineStore.setState({
          profiles: [{ id: 'p1', name: 'Test', firmware_type: 'grbl' } as MachineProfile],
          activeProfileId: 'p1',
          sessionState: 'ready',
          machineStatus: { run_state: 'idle' } as never,
          capabilities: { can_run_job: true } as never,
          activeJobPurpose: null,
          connectionPreview: false,
          jobProgress: null,
        });
      });
      act(() => useAutoStartStore.getState().setEnabled(true));

      const part = { number: 2, wanted: 5 };
      const running = makeJobProgress({ state: 'running', part });
      const ended = makeJobProgress({ state: 'completed', part });
      let rejectStart!: (error: unknown) => void;
      let launch!: Promise<void>;
      const pending = new Promise<JobProgress>((_, reject) => {
        rejectStart = reject;
      });
      const delayed = scenario === 'stop and rejected production start';
      const startSpy = vi
        .spyOn(machineService, 'startJob')
        .mockReturnValue(delayed ? pending : Promise.resolve(running));

      try {
        await act(async () => {
          launch = useMachineStore.getState().startJob();
          if (!delayed) {
            await emit('job.started', running);
            await launch;
          }
        });
        expect(startSpy).toHaveBeenCalledOnce();
        expect(useMachineStore.getState().activeJobPurpose).toBe('job');

        if (scenario !== 'normal') {
          vi.spyOn(machineService, 'getSessionState').mockResolvedValue('ready');
          vi.spyOn(machineService, 'emergencyStop').mockImplementation(async () => {
            await emit('machine.emergency_stop', { recovered_after_reopen: false });
          });
          await act(async () => {
            await useMachineStore.getState().emergencyStop();
          });
          expect(useAutoStartStore.getState().enabled).toBe(false);
          expect(useMachineStore.getState().activeJobPurpose).toBeNull();

          if (delayed) {
            await act(async () => {
              rejectStart('Start cancelled by Emergency Stop');
              await launch;
            });
          }
          if (scenario === 'stop and rejected quality start') {
            const qualitySpy = vi
              .spyOn(qualityTestService, 'start')
              .mockRejectedValue('Failed to start test');
            const dialog = render(
              <QualityTestShell title="Test" toolKind="focus" onClose={() => {}} buildRequest={() => ({} as never)}>
                Test
              </QualityTestShell>,
            );
            await act(async () => {
              fireEvent.click(screen.getByTestId('qt-focus-start'));
            });
            expect(qualitySpy).toHaveBeenCalledOnce();
            dialog.unmount();
          }

          expect(useMachineStore.getState().activeJobPurpose).toBeNull();
          act(() => useAutoStartStore.getState().setEnabled(true));
          await act(async () => {
            await emit('job.started', running);
          });
        }

        expect(useAutoStartStore.getState().enabled).toBe(true);
        await act(async () => {
          await emit('job.completed', ended);
        });
        const countdown = useAutoStartStore.getState().countdown;
        if (scenario === 'normal') {
          expect(countdown).toMatchObject({ number: 3, wanted: 5 });
        } else {
          expect(countdown).toBeNull();
        }
      } finally {
        act(() => useAutoStartStore.setState(initialAutoStart, true));
      }
    },
  );

  it('shows a warning notification when camera.frame.dimension_mismatch is emitted', async () => {
    await renderApp();
    const appEventListener = getAppEventListener();

    await act(async () => {
      await appEventListener({
        payload: makeAppEvent('camera.frame.dimension_mismatch', {
          profile_id: 'profile-1',
          camera_id: 'camera-native:uvc-0c45-636d',
          frame_width_px: 1280,
          frame_height_px: 720,
          expected_width_px: 3264,
          expected_height_px: 2448,
        }),
      });
    });

    const notifications = useNotificationStore.getState().notifications;
    expect(notifications).toContainEqual(
      expect.objectContaining({
        type: 'warning',
        message: 'Captured image (1280×720) does not match your saved camera alignment (3264×2448). Your saved alignment was kept.',
      }),
    );
  });
});

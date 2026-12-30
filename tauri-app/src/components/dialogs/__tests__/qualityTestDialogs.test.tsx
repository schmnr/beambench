import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';

import { controlDialog, dialogSnapshot } from '../../../commands/dialogControl';
import { makeLayer, makeRasterSettings } from '../../../test-utils/projectFixtures';
import { FocusTestDialog } from '../FocusTestDialog';
import { IntervalTestDialog } from '../IntervalTestDialog';
import { MaterialTestDialog } from '../MaterialTestDialog';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import {
  DEFAULT_QUALITY_TEST_SETTINGS,
  type MachineRunState,
  type MachineProfile,
  type QualityTestRequest,
  type SessionState,
} from '../../../types/machine';
import { chooseOptionByValueSync, selectedOptionValue } from '../../../test-utils/selectHelpers';

/** Pick an option of the themed Select whose trigger has this test id. */
function chooseByTestId(testId: string, value: string) {
  fireEvent.click(screen.getByTestId(testId));
  const option = screen.getByRole('listbox').querySelector(`[role="option"][data-value="${value}"]`);
  if (!option) throw new Error(`No option with value "${value}" in ${testId}`);
  fireEvent.click(option);
}

/** The options of the themed Select whose trigger has this test id. */
function optionsByTestId(testId: string) {
  const trigger = screen.getByTestId(testId);
  fireEvent.click(trigger);
  const options = Array.from(screen.getByRole('listbox').querySelectorAll('[role="option"]')).map((option) => ({
    value: option.getAttribute('data-value') ?? '',
    disabled: option.getAttribute('aria-disabled') === 'true',
    selected: option.getAttribute('aria-selected') === 'true',
  }));
  fireEvent.keyDown(trigger, { key: 'Escape' });
  return options;
}

/** The value of the themed Select whose trigger has this test id. */
function valueByTestId(testId: string) {
  return optionsByTestId(testId).find((option) => option.selected)?.value ?? '';
}

const mockInvoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockReturnValue(new Promise(() => {})),
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn(), save: vi.fn() }));

// PreviewWindow uses canvas + Path2D; jsdom needs both mocked or the mount throws.
const mockCtx = {
  clearRect: vi.fn(),
  drawImage: vi.fn(),
  fillRect: vi.fn(),
  beginPath: vi.fn(),
  moveTo: vi.fn(),
  lineTo: vi.fn(),
  closePath: vi.fn(),
  stroke: vi.fn(),
  fill: vi.fn(),
  save: vi.fn(),
  restore: vi.fn(),
  translate: vi.fn(),
  scale: vi.fn(),
  rotate: vi.fn(),
  measureText: vi.fn().mockReturnValue({ width: 0 }),
  fillText: vi.fn(),
  setTransform: vi.fn(),
  getTransform: vi.fn().mockReturnValue({ a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 }),
  set fillStyle(_v: string) {},
  set strokeStyle(_v: string) {},
  set lineWidth(_v: number) {},
  set font(_v: string) {},
  set textAlign(_v: string) {},
  set textBaseline(_v: string) {},
  set globalAlpha(_v: number) {},
};
HTMLCanvasElement.prototype.getContext = vi.fn().mockReturnValue(mockCtx);
globalThis.Path2D = vi
  .fn()
  .mockImplementation(function () { return { rect: vi.fn(), addPath: vi.fn() }; }) as never;
if (typeof globalThis.ResizeObserver === 'undefined') {
  globalThis.ResizeObserver = vi.fn().mockImplementation(function () { return {
    observe: vi.fn(),
    unobserve: vi.fn(),
    disconnect: vi.fn(),
  }; }) as never;
}

const initialProjectState = useProjectStore.getState();

function makeProfile(overrides: Partial<MachineProfile> = {}): MachineProfile {
  return {
    id: 'profile-1',
    name: 'Test',
    bed_width_mm: 200,
    bed_height_mm: 200,
    max_speed_mm_min: 3000,
    max_power_percent: 100,
    s_value_max: 1000,
    homing_enabled: false,
    default_baud_rate: 115200,
    firmware_type: 'grbl',
    notes: '',
    origin: 'top_left',
    laser_offset_x: 0,
    laser_offset_y: 0,
    enable_laser_offset: false,
    swap_xy: false,
    selected_camera_id: null,
    camera_calibration: null,
    camera_alignment: null,
    job_checklist: false,
    frame_continuously: false,
    laser_on_when_framing: false,
    tab_pulse_width_ms: 0,
    cnc_machine: false,
    use_constant_power: false,
    emit_s_every_g1: false,
    use_g0_for_overscan: false,
    scanning_offsets: [],
    enable_scanning_offset: false,
    dot_width_mm: 0,
    enable_dot_width: false,
    supports_z_moves: false,
    z_move_feed_mm_min: 300,
    quality_test_settings: DEFAULT_QUALITY_TEST_SETTINGS,
    ...overrides,
  };
}

function seedProjectWithMaterialHeight(material_height_mm: number | null) {
  useProjectStore.setState({
    project: {
      metadata: {
        format_version: '1',
        app_version: '1',
        project_id: 'p',
        project_name: 'P',
        created_at: '',
        modified_at: '',
      },
      workspace: { bed_width_mm: 200, bed_height_mm: 200, origin: 'top_left' },
      layers: [],
      objects: [],
      assets: [],
      machine_profile_id: null,
      machine_profile_snapshot: null,
      notes: '',
      start_from: 'absolute_coords',
      job_origin: 'center',
      user_origin: null,
      transform_locks: { x: false, y: false, rotation: false, scale: false },
      material_height_mm,
    } as never,
  });
}

function seedActiveProfile(profile: MachineProfile) {
  useMachineStore.setState({
    profiles: [profile],
    activeProfileId: profile.id,
    // Live actions (Frame/Start) require a ready, idle machine.
    sessionState: 'ready',
    machineStatus: {
      run_state: 'idle',
      machine_position: { x: 0, y: 0, z: 0 },
      work_position: { x: 0, y: 0, z: 0 },
      feed_rate: 0,
      spindle_speed: 0,
      feed_override: 100,
      spindle_override: 100,
      rapid_override: 100,
      pin_states: '',
    },
  });
}

afterEach(() => {
  cleanup();
  mockInvoke.mockReset();
  // Default: every command returns null so MaterialPresetPicker's get_material_presets call (and
  // any other untargeted invoke) doesn't crash later tests.
  mockInvoke.mockResolvedValue(null);
  vi.restoreAllMocks();
  useMachineStore.setState({
    profiles: [],
    capabilities: null,
    activeProfileId: null,
    jobProgress: null,
    sessionState: 'disconnected',
    machineStatus: null,
  });
  useProjectStore.setState(initialProjectState, true);
});

function makePreviewResponse(extra?: Partial<{ warnings: unknown[] }>) {
  return {
    preview: {
      plan_id: 'p',
      revision_hash: 'r',
      bounds: { min: { x: 0, y: 0 }, max: { x: 50, y: 50 } },
      layers: [],
      travel_moves: [],
      failed_entries: [],
      frame: null,
      stats: {
        segment_count: 25,
        total_distance_mm: 100,
        travel_distance_mm: 10,
        burn_distance_mm: 90,
        estimated_duration_secs: 5,
        raster_line_count: 0,
      },
      warnings: [],
    },
    warnings: extra?.warnings ?? [],
  };
}

/** Build an invoke router that returns sensible defaults so MaterialPresetPicker doesn't crash
 *  during unrelated tests. Tests can override individual commands via `overrides`. */
function setupInvokeRouter(overrides: Record<string, unknown> = {}) {
  mockInvoke.mockImplementation(async (cmd: string, args?: unknown) => {
    if (cmd in overrides) return overrides[cmd];
    if (cmd === 'get_material_presets') return [];
    if (cmd === 'save_machine_profile') return (args as { profile?: MachineProfile }).profile;
    if (cmd === 'get_machine_profiles') return useMachineStore.getState().profiles;
    if (cmd === 'get_app_settings')
      return { active_profile_id: useMachineStore.getState().activeProfileId };
    return null;
  });
}

describe('MaterialTestDialog', () => {
  it('renders axis fields and routes Preview through quality_test_preview', async () => {
    seedActiveProfile(makeProfile());
    setupInvokeRouter({ quality_test_preview: makePreviewResponse() });
    render(<MaterialTestDialog onClose={vi.fn()} />);
    expect(screen.getByText('Material Test')).toBeDefined();
    expect(screen.getByText('X axis')).toBeDefined();
    expect(screen.getByText('Y axis')).toBeDefined();
    expect(screen.getByTestId('qt-material-dialog-drag-handle')).toBeDefined();
    expect(screen.getByTestId('qt-material-dialog-resize-se')).toBeDefined();

    fireEvent.click(screen.getByTestId('qt-material-preview'));
    await waitFor(() => {
      const call = mockInvoke.mock.calls.find((c) => c[0] === 'quality_test_preview');
      expect(call).toBeTruthy();
      const req = call?.[1] as { request: QualityTestRequest };
      expect(req.request.kind).toBe('material');
      expect(req.request.x_axis).toMatchObject({ param: 'power', count: 5 });
      expect(req.request.y_axis).toMatchObject({ param: 'speed', count: 5 });
    });
  });

  it('switches interval axes to power when speed is in use for vector operations with inline messaging', async () => {
    seedActiveProfile(makeProfile());
    setupInvokeRouter();
    render(<MaterialTestDialog onClose={vi.fn()} />);
    chooseByTestId('qt-material-x_axis-param', 'interval');
    chooseByTestId('qt-material-operation', 'line');
    await waitFor(() => {
      expect(screen.getByTestId('qt-material-axis-message').textContent ?? '').toMatch(
        /Power/,
      );
      expect(valueByTestId('qt-material-x_axis-param')).toBe(
        'power',
      );
    });
    expect(valueByTestId('qt-material-y_axis-param')).toBe('speed');
  });

  it('hides Create on Canvas while the materialization workflow is shelved', async () => {
    seedActiveProfile(makeProfile());
    setupInvokeRouter();

    render(<MaterialTestDialog onClose={vi.fn()} />);

    expect(screen.queryByTestId('qt-material-create-canvas')).toBeNull();
    expect(
      mockInvoke.mock.calls.some((call) => call[0] === 'quality_test_create_material_on_canvas'),
    ).toBe(false);
    await waitFor(() => {
      expect(mockInvoke.mock.calls.some((call) => call[0] === 'get_material_presets')).toBe(true);
    });
  });
});

describe('FocusTestDialog', () => {
  it('disables Frame and Start when the active profile lacks Z support', () => {
    seedActiveProfile(makeProfile({ supports_z_moves: false }));
    seedProjectWithMaterialHeight(5);
    render(<FocusTestDialog onClose={vi.fn()} />);
    expect((screen.getByTestId('qt-focus-frame') as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId('qt-focus-start') as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId('qt-focus-live-gate').textContent ?? '').toMatch(/Z support/);
  });

  it('disables all generated-output actions in absolute mode without material height', () => {
    seedActiveProfile(makeProfile({ supports_z_moves: true }));
    seedProjectWithMaterialHeight(null);
    render(<FocusTestDialog onClose={vi.fn()} />);
    expect((screen.getByTestId('qt-focus-preview') as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId('qt-focus-save') as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId('qt-focus-frame') as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId('qt-focus-start') as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId('qt-focus-live-gate').textContent ?? '').toMatch(/material height/);
  });

  it('allows preview/save in relative mode without an open project', () => {
    seedActiveProfile({
      ...makeProfile({ supports_z_moves: true }),
      quality_test_settings: {
        ...DEFAULT_QUALITY_TEST_SETTINGS,
        focus: {
          ...DEFAULT_QUALITY_TEST_SETTINGS.focus,
          mode: 'RelativeTemporary',
        },
      },
    });
    render(<FocusTestDialog onClose={vi.fn()} />);
    expect((screen.getByTestId('qt-focus-preview') as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByTestId('qt-focus-save') as HTMLButtonElement).disabled).toBe(false);
  });

  it('enables Frame/Start when Z support is on and material height is set', async () => {
    seedActiveProfile(makeProfile({ supports_z_moves: true }));
    seedProjectWithMaterialHeight(5);
    render(<FocusTestDialog onClose={vi.fn()} />);
    expect((screen.getByTestId('qt-focus-frame') as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByTestId('qt-focus-start') as HTMLButtonElement).disabled).toBe(false);
  });

  it('does not close on backdrop click', () => {
    const onClose = vi.fn();
    seedActiveProfile(makeProfile({ supports_z_moves: true }));
    seedProjectWithMaterialHeight(5);
    render(<FocusTestDialog onClose={onClose} />);

    fireEvent.click(screen.getByTestId('qt-focus-dialog-backdrop'));

    expect(onClose).not.toHaveBeenCalled();
  });
});

describe('Profile switching', () => {
  it('re-seeds local state when active profile changes (no clobber on switch)', async () => {
    setupInvokeRouter();
    const profileA = makeProfile({
      id: 'A',
      quality_test_settings: {
        ...DEFAULT_QUALITY_TEST_SETTINGS,
        material: {
          ...DEFAULT_QUALITY_TEST_SETTINGS.material,
          x_axis: { ...DEFAULT_QUALITY_TEST_SETTINGS.material.x_axis, count: 3 },
        },
      },
    });
    const profileB = makeProfile({
      id: 'B',
      quality_test_settings: {
        ...DEFAULT_QUALITY_TEST_SETTINGS,
        material: {
          ...DEFAULT_QUALITY_TEST_SETTINGS.material,
          x_axis: { ...DEFAULT_QUALITY_TEST_SETTINGS.material.x_axis, count: 7 },
        },
      },
    });
    useMachineStore.setState({ profiles: [profileA, profileB], activeProfileId: 'A' });

    const { rerender } = render(<MaterialTestDialog onClose={vi.fn()} />);
    // X-axis count input should reflect profile A.
    const colsInputA = screen.getByDisplayValue('3');
    expect(colsInputA).toBeDefined();

    // Switch active profile while the dialog stays mounted.
    act(() => {
      useMachineStore.setState({ profiles: [profileA, profileB], activeProfileId: 'B' });
    });
    rerender(<MaterialTestDialog onClose={vi.fn()} />);

    await waitFor(() => {
      // Local state must re-seed to profile B's count (7), not stay at profile A's (3).
      expect(screen.getByDisplayValue('7')).toBeDefined();
    });
    // And profile A's stored settings must not have been overwritten — verify by checking that
    // no save_machine_profile invoke has been called for profile A with x_axis.count === 7.
    const offendingCalls = mockInvoke.mock.calls.filter(
      (c) =>
        c[0] === 'save_machine_profile' &&
        (
          c[1] as {
            profile?: {
              id?: string;
              quality_test_settings?: { material?: { x_axis?: { count?: number } } };
            };
          }
        )?.profile?.id === 'A' &&
        (
          c[1] as {
            profile?: { quality_test_settings?: { material?: { x_axis?: { count?: number } } } };
          }
        )?.profile?.quality_test_settings?.material?.x_axis?.count === 7,
    );
    expect(offendingCalls).toHaveLength(0);
  });
});

describe('Material preset picker', () => {
  it('routes through apply_material_preset_to_seed and updates dialog defaults without project mutation', async () => {
    seedActiveProfile(makeProfile());
    // get_material_presets → returns one preset; apply returns updated entry.
    mockInvoke.mockImplementation(async (cmd: string, args?: unknown) => {
      if (cmd === 'get_material_presets') {
        return [
          {
            id: 'p1',
            name: '3mm ply / cut',
            material: 'plywood',
            thickness_mm: 3,
            operation: 'cut',
            speed_mm_min: 800,
            power_percent: 80,
            passes: 1,
            notes: '',
            category: '',
          },
        ];
      }
      if (cmd === 'apply_material_preset_to_seed') {
        const a = args as {
          presetId: string;
          seed: { operation: string; raster_settings: unknown };
        };
        // Must hit transient path, never the project-mutating one.
        expect(a.presetId).toBe('p1');
        expect(a.seed.operation).toBe('fill');
        // Seed for fill MUST carry raster_settings so the backend's pure helper has a bag to
        // mutate. A null here would silently drop preset interval/DPI/scan-angle (regression
        // for Interval Test picker).
        expect(a.seed.raster_settings).not.toBeNull();
        return [
          {
            id: crypto.randomUUID(),
            operation: 'fill',
            speed_mm_min: 800,
            power_percent: 80,
            raster_settings: { line_interval_mm: 0.1, dpi: 254 },
            vector_settings: null,
            air_assist: false,
            power_min_percent: 0,
            z_offset_mm: 0,
            gcode_prefix: '',
            gcode_suffix: '',
            output_enabled: true,
          },
          [],
        ];
      }
      return null;
    });

    render(<MaterialTestDialog onClose={vi.fn()} />);
    await waitFor(() => {
      expect(screen.getByTestId('qt-preset-picker')).toBeDefined();
    });
    chooseByTestId('qt-preset-picker', 'p1');

    await waitFor(() => {
      const calls = mockInvoke.mock.calls.filter((c) => c[0] === 'apply_material_preset_to_seed');
      expect(calls.length).toBe(1);
    });
    // Must NOT have called the project-mutating apply path.
    const layerMutating = mockInvoke.mock.calls.filter((c) => c[0] === 'apply_material_preset');
    expect(layerMutating).toHaveLength(0);

    // Speed/power axes should reflect derived defaults: speed 400..1200, power 50..100.
    await waitFor(() => {
      expect(screen.getByDisplayValue('400')).toBeDefined();
      expect(screen.getByDisplayValue('1200')).toBeDefined();
      expect(screen.getAllByDisplayValue('50').length).toBeGreaterThan(0);
      expect(screen.getAllByDisplayValue('100').length).toBeGreaterThan(0);
    });
  });

  it('IntervalTestDialog derives interval range from preset line_interval_mm', async () => {
    seedActiveProfile(makeProfile());
    mockInvoke.mockImplementation(async (cmd: string, args?: unknown) => {
      if (cmd === 'get_material_presets') {
        return [
          {
            id: 'p2',
            name: 'fill 0.1mm',
            material: 'paper',
            thickness_mm: 0.1,
            operation: 'fill',
            speed_mm_min: 6000,
            power_percent: 25,
            passes: 1,
            line_interval_mm: 0.1,
            notes: '',
            category: '',
          },
        ];
      }
      if (cmd === 'apply_material_preset_to_seed') {
        const a = args as { seed: { raster_settings: unknown } };
        // Real backend behavior: seed.raster_settings is populated → mutator runs → returns entry
        // with line_interval_mm set. The bug was: makeSeedCutEntry left this null, so the mutator
        // skipped and the dialog couldn't read line_interval_mm from the response.
        expect(a.seed.raster_settings).not.toBeNull();
        return [
          {
            id: crypto.randomUUID(),
            operation: 'fill',
            speed_mm_min: 6000,
            power_percent: 25,
            raster_settings: { line_interval_mm: 0.1, dpi: 254 },
            vector_settings: null,
            air_assist: false,
            power_min_percent: 0,
            z_offset_mm: 0,
            gcode_prefix: '',
            gcode_suffix: '',
            output_enabled: true,
          },
          [],
        ];
      }
      return null;
    });

    render(<IntervalTestDialog onClose={vi.fn()} />);
    await waitFor(() => {
      expect(screen.getByTestId('qt-preset-picker')).toBeDefined();
    });
    chooseByTestId('qt-preset-picker', 'p2');

    // Range derived as [interval * 0.5, interval * 1.5] → [0.05, 0.15].
    await waitFor(() => {
      expect(screen.getByDisplayValue('0.05')).toBeDefined();
      expect(screen.getByDisplayValue('0.15')).toBeDefined();
      expect(screen.getByText('508 DPI')).toBeDefined();
      expect(screen.getByText('169 DPI')).toBeDefined();
      expect(screen.getByDisplayValue('6000')).toBeDefined();
      expect(screen.getByDisplayValue('25')).toBeDefined();
    });
  });
});

describe('Material Test recipes and job controls', () => {
  it('saves, loads, deletes, exports, and imports recipes without material preset APIs', async () => {
    const profile = makeProfile();
    seedActiveProfile(profile);
    const { open, save } = await import('@tauri-apps/plugin-dialog');
    (save as unknown as { mockResolvedValueOnce: (v: unknown) => void }).mockResolvedValueOnce(
      '/tmp/recipes.json',
    );
    (open as unknown as { mockResolvedValueOnce: (v: unknown) => void }).mockResolvedValueOnce(
      '/tmp/recipes.json',
    );
    mockInvoke.mockImplementation(async (cmd: string, args?: unknown) => {
      if (cmd === 'get_material_presets') return [];
      if (cmd === 'save_machine_profile') {
        const next = (args as { profile: MachineProfile }).profile;
        useMachineStore.setState({ profiles: [next], activeProfileId: next.id });
        return next;
      }
      if (cmd === 'get_machine_profiles') return useMachineStore.getState().profiles;
      if (cmd === 'get_app_settings')
        return { active_profile_id: useMachineStore.getState().activeProfileId };
      if (cmd === 'export_material_test_recipes') return null;
      if (cmd === 'import_material_test_recipes') {
        return [
          {
            id: 'recipe-imported',
            name: 'Imported',
            settings: DEFAULT_QUALITY_TEST_SETTINGS.material,
          },
        ];
      }
      return null;
    });

    render(<MaterialTestDialog onClose={vi.fn()} />);
    fireEvent.change(screen.getByTestId('qt-material-recipe-name'), {
      target: { value: 'Plywood grid' },
    });
    fireEvent.click(screen.getByTestId('qt-material-recipe-save'));

    await waitFor(() => {
      expect(
        useMachineStore.getState().profiles[0].quality_test_settings?.material_recipes?.[0]?.name,
      ).toBe('Plywood grid');
    });

    chooseByTestId(
      'qt-material-recipe-select',
      useMachineStore.getState().profiles[0].quality_test_settings?.material_recipes?.[0]?.id as string,
    );
    fireEvent.click(screen.getByTestId('qt-material-recipe-load'));
    fireEvent.click(screen.getByTestId('qt-material-recipe-export'));
    await waitFor(() => {
      expect(mockInvoke.mock.calls.some((c) => c[0] === 'export_material_test_recipes')).toBe(true);
    });

    fireEvent.click(screen.getByTestId('qt-material-recipe-import'));
    await waitFor(() => {
      expect(mockInvoke.mock.calls.some((c) => c[0] === 'import_material_test_recipes')).toBe(true);
    });

    chooseByTestId('qt-material-recipe-select', 'recipe-imported');
    fireEvent.click(screen.getByTestId('qt-material-recipe-delete'));
    await waitFor(() => {
      const calls = mockInvoke.mock.calls.map((c) => c[0]);
      expect(calls).not.toContain('apply_material_preset');
    });
  });

  it('renders idle/running/paused controls and calls Start/Pause/Resume/Stop services', async () => {
    seedActiveProfile(makeProfile());
    useMachineStore.setState({ capabilities: { can_pause_resume: true } as never });
    setupInvokeRouter({
      quality_test_start: {
        state: 'running',
        total_lines: 10,
        queued_lines: 0,
        sent_lines: 1,
        acknowledged_lines: 0,
        elapsed_secs: 0,
        estimated_remaining_secs: 5,
        buffer_fill_bytes: 0,
      },
    });

    render(<MaterialTestDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('qt-material-start'));
    await waitFor(() => {
      expect(mockInvoke.mock.calls.some((c) => c[0] === 'quality_test_start')).toBe(true);
      expect(screen.getByTestId('qt-material-pause')).toBeDefined();
      expect(screen.getByTestId('qt-material-stop')).toBeDefined();
    });

    fireEvent.click(screen.getByTestId('qt-material-pause'));
    await waitFor(() => {
      expect(mockInvoke.mock.calls.some((c) => c[0] === 'pause_job')).toBe(true);
      expect(screen.getByTestId('qt-material-resume')).toBeDefined();
    });

    fireEvent.click(screen.getByTestId('qt-material-resume'));
    await waitFor(() => {
      expect(mockInvoke.mock.calls.some((c) => c[0] === 'resume_job')).toBe(true);
      expect(screen.getByTestId('qt-material-pause')).toBeDefined();
    });

    fireEvent.click(screen.getByTestId('qt-material-stop'));
    await waitFor(() => {
      expect(mockInvoke.mock.calls.some((c) => c[0] === 'cancel_job')).toBe(true);
      expect(screen.getByTestId('qt-material-start')).toBeDefined();
    });
  });

  it('disables Frame and Start while disconnected, keeping Preview and Save available', async () => {
    seedActiveProfile(makeProfile());
    useMachineStore.setState({ sessionState: 'disconnected' });

    render(<MaterialTestDialog onClose={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByTestId('qt-material-live-gate')).toBeDefined();
    });
    expect((screen.getByTestId('qt-material-frame') as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId('qt-material-start') as HTMLButtonElement).disabled).toBe(true);
    // Offline actions stay usable.
    expect((screen.getByTestId('qt-material-preview') as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByTestId('qt-material-save') as HTMLButtonElement).disabled).toBe(false);
  });

  it('disables Frame and Start in every non-ready session state', async () => {
    const nonReadyStates: SessionState[] = [
      'disconnected',
      'connecting',
      'transport_open',
      'waiting_for_banner',
      'validating',
      'running',
      'paused',
      'alarm',
      'error',
    ];
    seedActiveProfile(makeProfile());
    setupInvokeRouter();

    await act(async () => {
      render(<MaterialTestDialog onClose={vi.fn()} />);
      await Promise.resolve();
    });

    for (const sessionState of nonReadyStates) {
      act(() => useMachineStore.setState({ sessionState }));

      expect(
        (screen.getByTestId('qt-material-frame') as HTMLButtonElement).disabled,
        `Frame should be disabled while the session is ${sessionState}`,
      ).toBe(true);
      expect(
        (screen.getByTestId('qt-material-start') as HTMLButtonElement).disabled,
        `Start should be disabled while the session is ${sessionState}`,
      ).toBe(true);
      expect((screen.getByTestId('qt-material-preview') as HTMLButtonElement).disabled).toBe(false);
      expect((screen.getByTestId('qt-material-save') as HTMLButtonElement).disabled).toBe(false);
    }
  });

  it('disables Frame and Start for every non-idle machine state', async () => {
    const nonIdleStates: Exclude<MachineRunState, 'idle'>[] = [
      'run',
      'hold',
      'jog',
      'home',
      'alarm',
      'door',
      'sleep',
      'check',
      'unknown',
    ];
    seedActiveProfile(makeProfile());
    setupInvokeRouter();

    await act(async () => {
      render(<MaterialTestDialog onClose={vi.fn()} />);
      await Promise.resolve();
    });

    for (const runState of nonIdleStates) {
      act(() => {
        useMachineStore.setState((state) => ({
          machineStatus: state.machineStatus
            ? { ...state.machineStatus, run_state: runState }
            : null,
        }));
      });

      expect(
        (screen.getByTestId('qt-material-frame') as HTMLButtonElement).disabled,
        `Frame should be disabled while the machine is ${runState}`,
      ).toBe(true);
      expect(
        (screen.getByTestId('qt-material-start') as HTMLButtonElement).disabled,
        `Start should be disabled while the machine is ${runState}`,
      ).toBe(true);
    }
  });

  it('disables Frame and Start when no machine profile is active', async () => {
    useMachineStore.setState({
      profiles: [],
      activeProfileId: null,
      sessionState: 'ready',
    });

    render(<MaterialTestDialog onClose={vi.fn()} />);

    expect((screen.getByTestId('qt-material-frame') as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId('qt-material-start') as HTMLButtonElement).disabled).toBe(true);
    await act(async () => Promise.resolve());
  });

  it('shows Stop (not Start or Pause) while a staged transfer is Preparing', async () => {
    seedActiveProfile(makeProfile());
    useMachineStore.setState({
      jobProgress: {
        state: 'preparing',
        total_lines: 10,
        queued_lines: 6,
        sent_lines: 4,
        acknowledged_lines: 4,
        elapsed_secs: 0,
        estimated_remaining_secs: 0,
        buffer_fill_bytes: 0,
        error_message: null,
        buckets: [],
      },
    });

    render(<MaterialTestDialog onClose={vi.fn()} />);

    // A Preparing job is live: Stop must be reachable (Lihuiyu packets may
    // already be executing), while Start and Pause must not appear.
    await waitFor(() => {
      expect(screen.getByTestId('qt-material-stop')).toBeDefined();
    });
    expect(screen.queryByTestId('qt-material-start')).toBeNull();
    expect(screen.queryByTestId('qt-material-pause')).toBeNull();
  });
});

describe('IntervalTestDialog', () => {
  it('builds an interval-kind request when Save is clicked', async () => {
    seedActiveProfile(makeProfile());
    const { save } = await import('@tauri-apps/plugin-dialog');
    (save as unknown as { mockResolvedValueOnce: (v: unknown) => void }).mockResolvedValueOnce(
      '/tmp/quality.gcode',
    );
    setupInvokeRouter({
      quality_test_export_gcode: { path: '/tmp/quality.gcode', warnings: [] },
    });
    render(<IntervalTestDialog onClose={vi.fn()} />);
    expect(screen.getByText('Samples')).toBeDefined();
    fireEvent.click(screen.getByTestId('qt-interval-save'));
    await waitFor(() => {
      const call = mockInvoke.mock.calls.find((c) => c[0] === 'quality_test_export_gcode');
      expect(call).toBeTruthy();
      const req = call?.[1] as { request: QualityTestRequest; path: string };
      expect(req.request.kind).toBe('interval');
      expect(req.path).toBe('/tmp/quality.gcode');
    });
  });
});

describe('Tests on a galvo laser', () => {
  function galvoProfile(firmware_type = 'jcz'): MachineProfile {
    return makeProfile({
      firmware_type,
      bed_width_mm: 110,
      bed_height_mm: 110,
      galvo: {
        field_width_mm: 110,
        field_height_mm: 110,
        swap_xy: false,
        flip_x: false,
        flip_y: false,
        sources: [
          {
            id: 'fiber',
            kind: 'fiber',
            name: 'Fiber',
            frequency_khz_min: 20,
            frequency_khz_max: 100,
            default_frequency_khz: 30,
            pulse_widths_ns: [100, 200, 350],
          },
          {
            id: 'diode',
            kind: 'diode',
            name: 'Diode',
            frequency_khz_min: 1,
            frequency_khz_max: 5,
            default_frequency_khz: 2,
            pulse_widths_ns: [100],
          },
        ],
      },
    });
  }

  function axisOptions(axis: 'x_axis' | 'y_axis') {
    return optionsByTestId(`qt-material-${axis}-param`).map(({ value, disabled }) => ({ value, disabled }));
  }

  async function lastRequest(command: string) {
    let request: QualityTestRequest | undefined;
    await waitFor(() => {
      const call = mockInvoke.mock.calls.filter((c) => c[0] === command).slice(-1)[0];
      expect(call).toBeTruthy();
      request = (call?.[1] as { request: QualityTestRequest }).request;
    });
    return request as QualityTestRequest & Record<string, never>;
  }

  it('offers material picks, fill angles and preview data to an agent without opening a second window', async () => {
    seedActiveProfile(galvoProfile('bsl'));
    const layer = makeLayer({ id: 'sample', operation: 'fill', raster_settings: makeRasterSettings() });
    setupInvokeRouter({
      get_material_presets: [{ id: 'saved', name: 'Sample', material: 'Brass' }],
      apply_material_preset_to_seed: [layer.entries[0], []],
      quality_test_preview: { ...makePreviewResponse(), cellColumns: 1, cellLayerIds: ['sample'], layers: [layer] },
    });
    render(<MaterialTestDialog onClose={vi.fn()} />);
    await waitFor(() => expect(dialogSnapshot()?.editable).toContain('presetId'));
    const id = dialogSnapshot()!.id!;
    const change = (field: string, value: unknown) => act(async () => {
      await controlDialog({ kind: 'dialog', id, command: 'change', field, value });
    });
    await change('presetId', 'saved');
    expect(dialogSnapshot()?.fields).toMatchObject({ preset: { presetId: 'saved' } });
    await change('angleCount', 3);
    await change('angleIncrement', 45);
    const preview = () => act(async () => { await controlDialog({ kind: 'dialog', id, command: 'generate_preview' }); });
    await preview();
    expect(dialogSnapshot()).toMatchObject({ id, fields: {
      draft: { angleCount: 3, angleIncrement: 45 }, cells: { cellLayerIds: ['sample'] },
    } });
    mockInvoke.mockRejectedValueOnce('Preview unavailable');
    await preview();
    expect(dialogSnapshot()?.fields).toMatchObject({ cells: undefined, errorText: expect.any(String) });
    mockInvoke.mockRejectedValueOnce('Preset unavailable');
    await act(async () => {
      await expect(controlDialog({ kind: 'dialog', id, command: 'change', field: 'presetId', value: 'saved' })).rejects.toThrow('Preset unavailable');
    });
    expect(dialogSnapshot()?.fields).toMatchObject({ preset: { presetId: '' } });
  });

  it('previews a multi-angle grid in profile units and invalidates it after an edit', async () => {
    seedActiveProfile({ ...galvoProfile('bsl'), speed_time_unit: 'seconds' });
    setupInvokeRouter({ quality_test_preview: {
      ...makePreviewResponse(), cellColumns: 1, cellLayerIds: ['sample'],
      layers: [makeLayer({ id: 'sample' })],
    } });
    render(<MaterialTestDialog onClose={vi.fn()} />);
    chooseOptionByValueSync('Fill angles', 'multiple');
    fireEvent.click(screen.getByTestId('qt-material-preview'));
    const request = await lastRequest('quality_test_preview');
    expect(request.label_units).toEqual(['mm', 'seconds']);
    expect(request.sample_entry.raster_settings).toMatchObject({ angle_passes: 3, angle_increment_deg: 60 });
    expect(await screen.findByText('A1')).toBeDefined();
    chooseOptionByValueSync('Fill angles', 'single');
    expect(screen.queryByText('A1')).toBeNull();
  });

  it.each(['material', 'interval'])('saves a %s cell by position with explicit source and pulse settings', async tool => {
    seedActiveProfile(galvoProfile('bsl'));
    const layer = makeLayer({ id: 'second', operation: 'fill', power_percent: 27,
      raster_settings: makeRasterSettings({ angle_passes: 3, angle_increment_deg: 60, line_interval_mm: 0.044 }) });
    setupInvokeRouter({ quality_test_preview: {
      ...makePreviewResponse(), cellColumns: 2, cellLayerIds: ['first', 'second'],
      layers: [layer, makeLayer({ id: 'first' })],
    } });
    const Dialog = tool === 'material' ? MaterialTestDialog : IntervalTestDialog;
    render(<Dialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId(`qt-${tool}-preview`));
    fireEvent.click(await screen.findByText('A2'));
    fireEvent.click(screen.getByText('Save cell to Material Library'));
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith('save_material_preset', {
      preset: expect.objectContaining({
        power_percent: 27, entries: [expect.objectContaining({
          galvo: { source_id: 'fiber', frequency_khz: 30, pulse_width_ns: 100 },
          raster_settings: expect.objectContaining({ angle_passes: 3, angle_increment_deg: 60, line_interval_mm: 0.044 }),
        })],
      }),
    }));
    expect(mockInvoke.mock.calls.some(([command]) => command === 'quality_test_start')).toBe(false);
  });

  it.each(['material', 'interval'])('uses the full preset source for the %s test', async (tool) => {
    seedActiveProfile(galvoProfile('bsl'));
    const galvo = { source_id: 'diode', frequency_khz: 4, pulse_width_ns: 100 };
    setupInvokeRouter({
      get_material_presets: [{ id: 'p1', name: 'Blue', material: 'Card' }],
      apply_material_preset_to_seed: [{ galvo, speed_mm_min: 60000, power_percent: 30 }, []],
      quality_test_preview: makePreviewResponse(),
    });
    const Dialog = tool === 'material' ? MaterialTestDialog : IntervalTestDialog;
    render(<Dialog onClose={vi.fn()} />);
    await screen.findByTestId('qt-preset-picker');
    chooseByTestId('qt-preset-picker', 'p1');
    await waitFor(() => expect(selectedOptionValue('Galvo source')).toBe('diode'));
    fireEvent.click(screen.getByTestId(`qt-${tool}-preview`));
    const request = await lastRequest('quality_test_preview');
    expect(tool === 'material' ? request.sample_entry.galvo : request.galvo).toEqual(galvo);
  });

  it('rejects an incompatible test preset without applying even part of it', async () => {
    seedActiveProfile(galvoProfile('bsl'));
    setupInvokeRouter({
      get_material_presets: [{ id: 'p1', name: 'Blue', material: 'Card' }],
      apply_material_preset_to_seed: [{
        galvo: { source_id: 'diode', frequency_khz: 2, pulse_width_ns: 350 },
        speed_mm_min: 12345, power_percent: 9,
      }, []],
      quality_test_preview: makePreviewResponse(),
    });
    render(<MaterialTestDialog onClose={vi.fn()} />);
    await screen.findByTestId('qt-preset-picker');
    chooseByTestId('qt-preset-picker', 'p1');
    await waitFor(() => expect(valueByTestId('qt-preset-picker')).toBe(''));
    fireEvent.click(screen.getByTestId('qt-material-preview'));
    const { sample_entry: entry } = await lastRequest('quality_test_preview');
    expect(entry.galvo?.source_id).not.toBe('diode');
    expect(entry.speed_mm_min).not.toBe(12345);
    expect(entry.power_percent).not.toBe(9);
  });

  it('offers Frequency and Pulse width only on a galvo laser', () => {
    seedActiveProfile(makeProfile());
    setupInvokeRouter();
    const gantry = render(<MaterialTestDialog onClose={vi.fn()} />);
    expect(axisOptions('x_axis').map((o) => o.value)).toEqual([
      'speed',
      'power',
      'interval',
      'passes',
    ]);
    expect(screen.queryByTestId('qt-material-galvo')).toBeNull();
    expect(screen.getByTestId('qt-material-save')).toBeDefined();
    gantry.unmount();

    seedActiveProfile(galvoProfile());
    render(<MaterialTestDialog onClose={vi.fn()} />);
    expect(axisOptions('x_axis').map((o) => o.value)).toEqual([
      'speed',
      'power',
      'interval',
      'passes',
      'frequency',
      'pulse_width',
    ]);
    expect(screen.getByTestId('qt-material-galvo')).toBeDefined();
    // A galvo takes no G-code.
    expect(screen.queryByTestId('qt-material-save')).toBeNull();
  });

  function g3Profile() {
    const profile = galvoProfile('bsl');
    const galvo = profile.galvo!;
    galvo.g3_import = {
      schema_version: 1, imported_at: '', provenance: [],
      unresolved: ['sources.fiber.pulse_widths_ns (hardware range)'],
    };
    galvo.sources[0].pulse_widths_ns = [10, 100, 5];
    galvo.sources[0].g3_laser_mode = 3;
    galvo.sources[0].g3_pen_pulses = { pulse_width_us: 1, mopa_width_ns: 10 };
    return profile;
  }

  it('uses a typed MOPA width outside the presets for the base pen and sweep', async () => {
    seedActiveProfile(g3Profile());
    setupInvokeRouter({ quality_test_preview: makePreviewResponse() });
    render(<MaterialTestDialog onClose={vi.fn()} />);
    expect(screen.getByText(/check custom pulse widths/i)).toBeDefined();
    expect(screen.queryByText(/may support other pulse widths/i)).toBeNull();
    const width = screen.getByLabelText('Q-Pulse Width (ns)') as HTMLInputElement;
    expect(width.valueAsNumber).toBe(10);
    fireEvent.change(width, { target: { value: '37' } });
    fireEvent.keyDown(width, { key: 'Enter' });
    chooseByTestId('qt-material-x_axis-param', 'pulse_width');
    const low = screen.getByLabelText('Min');
    fireEvent.change(low, { target: { value: '17' } });
    fireEvent.blur(low);
    const high = screen.getByLabelText('Max');
    fireEvent.change(high, { target: { value: '19' } });
    fireEvent.blur(high);
    fireEvent.click(screen.getByTestId('qt-material-preview'));
    const request = await lastRequest('quality_test_preview');
    expect(request.sample_entry.galvo).toMatchObject({ pulse_width_ns: 37 });
    expect(request.x_axis).toMatchObject({ param: 'pulse_width', min: 17, max: 19, count: 3 });
  });

  it('rejects invalid widths and lets a cleared G3 pen inherit its default', async () => {
    seedActiveProfile(g3Profile());
    setupInvokeRouter({ quality_test_preview: makePreviewResponse() });
    render(<IntervalTestDialog onClose={vi.fn()} />);
    const width = screen.getByLabelText('Q-Pulse Width (ns)') as HTMLInputElement;
    for (const value of ['0', '5.5', '65536', '33334']) {
      fireEvent.change(width, { target: { value } });
      fireEvent.blur(width);
      expect(width.valueAsNumber).toBe(Number(value));
      expect(width.getAttribute('aria-invalid')).toBe('true');
      expect((screen.getByTestId('qt-interval-preview') as HTMLButtonElement).disabled).toBe(true);
    }
    fireEvent.keyDown(width, { key: 'Escape' });
    expect(width.valueAsNumber).toBe(10);
    expect(width.hasAttribute('aria-invalid')).toBe(false);
    expect((screen.getByTestId('qt-interval-preview') as HTMLButtonElement).disabled).toBe(false);
    fireEvent.change(width, { target: { value: '5.00' } });
    fireEvent.blur(width);
    expect(width.valueAsNumber).toBe(5);
    fireEvent.change(width, { target: { value: '' } });
    fireEvent.blur(width);
    expect(width.valueAsNumber).toBe(10);
    fireEvent.click(screen.getByTestId('qt-interval-preview'));
    expect((await lastRequest('quality_test_preview')).galvo?.pulse_width_ns).toBeNull();
  });

  function setupFastMopa() {
    const profile = g3Profile();
    const source = profile.galvo!.sources[0];
    source.frequency_khz_max = 4000;
    source.g3_pen_pulses!.pulse_width_us = 0.2;
    seedActiveProfile(profile);
    setupInvokeRouter({ quality_test_preview: makePreviewResponse() });
  }

  function enterValue(input: HTMLElement, value: string) {
    fireEvent.change(input, { target: { value } });
    fireEvent.blur(input);
  }

  it('rechecks a saved MOPA width as frequency changes without changing the width', async () => {
    setupFastMopa();
    render(<IntervalTestDialog onClose={vi.fn()} />);
    const width = screen.getByLabelText('Q-Pulse Width (ns)') as HTMLInputElement;
    const frequency = screen.getByLabelText('Frequency (kHz)');
    const preview = screen.getByTestId('qt-interval-preview') as HTMLButtonElement;
    enterValue(width, '500');
    enterValue(frequency, '4000');
    expect(width.valueAsNumber).toBe(500);
    expect(width.getAttribute('aria-invalid')).toBe('true');
    expect(screen.getByRole('alert').textContent).toContain('249 ns');
    expect(preview.disabled).toBe(true);
    enterValue(frequency, '100');
    expect(width.hasAttribute('aria-invalid')).toBe(false);
    expect(preview.disabled).toBe(false);
    fireEvent.click(preview);
    expect((await lastRequest('quality_test_preview')).galvo).toMatchObject({
      pulse_width_ns: 500, frequency_khz: 100,
    });
  });

  it('requires confirmation when a rejected draft becomes possible after lowering frequency', async () => {
    setupFastMopa();
    render(<IntervalTestDialog onClose={vi.fn()} />);
    const width = screen.getByLabelText('Q-Pulse Width (ns)');
    const frequency = screen.getByLabelText('Frequency (kHz)');
    enterValue(frequency, '4000');
    enterValue(width, '500');
    enterValue(frequency, '100');
    expect(screen.getByRole('alert').textContent).toContain('Press Enter');
    fireEvent.keyDown(width, { key: 'Enter' });
    fireEvent.click(screen.getByTestId('qt-interval-preview'));
    expect((await lastRequest('quality_test_preview')).galvo?.pulse_width_ns).toBe(500);
  });

  it('checks a fixed width against the highest frequency in either sweep direction', () => {
    setupFastMopa();
    render(<MaterialTestDialog onClose={vi.fn()} />);
    const width = screen.getByLabelText('Q-Pulse Width (ns)') as HTMLInputElement;
    const preview = screen.getByTestId('qt-material-preview') as HTMLButtonElement;
    enterValue(width, '500');
    chooseByTestId('qt-material-x_axis-param', 'frequency');
    expect(width.max).toBe('249');
    expect(width.getAttribute('aria-invalid')).toBe('true');
    expect(preview.disabled).toBe(true);
    enterValue(screen.getByLabelText('Max'), '1000');
    expect(preview.disabled).toBe(false);
    enterValue(screen.getByLabelText('Min'), '2000');
    expect(width.max).toBe('499');
    expect(preview.disabled).toBe(true);
    enterValue(width, '499');
    expect(preview.disabled).toBe(false);
    enterValue(screen.getByLabelText('Min'), '4000');
    chooseByTestId('qt-material-x_axis-param', 'power');
    expect(preview.disabled).toBe(false);
  });

  it('keeps fine galvo fill intervals in the base pen and the axis range', async () => {
    seedActiveProfile(galvoProfile('bsl'));
    setupInvokeRouter({ quality_test_preview: makePreviewResponse() });
    render(<MaterialTestDialog onClose={vi.fn()} />);
    const base = screen.getByLabelText('Base interval (mm)');
    fireEvent.change(base, { target: { value: '0.0030' } });
    fireEvent.blur(base);
    expect((base as HTMLInputElement).valueAsNumber).toBe(0.003);
    chooseByTestId('qt-material-x_axis-param', 'interval');
    const low = screen.getByLabelText(/^Min \(mm\)$/);
    fireEvent.change(low, { target: { value: '0' } });
    fireEvent.change(low, { target: { value: '0.0039' } });
    fireEvent.blur(low);
    expect((low as HTMLInputElement).value).toBe('0.0039');
    fireEvent.click(screen.getByTestId('qt-material-preview'));
    const request = await lastRequest('quality_test_preview');
    expect(request.sample_entry.raster_settings).toMatchObject({ line_interval_mm: 0.003, dpi: 8467 });
    expect(request.x_axis).toMatchObject({ param: 'interval', min: 0.0039 });
  });

  it('preserves sub-hundredth intervals in a galvo Interval Test', async () => {
    seedActiveProfile(galvoProfile('bsl'));
    setupInvokeRouter({ quality_test_preview: makePreviewResponse() });
    render(<IntervalTestDialog onClose={vi.fn()} />);
    const low = screen.getByLabelText(/^Min interval/i);
    fireEvent.change(low, { target: { value: '0.003' } });
    fireEvent.blur(low);
    expect((low as HTMLInputElement).value).toBe('0.003');
    fireEvent.click(screen.getByTestId('qt-interval-preview'));
    const request = await lastRequest('quality_test_preview');
    expect(request.interval_min_mm).toBe(0.003);
  });

  it('fits the default grid to a 70 mm UV lens and keeps screen preview available', async () => {
    const profile = galvoProfile('bsl');
    const galvo = profile.galvo!;
    galvo.field_width_mm = galvo.field_height_mm = 70;
    galvo.sources[0].kind = 'uv';
    seedActiveProfile(profile);
    setupInvokeRouter({ quality_test_preview: makePreviewResponse() });
    render(<MaterialTestDialog onClose={vi.fn()} />);
    expect((screen.getByTestId('qt-material-frame') as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText(/UV framing is disabled/)).toBeTruthy();
    fireEvent.click(screen.getByTestId('qt-material-preview'));
    const request = await lastRequest('quality_test_preview');
    expect(request).toMatchObject({ cell_w_mm: 6, cell_h_mm: 6, cell_spacing_mm: 2 });
  });

  it('starts a never-used galvo test from galvo speeds', async () => {
    seedActiveProfile(galvoProfile());
    setupInvokeRouter({ quality_test_preview: makePreviewResponse() });
    render(<MaterialTestDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('qt-material-preview'));
    const request = await lastRequest('quality_test_preview');
    expect(request.y_axis).toMatchObject({ param: 'speed', min: 30000, max: 180000 });
    expect(request.x_axis).toMatchObject({ param: 'power', min: 10, max: 100 });
  });

  it('blocks an invalid typed frequency until the field is corrected', () => {
    seedActiveProfile(galvoProfile());
    setupInvokeRouter();
    render(<MaterialTestDialog onClose={vi.fn()} />);
    chooseByTestId('qt-material-x_axis-param', 'frequency');
    const minimum = screen.getAllByDisplayValue('20')[0] as HTMLInputElement;
    fireEvent.change(minimum, { target: { value: '2' } });
    expect((screen.getByTestId('qt-material-preview') as HTMLButtonElement).disabled).toBe(true);
    fireEvent.blur(minimum);
    expect(minimum.value).toBe('20');
    expect((screen.getByTestId('qt-material-preview') as HTMLButtonElement).disabled).toBe(false);
    expect(axisOptions('x_axis').find((o) => o.value === 'speed')?.disabled).toBe(true);
  });

  it('sends the chosen source and a frequency side inside its range', async () => {
    seedActiveProfile(galvoProfile());
    setupInvokeRouter({ quality_test_preview: makePreviewResponse() });
    render(<MaterialTestDialog onClose={vi.fn()} />);

    chooseByTestId('qt-material-x_axis-param', 'frequency');
    fireEvent.click(screen.getByTestId('qt-material-preview'));
    let request = await lastRequest('quality_test_preview');
    expect(request.x_axis).toMatchObject({ param: 'frequency', min: 20, max: 100 });

    // The diode has its own range and no choice of pulse widths.
    chooseOptionByValueSync('Galvo source', 'diode');
    expect(axisOptions('y_axis').find((o) => o.value === 'pulse_width')?.disabled).toBe(true);
    fireEvent.click(screen.getByTestId('qt-material-preview'));
    request = await lastRequest('quality_test_preview');
    expect(request.sample_entry.galvo).toMatchObject({ source_id: 'diode' });
    expect(request.x_axis).toMatchObject({ param: 'frequency', min: 1, max: 5 });
  });

  it('turns a Pulse width side into Power when the new source has one width', async () => {
    seedActiveProfile(galvoProfile());
    setupInvokeRouter({ quality_test_preview: makePreviewResponse() });
    render(<MaterialTestDialog onClose={vi.fn()} />);
    chooseByTestId('qt-material-x_axis-param', 'pulse_width');
    fireEvent.click(screen.getByTestId('qt-material-preview'));
    expect((await lastRequest('quality_test_preview')).x_axis).toMatchObject({
      param: 'pulse_width',
      count: 3,
      min: 100,
      max: 350,
    });
    chooseOptionByValueSync('Galvo source', 'diode');
    expect(valueByTestId('qt-material-x_axis-param')).toBe(
      'power',
    );
    expect(valueByTestId('qt-material-y_axis-param')).toBe('speed');
  });

  it('frames on the laser with its positioning light until told to finish', async () => {
    seedActiveProfile(galvoProfile('bsl'));
    let finishFraming: () => void = () => {};
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_material_presets') return [];
      if (cmd === 'quality_test_bsl_frame') {
        return new Promise<void>((resolve) => {
          finishFraming = resolve;
        });
      }
      return null;
    });
    render(<MaterialTestDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('qt-material-frame'));
    await waitFor(() => expect(screen.getByTestId('qt-material-finish-frame')).toBeDefined());
    expect(mockInvoke.mock.calls.some((c) => c[0] === 'quality_test_frame')).toBe(false);
    expect((screen.getByTestId('qt-material-start') as HTMLButtonElement).disabled).toBe(true);

    expect((screen.getByTestId('qt-material-preview') as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByTestId('qt-material-finish-frame'));
    fireEvent.click(screen.getByTestId('qt-material-finish-frame'));
    expect(mockInvoke.mock.calls.filter((c) => c[0] === 'emergency_stop')).toHaveLength(1);
    await waitFor(() =>
      expect(mockInvoke.mock.calls.some((c) => c[0] === 'emergency_stop')).toBe(true),
    );
    await act(async () => finishFraming());
    await waitFor(() => expect(screen.getByTestId('qt-material-frame')).toBeDefined());
  });

  it('shows a refused start in the machine\'s own words', async () => {
    seedActiveProfile(galvoProfile());
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_material_presets') return [];
      if (cmd === 'quality_test_start') {
        throw { kind: 'refused', message: 'Close the door before engraving.' };
      }
      return null;
    });
    render(<MaterialTestDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('qt-material-start'));
    await waitFor(() =>
      expect(screen.getByRole('alert').textContent).toBe('Close the door before engraving.'),
    );
  });

  it('sends the Interval Test source to a galvo laser', async () => {
    seedActiveProfile(galvoProfile());
    setupInvokeRouter({ quality_test_preview: makePreviewResponse() });
    render(<IntervalTestDialog onClose={vi.fn()} />);
    chooseOptionByValueSync('Galvo source', 'diode');
    fireEvent.click(screen.getByTestId('qt-interval-preview'));
    const request = await lastRequest('quality_test_preview');
    expect(request.galvo).toMatchObject({ source_id: 'diode' });
    expect(request.speed_mm_min).toBe(60000);
  });

  it('hides galvo preset chips on non-galvo profiles and gates MOPA Color Grid to adjustable-pulse sources', () => {
    seedActiveProfile(makeProfile());
    setupInvokeRouter();
    const gantry = render(<MaterialTestDialog onClose={vi.fn()} />);
    expect(screen.queryByTestId('qt-material-galvo-presets')).toBeNull();
    expect(screen.queryByTestId('qt-material-preset-mopa-color')).toBeNull();
    expect(screen.queryByTestId('qt-material-preset-freq-speed')).toBeNull();
    gantry.unmount();

    seedActiveProfile(galvoProfile());
    render(<MaterialTestDialog onClose={vi.fn()} />);
    expect(screen.getByTestId('qt-material-galvo-presets')).toBeDefined();
    expect(screen.getByTestId('qt-material-preset-mopa-color')).toBeDefined();
    expect(screen.getByTestId('qt-material-preset-freq-speed')).toBeDefined();

    // Switching to the diode source (single pulse width) hides MOPA Color Grid but keeps Frequency × Speed.
    chooseOptionByValueSync('Galvo source', 'diode');
    expect(screen.queryByTestId('qt-material-preset-mopa-color')).toBeNull();
    expect(screen.getByTestId('qt-material-preset-freq-speed')).toBeDefined();
  });

  it('applies 1-click MOPA Color Grid (Frequency × Q-Pulse) and Frequency × Speed presets cleanly', async () => {
    const profile = g3Profile();
    profile.galvo!.sources[0].frequency_khz_max = 4000;
    profile.galvo!.sources[0].g3_pen_pulses!.pulse_width_us = 0.2;
    seedActiveProfile(profile);
    setupInvokeRouter({ quality_test_preview: makePreviewResponse() });
    render(<MaterialTestDialog onClose={vi.fn()} />);

    fireEvent.click(screen.getByTestId('qt-material-preset-mopa-color'));
    expect(screen.getByTestId('qt-material-preset-mopa-color').getAttribute('aria-pressed')).toBe('true');
    expect((screen.getByTestId('qt-material-preview') as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(screen.getByTestId('qt-material-preview'));
    const mopaReq = await lastRequest('quality_test_preview');
    expect(mopaReq.x_axis).toMatchObject({ param: 'frequency', count: 5, min: 200, max: 1000 });
    expect(mopaReq.y_axis).toMatchObject({ param: 'pulse_width', count: 5, min: 4, max: 200 });
    expect(mopaReq.cell_w_mm).toBe(5);
    expect(mopaReq.cell_h_mm).toBe(5);
    expect(mopaReq.cell_spacing_mm).toBe(2);
    expect(mopaReq.sample_entry.raster_settings).toMatchObject({ line_interval_mm: 0.005 });

    fireEvent.click(screen.getByTestId('qt-material-preset-freq-speed'));
    expect(screen.getByTestId('qt-material-preset-freq-speed').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('qt-material-preset-mopa-color').getAttribute('aria-pressed')).toBe('false');
    expect((screen.getByTestId('qt-material-preview') as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(screen.getByTestId('qt-material-preview'));
    const freqSpeedReq = await lastRequest('quality_test_preview');
    expect(freqSpeedReq.x_axis).toMatchObject({ param: 'frequency', count: 5, min: 20, max: 1000 });
    expect(freqSpeedReq.y_axis).toMatchObject({ param: 'speed', count: 5, min: 30000, max: 180000 });
  });
});

describe('two-column field grid', () => {
  it('lets cells and their label text shrink so a long label cannot cover the next field', async () => {
    const { QUALITY_TEST_FIELD_GRID } = await import('../QualityTestShell');
    const classes = QUALITY_TEST_FIELD_GRID.split(' ');
    expect(classes).toContain('grid-cols-2');
    expect(classes).toContain('[&>*]:min-w-0');
    expect(classes).toContain('[&>*>span:first-child]:min-w-0');
    expect(classes).toContain('[&>*>span:first-child]:shrink');
  });
});

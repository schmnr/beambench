/**
 * Test dialogs parity: the Material, Focus and Interval tests (and the shared
 * shell, cell picker and preset picker they use) must keep every control,
 * message and gate through the stage 4 restyle, and, above all, generate the
 * same job for the same inputs: these grids are burned on real material, so
 * every request is pinned to an exact snapshot.
 *
 * Queries use role and accessible name, label, text or test id, never
 * classes. The five selects that were native before the restyle (preset
 * picker, recipe, both axis params, operation, and the pulse-width choices)
 * are the shared Select now, read and set through `pick`/`valueOf`/`optionsOf`.
 *
 * Dismissal, as recorded before the restyle (all three dialogs):
 *   Escape closes, a backdrop click does nothing, Close closes.
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react';

import { renderDialog } from '../../../test-utils/renderDialog';
import { makeAppSettings, makeLayer, makeRasterSettings } from '../../../test-utils/projectFixtures';
import { FocusTestDialog } from '../FocusTestDialog';
import { IntervalTestDialog } from '../IntervalTestDialog';
import { MaterialTestDialog } from '../MaterialTestDialog';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useAppStore } from '../../../stores/appStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import {
  DEFAULT_QUALITY_TEST_SETTINGS,
  type MachineProfile,
  type QualityTestRequest,
} from '../../../types/machine';

const mockInvoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ Channel: class {}, invoke: (...args: unknown[]) => mockInvoke(...args) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn(), save: vi.fn() }));

// The preview window draws on a canvas; a stub records what the shell hands it.
const previewWindowProps = vi.fn();
vi.mock('../PreviewWindow', () => ({
  PreviewWindow: (props: { layers: { id: string; color_tag: string }[]; onClose: () => void }) => {
    previewWindowProps(props);
    return (
      <div data-testid="preview-window-stub">
        <button type="button" onClick={props.onClose}>close preview stub</button>
      </div>
    );
  },
}));

type Kind = 'material' | 'focus' | 'interval';
const DIALOGS = { material: MaterialTestDialog, focus: FocusTestDialog, interval: IntervalTestDialog };
const TITLES = { material: 'Material Test', focus: 'Focus Test', interval: 'Interval Test' };
const KINDS: Kind[] = ['material', 'focus', 'interval'];

const initial = {
  project: useProjectStore.getState(),
  app: useAppStore.getState(),
  notifications: useNotificationStore.getState(),
};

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
    supports_z_moves: true,
    z_move_feed_mm_min: 300,
    quality_test_settings: DEFAULT_QUALITY_TEST_SETTINGS,
    ...overrides,
  };
}

function galvoProfile(overrides: Partial<MachineProfile> = {}): MachineProfile {
  return makeProfile({
    firmware_type: 'jcz',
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
    ...overrides,
  });
}

function seed(profile: MachineProfile | null, { height = 5 as number | null } = {}) {
  useMachineStore.setState({
    profiles: profile ? [profile] : [],
    activeProfileId: profile?.id ?? null,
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
      material_height_mm: height,
    } as never,
  });
}

function setUnits(display_unit: 'mm' | 'inches', speed_time_unit: 'minutes' | 'seconds') {
  useAppStore.setState({ settings: makeAppSettings({ display_unit, speed_time_unit }) });
}

function makePreviewResponse(extra: Record<string, unknown> = {}) {
  return {
    preview: {
      plan_id: 'plan',
      revision_hash: 'r',
      bounds: { min: { x: 0, y: 0 }, max: { x: 50, y: 50 } },
      layers: [],
      travel_moves: [],
      failed_entries: [],
      frame: null,
      stats: {
        segment_count: 25,
        total_distance_mm: 100.04,
        travel_distance_mm: 10,
        burn_distance_mm: 90,
        estimated_duration_secs: 5.25,
        raster_line_count: 0,
      },
      warnings: [],
    },
    warnings: [],
    ...extra,
  };
}

function route(overrides: Record<string, unknown> = {}) {
  mockInvoke.mockImplementation(async (cmd: string, args?: unknown) => {
    if (cmd in overrides) {
      const value = overrides[cmd];
      return typeof value === 'function' ? (value as (a: unknown) => unknown)(args) : value;
    }
    if (cmd === 'get_material_presets') return [];
    if (cmd === 'save_machine_profile') return (args as { profile?: MachineProfile }).profile;
    if (cmd === 'get_machine_profiles') return useMachineStore.getState().profiles;
    if (cmd === 'get_app_settings') return { active_profile_id: useMachineStore.getState().activeProfileId };
    return null;
  });
}

async function mount(kind: Kind, onClose = vi.fn()) {
  const Dialog = DIALOGS[kind];
  const result = renderDialog(<Dialog onClose={onClose} />);
  // Let the preset picker's preset list settle.
  await act(async () => {});
  return { ...result, onClose };
}

async function lastRequest(command: string): Promise<QualityTestRequest & Record<string, unknown>> {
  let request: unknown;
  await waitFor(() => {
    const call = mockInvoke.mock.calls.filter((c) => c[0] === command).slice(-1)[0];
    expect(call).toBeTruthy();
    request = (call?.[1] as { request: unknown }).request;
  });
  return request as QualityTestRequest & Record<string, unknown>;
}

async function preview(kind: Kind) {
  const before = mockInvoke.mock.calls.filter((c) => c[0] === 'quality_test_preview').length;
  fireEvent.click(screen.getByTestId(`qt-${kind}-preview`));
  await waitFor(() =>
    expect(mockInvoke.mock.calls.filter((c) => c[0] === 'quality_test_preview').length).toBe(before + 1),
  );
  await act(async () => {});
  return lastRequest('quality_test_preview');
}

const button = (name: string | RegExp) => screen.getByRole('button', { name });
const spin = (name: string | RegExp, index = 0) => screen.getAllByRole('spinbutton', { name })[index];
const type = (name: string | RegExp, value: string, index = 0) =>
  fireEvent.change(spin(name, index), { target: { value } });
const typeAndLeave = (name: string | RegExp, value: string) => {
  const field = spin(name);
  fireEvent.change(field, { target: { value } });
  fireEvent.blur(field);
};

// ---- select helpers for the shared Select, addressed by its trigger ----

function openList(el: HTMLElement): HTMLElement {
  fireEvent.click(el);
  return screen.getByRole('listbox');
}

function closeList(el: HTMLElement) {
  fireEvent.keyDown(el, { key: 'Escape' });
}

function valueOf(el: HTMLElement): string {
  const list = openList(el);
  const value = list.querySelector('[role="option"][aria-selected="true"]')?.getAttribute('data-value') ?? '';
  closeList(el);
  return value;
}

function optionsOf(el: HTMLElement): { value: string; label: string; disabled: boolean }[] {
  const list = openList(el);
  const options = within(list).getAllByRole('option').map((o) => ({
    value: o.getAttribute('data-value') ?? '',
    label: o.textContent ?? '',
    disabled: o.getAttribute('aria-disabled') === 'true',
  }));
  closeList(el);
  return options;
}

function pick(el: HTMLElement, value: string) {
  const list = openList(el);
  const option = list.querySelector<HTMLElement>(`[role="option"][data-value="${value}"]`);
  if (!option) throw new Error(`No option "${value}"`);
  fireEvent.click(option);
}

/** The pulse-width choice lists of the axis blocks, labelled Min and Max. */
function choiceSelects(label: 'Min' | 'Max'): HTMLElement[] {
  return screen.getAllByRole('combobox', { name: label });
}

const testId = (id: string) => screen.getByTestId(id);

beforeEach(() => {
  mockInvoke.mockReset();
  route();
  previewWindowProps.mockReset();
  vi.spyOn(crypto, 'randomUUID').mockReturnValue('00000000-0000-4000-8000-000000000000');
});

afterEach(() => {
  cleanup();
  useMachineStore.setState({
    profiles: [],
    capabilities: null,
    activeProfileId: null,
    jobProgress: null,
    sessionState: 'disconnected',
    machineStatus: null,
  });
  useProjectStore.setState(initial.project, true);
  useAppStore.setState(initial.app, true);
  useNotificationStore.setState(initial.notifications, true);
  vi.restoreAllMocks();
});

// ---------------------------------------------------------------------------
// Shell: frame, dismissal, footer and gates
// ---------------------------------------------------------------------------

describe.each(KINDS)('%s test shell', (kind) => {
  it('sits in the shared frame, named by its title, with drag and resize handles', async () => {
    seed(makeProfile());
    const { dialog } = await mount(kind);
    expect(screen.getByRole('dialog', { name: TITLES[kind] })).toBe(dialog());
    expect(dialog()).toHaveAttribute('data-testid', `qt-${kind}-dialog`);
    expect(testId(`qt-${kind}-dialog-drag-handle`)).toBeInTheDocument();
    expect(testId(`qt-${kind}-dialog-resize-se`)).toBeInTheDocument();
  });

  it('closes on Escape and on Close, never on a backdrop click', async () => {
    seed(makeProfile());
    const { onClose } = await mount(kind);
    fireEvent.click(testId(`qt-${kind}-dialog-backdrop`));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.keyDown(document.activeElement ?? document.body, { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.click(button('Close'));
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it('offers Preview, Save G-code, Frame and Start on a gantry laser, all enabled when ready', async () => {
    seed(makeProfile());
    await mount(kind);
    for (const [id, name] of [
      ['preview', 'Preview'],
      ['save', 'Save G-code'],
      ['frame', 'Frame'],
      ['start', 'Start'],
    ] as const) {
      const control = testId(`qt-${kind}-${id}`);
      expect(control).toHaveAccessibleName(name);
      expect(control).toBeEnabled();
    }
    expect(screen.queryByTestId(`qt-${kind}-create-canvas`)).toBeNull();
    expect(screen.queryByTestId(`qt-${kind}-live-gate`)).toBeNull();
    expect(screen.queryByTestId(`qt-${kind}-pause`)).toBeNull();
    expect(screen.queryByTestId(`qt-${kind}-stop`)).toBeNull();
  });

  it('drops Save G-code on a galvo laser', async () => {
    seed(galvoProfile());
    await mount(kind);
    expect(screen.queryByTestId(`qt-${kind}-save`)).toBeNull();
    expect(testId(`qt-${kind}-preview`)).toBeEnabled();
    expect(testId(`qt-${kind}-frame`)).toHaveAccessibleName('Frame');
    expect(testId(`qt-${kind}-start`)).toHaveAccessibleName('Start');
    if (kind === 'focus') {
      expect(testId(`qt-${kind}-frame`)).toBeDisabled();
      expect(testId(`qt-${kind}-start`)).toBeDisabled();
      expect(testId('qt-focus-live-gate')).toHaveTextContent(
        'Frame and Start are disabled: this machine profile does not advertise Z support',
      );
    } else {
      expect(testId(`qt-${kind}-frame`)).toBeEnabled();
      expect(testId(`qt-${kind}-start`)).toBeEnabled();
    }
  });

  it('disables Frame and Start while disconnected and says why', async () => {
    seed(makeProfile());
    useMachineStore.setState({ sessionState: 'disconnected' });
    await mount(kind);
    expect(testId(`qt-${kind}-frame`)).toBeDisabled();
    expect(testId(`qt-${kind}-start`)).toBeDisabled();
    expect(testId(`qt-${kind}-preview`)).toBeEnabled();
    expect(testId(`qt-${kind}-save`)).toBeEnabled();
    expect(testId(`qt-${kind}-live-gate`)).toHaveTextContent(
      'Frame and Start are disabled: The machine must be connected and ready to run this test.',
    );
  });

  it('warns when no machine profile is active', async () => {
    seed(null);
    await mount(kind);
    expect(
      screen.getByText("No active machine profile selected. Settings won't persist between sessions."),
    ).toBeInTheDocument();
    expect(testId(`qt-${kind}-frame`)).toBeDisabled();
    expect(testId(`qt-${kind}-start`)).toBeDisabled();
  });

  it('shows the footprint line after Preview and opens the preview window', async () => {
    seed(makeProfile());
    route({ quality_test_preview: makePreviewResponse() });
    await mount(kind);
    expect(screen.queryByTestId(`qt-${kind}-preview-stats`)).toBeNull();
    await preview(kind);
    expect(testId(`qt-${kind}-preview-stats`)).toHaveTextContent('Preview: 25 segments, 100.0 mm, 5.3 s.');
    expect(screen.getByTestId('preview-window-stub')).toBeInTheDocument();
    fireEvent.click(button('close preview stub'));
    expect(screen.queryByTestId('preview-window-stub')).toBeNull();
    const open = testId(`qt-${kind}-show-preview`);
    expect(open).toBe(button('Open preview window'));
    fireEvent.click(open);
    expect(screen.getByTestId('preview-window-stub')).toBeInTheDocument();
  });

  it('shows a refused or impossible grid as an alert', async () => {
    seed(makeProfile());
    route({
      quality_test_preview: () => {
        throw { kind: 'bounds_exceeded', bbox_w_mm: 300, bbox_h_mm: 250.04, bed_w_mm: 200, bed_h_mm: 200 };
      },
    });
    await mount(kind);
    fireEvent.click(testId(`qt-${kind}-preview`));
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Cannot run: generated geometry (300.0×250.0 mm) exceeds bed (200.0×200.0 mm).',
    );
    expect(testId(`qt-${kind}-preview`)).toBeEnabled();
  });

  it('blocks Frame and Start for a grid larger than the bed, keeping Preview', async () => {
    seed(makeProfile());
    route({
      quality_test_preview: makePreviewResponse({
        warnings: [
          { kind: 'bounds_exceeded', bbox_w_mm: 300, bbox_h_mm: 250, bed_w_mm: 200, bed_h_mm: 200 },
          { kind: 'font_fallback', requested_family: 'Nope' },
        ],
      }),
    });
    await mount(kind);
    await preview(kind);
    expect(screen.getByText('Generated geometry (300.0×250.0 mm) exceeds bed (200.0×200.0 mm).')).toBeInTheDocument();
    expect(screen.getByText('Font "Nope" not found. Using the bundled fallback for labels.')).toBeInTheDocument();
    expect(testId(`qt-${kind}-frame`)).toBeDisabled();
    expect(testId(`qt-${kind}-start`)).toBeDisabled();
    expect(testId(`qt-${kind}-preview`)).toBeEnabled();
  });

  it('runs Start, Pause, Resume and Stop with the same request as Preview', async () => {
    seed(makeProfile());
    useMachineStore.setState({ capabilities: { can_pause_resume: true } as never });
    route({
      quality_test_preview: makePreviewResponse(),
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
    await mount(kind);
    const previewed = await preview(kind);
    fireEvent.click(testId(`qt-${kind}-start`));
    expect(await lastRequest('quality_test_start')).toEqual(previewed);
    await waitFor(() => expect(testId(`qt-${kind}-pause`)).toHaveAccessibleName('Pause'));
    expect(testId(`qt-${kind}-stop`)).toHaveAccessibleName('Stop');
    expect(screen.queryByTestId(`qt-${kind}-start`)).toBeNull();
    fireEvent.click(testId(`qt-${kind}-pause`));
    await waitFor(() => expect(testId(`qt-${kind}-resume`)).toHaveAccessibleName('Resume'));
    fireEvent.click(testId(`qt-${kind}-resume`));
    await waitFor(() => expect(testId(`qt-${kind}-pause`)).toBeInTheDocument());
    fireEvent.click(testId(`qt-${kind}-stop`));
    await waitFor(() => expect(testId(`qt-${kind}-start`)).toBeInTheDocument());
    expect(mockInvoke.mock.calls.map((c) => c[0])).toEqual(
      expect.arrayContaining(['pause_job', 'resume_job', 'cancel_job']),
    );
  });

  it('frames and saves G-code with the same request as Preview', async () => {
    seed(makeProfile());
    const { save } = await import('@tauri-apps/plugin-dialog');
    (save as unknown as { mockResolvedValueOnce: (v: unknown) => void }).mockResolvedValueOnce('/tmp/qt.gcode');
    route({
      quality_test_preview: makePreviewResponse(),
      quality_test_export_gcode: { path: '/tmp/qt.gcode', warnings: [] },
    });
    await mount(kind);
    const previewed = await preview(kind);
    fireEvent.click(testId(`qt-${kind}-frame`));
    expect(await lastRequest('quality_test_frame')).toEqual(previewed);
    await act(async () => {});
    fireEvent.click(testId(`qt-${kind}-save`));
    expect(await lastRequest('quality_test_export_gcode')).toEqual(previewed);
    await act(async () => {});
  });
});

// ---------------------------------------------------------------------------
// Preview grid colours
// ---------------------------------------------------------------------------

describe('preview grid colours', () => {
  const PALETTE = ['#ff6b6b', '#4dabf7', '#69db7c', '#ffd43b', '#9775fa', '#f783ac'];

  it('colours the generated layers from the six-colour cycle', async () => {
    seed(makeProfile());
    const layers = Array.from({ length: 7 }, (_, i) => makeLayer({ id: `l${i}` }));
    route({ quality_test_preview: makePreviewResponse({ layers }) });
    await mount('interval');
    await preview('interval');
    const { layers: shown } = previewWindowProps.mock.calls.slice(-1)[0][0];
    expect(shown.map((l: { id: string }) => l.id)).toEqual(layers.map((l) => l.id));
    expect(shown.map((l: { color_tag: string }) => l.color_tag)).toEqual([...PALETTE, PALETTE[0]]);
  });

  it('builds stand-in layers from the preview when the response has none', async () => {
    seed(makeProfile());
    const response = makePreviewResponse();
    response.preview.layers = [
      { layer_id: 'a', vector_paths: [{ speed_mm_min: 700, power_percent: 30 }], raster_regions: [] },
      { layer_id: 'b', vector_paths: [], raster_regions: [{ speed_mm_min: 900 }] },
    ] as never;
    route({ quality_test_preview: response });
    await mount('focus');
    await preview('focus');
    const { layers: shown } = previewWindowProps.mock.calls.slice(-1)[0][0];
    expect(
      shown.map((l: { id: string; name: string; color_tag: string; entries: { operation: string; speed_mm_min: number; power_percent: number }[] }) => [
        l.id,
        l.name,
        l.color_tag,
        l.entries[0].operation,
        l.entries[0].speed_mm_min,
        l.entries[0].power_percent,
      ]),
    ).toEqual([
      ['a', 'qt/0', PALETTE[0], 'line', 700, 30],
      ['b', 'qt/1', PALETTE[1], 'fill', 900, 50],
    ]);
  });
});

// ---------------------------------------------------------------------------
// Material test
// ---------------------------------------------------------------------------

describe('Material test', () => {
  it('shows both axis blocks with every field and the base settings', async () => {
    seed(makeProfile());
    await mount('material');
    expect(screen.getByText('X axis')).toBeInTheDocument();
    expect(screen.getByText('Y axis')).toBeInTheDocument();
    expect(screen.getAllByRole('combobox', { name: 'Param' }).map((el) => el.dataset.testid)).toEqual([
      'qt-material-x_axis-param',
      'qt-material-y_axis-param',
    ]);
    expect(screen.getAllByRole('spinbutton', { name: 'Count' })).toHaveLength(2);
    expect(spin('Count', 0)).toHaveValue(5);
    expect(spin('Count', 1)).toHaveValue(5);
    expect(spin('Min')).toHaveValue(10);
    expect(spin('Max')).toHaveValue(100);
    expect(spin('Min (mm/min)')).toHaveValue(300);
    expect(spin('Max (mm/min)')).toHaveValue(3000);
    expect(spin('Count', 0)).toHaveAttribute('min', '1');
    expect(spin('Count', 0)).toHaveAttribute('max', '10');
    expect(spin('Min')).toHaveAttribute('step', '5');
    expect(spin('Min')).toHaveAttribute('max', '100');
    for (const name of [
      'Base speed (mm/min)',
      'Base power (%)',
      'Base passes',
      'Base interval (mm)',
      'Scan Angle (°)',
      'Cell W (mm)',
      'Cell H (mm)',
      'Cell spacing (mm)',
      'Text speed (mm/min)',
      'Text power (%)',
      'Border speed (mm/min)',
      'Border power (%)',
    ]) {
      expect(spin(name), name).toBeInTheDocument();
    }
    expect(screen.getByRole('checkbox', { name: 'Text labels' })).toBeChecked();
    expect(screen.getByRole('checkbox', { name: 'Border' })).toBeChecked();
    expect(screen.getByRole('checkbox', { name: 'Use absolute center' })).not.toBeChecked();
    expect(screen.queryByRole('spinbutton', { name: 'Center X (mm)' })).toBeNull();
    expect(screen.queryByTestId('qt-material-galvo')).toBeNull();
  });

  it('lists the axis params, disabling the one the other side uses', async () => {
    seed(makeProfile());
    await mount('material');
    expect(optionsOf(testId('qt-material-x_axis-param'))).toEqual([
      { value: 'speed', label: 'Speed', disabled: true },
      { value: 'power', label: 'Power', disabled: false },
      { value: 'interval', label: 'Interval', disabled: false },
      { value: 'passes', label: 'Passes', disabled: false },
    ]);
    expect(valueOf(testId('qt-material-x_axis-param'))).toBe('power');
    expect(valueOf(testId('qt-material-y_axis-param'))).toBe('speed');
    expect(optionsOf(testId('qt-material-y_axis-param')).find((o) => o.value === 'power')?.disabled).toBe(true);
  });

  it('lists the five operations and the recipe choices', async () => {
    seed(
      makeProfile({
        quality_test_settings: {
          ...DEFAULT_QUALITY_TEST_SETTINGS,
          material_recipes: [{ id: 'r1', name: 'Ply', settings: DEFAULT_QUALITY_TEST_SETTINGS.material }],
        },
      }),
    );
    await mount('material');
    expect(optionsOf(testId('qt-material-operation'))).toEqual([
      { value: 'fill', label: 'Fill', disabled: false },
      { value: 'line', label: 'Line', disabled: false },
      { value: 'cut', label: 'Cut', disabled: false },
      { value: 'score', label: 'Score', disabled: false },
      { value: 'offset_fill', label: 'Offset Fill', disabled: false },
    ]);
    expect(valueOf(testId('qt-material-operation'))).toBe('fill');
    expect(screen.getByRole('combobox', { name: 'Operation' })).toBe(testId('qt-material-operation'));
    expect(screen.getByRole('combobox', { name: 'Material Test Recipes' })).toBe(testId('qt-material-recipe-select'));
    expect(optionsOf(testId('qt-material-recipe-select'))).toEqual([
      { value: '', label: 'Custom test recipe', disabled: false },
      { value: 'r1', label: 'Ply', disabled: false },
    ]);
    expect(testId('qt-material-recipe-load')).toBeDisabled();
    expect(testId('qt-material-recipe-delete')).toBeDisabled();
    pick(testId('qt-material-recipe-select'), 'r1');
    expect(testId('qt-material-recipe-load')).toBeEnabled();
    expect(testId('qt-material-recipe-delete')).toBeEnabled();
    expect(testId('qt-material-recipe-name')).toHaveValue('Ply');
    expect(testId('qt-material-recipe-name')).toHaveAttribute('placeholder', 'Recipe name');
    expect(screen.getByRole('textbox', { name: 'Recipe name' })).toBe(testId('qt-material-recipe-name'));
    expect(testId('qt-material-recipe-load')).toHaveAccessibleName('Load');
    expect(testId('qt-material-recipe-delete')).toHaveAccessibleName('Delete');
    expect(testId('qt-material-recipe-save')).toHaveAccessibleName('Save Recipe');
    expect(testId('qt-material-recipe-import')).toHaveAccessibleName('Import');
    expect(testId('qt-material-recipe-export')).toHaveAccessibleName('Export');
  });

  it('saves a recipe with exactly the current settings', async () => {
    seed(makeProfile());
    await mount('material');
    fireEvent.change(testId('qt-material-recipe-name'), { target: { value: 'Grid A' } });
    fireEvent.click(testId('qt-material-recipe-save'));
    await waitFor(() => expect(mockInvoke.mock.calls.some((c) => c[0] === 'save_machine_profile')).toBe(true));
    const saved = (mockInvoke.mock.calls.filter((c) => c[0] === 'save_machine_profile').slice(-1)[0][1] as {
      profile: MachineProfile;
    }).profile.quality_test_settings;
    expect(saved?.active_material_recipe_id).toBe('00000000-0000-4000-8000-000000000000');
    expect(saved?.material_recipes?.[0]?.name).toBe('Grid A');
    expect(saved?.material_recipes?.[0]?.settings).toEqual(saved?.material);
    await act(async () => {});
  });

  it('turns an Interval side into Power for a vector operation and says so', async () => {
    seed(makeProfile());
    await mount('material');
    pick(testId('qt-material-x_axis-param'), 'interval');
    // The field's name follows its label, unit included.
    expect(screen.getByText('Min (mm)')).toBeInTheDocument();
    expect(spin('Min (mm)')).toHaveValue(0.05);
    pick(testId('qt-material-operation'), 'line');
    expect(testId('qt-material-axis-message')).toHaveTextContent('Vector operations use Power instead of Interval.');
    expect(valueOf(testId('qt-material-x_axis-param'))).toBe('power');
    expect(optionsOf(testId('qt-material-y_axis-param')).find((o) => o.value === 'interval')?.disabled).toBe(true);
    expect(screen.queryByRole('spinbutton', { name: 'Base interval (mm)' })).toBeNull();
    expect(screen.queryByRole('combobox', { name: 'Fill angles' })).toBeNull();
  });

  it('embeds Fill angles for a fill and sends the chosen angles', async () => {
    seed(makeProfile());
    route({ quality_test_preview: makePreviewResponse() });
    await mount('material');
    const angles = screen.getByRole('combobox', { name: 'Fill angles' });
    expect(angles).toHaveTextContent('Single angle');
    fireEvent.click(angles);
    fireEvent.click(within(screen.getByRole('listbox')).getByRole('option', { name: 'Multiple angles' }));
    expect(spin('Angle count')).toHaveValue(3);
    expect(screen.getByText(/Total sweeps 3/)).toBeInTheDocument();
    const request = await preview('material');
    expect((request.sample_entry as { raster_settings: unknown }).raster_settings).toMatchObject({ angle_passes: 3, angle_increment_deg: 60, crosshatch: false });
  });

  it('sends the default grid exactly', async () => {
    seed(makeProfile());
    route({ quality_test_preview: makePreviewResponse() });
    await mount('material');
    expect(await preview('material')).toMatchInlineSnapshot(`
      {
        "absolute_center_enabled": false,
        "border_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000003",
          "operation": "line",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 50,
          "raster_settings": null,
          "speed_mm_min": 1000,
          "vector_settings": {
            "dot_mode_enabled": false,
            "dot_spacing_mm": 0.5,
            "dot_time_ms": 1,
            "end_pause_ms": 0,
            "kerf_offset_mm": 0,
            "lead_in_angle_deg": 45,
            "lead_in_arc": false,
            "lead_in_enabled": false,
            "lead_in_length_mm": 0,
            "lead_out_angle_deg": 45,
            "lead_out_enabled": false,
            "lead_out_length_mm": 0,
            "offset_fill_grouping_mode": "all_shapes_at_once",
            "offset_outward": false,
            "offset_overlap_mm": 0,
            "overcut_mm": 0,
            "passes": 1,
            "perforation_enabled": false,
            "perforation_lengths_mm": {
              "off": 1,
              "on": 1,
            },
            "perforation_off_ms": 60,
            "perforation_on_ms": 60,
            "start_pause_ms": 0,
            "tab_count": 0,
            "tab_width_mm": 3,
          },
          "z_offset_mm": 0,
        },
        "cell_h_mm": 10,
        "cell_spacing_mm": 4,
        "cell_w_mm": 10,
        "enable_border": true,
        "enable_text": true,
        "kind": "material",
        "label_units": undefined,
        "sample_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000001",
          "operation": "fill",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 50,
          "raster_settings": {
            "angle_increment_deg": 90,
            "angle_passes": 1,
            "bidirectional": true,
            "crosshatch": false,
            "dot_width_correction_mm": 0,
            "dpi": 254,
            "flood_fill": false,
            "halftone_angle_deg": 0,
            "halftone_cells_per_inch": 10,
            "invert": false,
            "line_interval_mm": 0.1,
            "mode": "floyd_steinberg",
            "newsprint_angle_deg": 45,
            "newsprint_frequency": 10,
            "overscan_mm": 2.5,
            "pass_through": false,
            "passes": 1,
            "ramp_length_mm": 0,
            "scan_angle": 0,
          },
          "speed_mm_min": 1000,
          "vector_settings": null,
          "z_offset_mm": 0,
        },
        "text_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000002",
          "operation": "line",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 25,
          "raster_settings": null,
          "speed_mm_min": 1000,
          "vector_settings": {
            "dot_mode_enabled": false,
            "dot_spacing_mm": 0.5,
            "dot_time_ms": 1,
            "end_pause_ms": 0,
            "kerf_offset_mm": 0,
            "lead_in_angle_deg": 45,
            "lead_in_arc": false,
            "lead_in_enabled": false,
            "lead_in_length_mm": 0,
            "lead_out_angle_deg": 45,
            "lead_out_enabled": false,
            "lead_out_length_mm": 0,
            "offset_fill_grouping_mode": "all_shapes_at_once",
            "offset_outward": false,
            "offset_overlap_mm": 0,
            "overcut_mm": 0,
            "passes": 1,
            "perforation_enabled": false,
            "perforation_lengths_mm": {
              "off": 1,
              "on": 1,
            },
            "perforation_off_ms": 60,
            "perforation_on_ms": 60,
            "start_pause_ms": 0,
            "tab_count": 0,
            "tab_width_mm": 3,
          },
          "z_offset_mm": 0,
        },
        "x_axis": {
          "count": 5,
          "max": 100,
          "min": 10,
          "param": "power",
        },
        "x_center_mm": 0,
        "y_axis": {
          "count": 5,
          "max": 3000,
          "min": 300,
          "param": "speed",
        },
        "y_center_mm": 0,
      }
    `);
  });

  it('sends every edited field exactly (mm, per minute)', async () => {
    seed(makeProfile());
    route({ quality_test_preview: makePreviewResponse() });
    await mount('material');
    type('Count', '4', 0);
    type('Min', '15');
    type('Max', '90');
    type('Count', '3', 1);
    type('Min (mm/min)', '600');
    type('Max (mm/min)', '2400');
    type('Base speed (mm/min)', '1500');
    type('Base power (%)', '40');
    type('Base passes', '2');
    type('Base interval (mm)', '0.08');
    typeAndLeave('Scan Angle (°)', '45');
    type('Cell W (mm)', '12');
    type('Cell H (mm)', '8');
    type('Cell spacing (mm)', '3');
    type('Text speed (mm/min)', '2000');
    type('Text power (%)', '30');
    type('Border speed (mm/min)', '2500');
    type('Border power (%)', '20');
    fireEvent.click(screen.getByRole('checkbox', { name: 'Use absolute center' }));
    type('Center X (mm)', '50');
    type('Center Y (mm)', '60');
    expect(await preview('material')).toMatchInlineSnapshot(`
      {
        "absolute_center_enabled": true,
        "border_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000003",
          "operation": "line",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 20,
          "raster_settings": null,
          "speed_mm_min": 2500,
          "vector_settings": {
            "dot_mode_enabled": false,
            "dot_spacing_mm": 0.5,
            "dot_time_ms": 1,
            "end_pause_ms": 0,
            "kerf_offset_mm": 0,
            "lead_in_angle_deg": 45,
            "lead_in_arc": false,
            "lead_in_enabled": false,
            "lead_in_length_mm": 0,
            "lead_out_angle_deg": 45,
            "lead_out_enabled": false,
            "lead_out_length_mm": 0,
            "offset_fill_grouping_mode": "all_shapes_at_once",
            "offset_outward": false,
            "offset_overlap_mm": 0,
            "overcut_mm": 0,
            "passes": 1,
            "perforation_enabled": false,
            "perforation_lengths_mm": {
              "off": 1,
              "on": 1,
            },
            "perforation_off_ms": 60,
            "perforation_on_ms": 60,
            "start_pause_ms": 0,
            "tab_count": 0,
            "tab_width_mm": 3,
          },
          "z_offset_mm": 0,
        },
        "cell_h_mm": 8,
        "cell_spacing_mm": 3,
        "cell_w_mm": 12,
        "enable_border": true,
        "enable_text": true,
        "kind": "material",
        "label_units": undefined,
        "sample_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000001",
          "operation": "fill",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 40,
          "raster_settings": {
            "angle_increment_deg": 90,
            "angle_passes": 1,
            "bidirectional": true,
            "crosshatch": false,
            "dot_width_correction_mm": 0,
            "dpi": 318,
            "flood_fill": false,
            "halftone_angle_deg": 0,
            "halftone_cells_per_inch": 10,
            "invert": false,
            "line_interval_mm": 0.08,
            "mode": "floyd_steinberg",
            "newsprint_angle_deg": 45,
            "newsprint_frequency": 10,
            "overscan_mm": 2.5,
            "pass_through": false,
            "passes": 2,
            "ramp_length_mm": 0,
            "scan_angle": 45,
          },
          "speed_mm_min": 1500,
          "vector_settings": null,
          "z_offset_mm": 0,
        },
        "text_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000002",
          "operation": "line",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 30,
          "raster_settings": null,
          "speed_mm_min": 2000,
          "vector_settings": {
            "dot_mode_enabled": false,
            "dot_spacing_mm": 0.5,
            "dot_time_ms": 1,
            "end_pause_ms": 0,
            "kerf_offset_mm": 0,
            "lead_in_angle_deg": 45,
            "lead_in_arc": false,
            "lead_in_enabled": false,
            "lead_in_length_mm": 0,
            "lead_out_angle_deg": 45,
            "lead_out_enabled": false,
            "lead_out_length_mm": 0,
            "offset_fill_grouping_mode": "all_shapes_at_once",
            "offset_outward": false,
            "offset_overlap_mm": 0,
            "overcut_mm": 0,
            "passes": 1,
            "perforation_enabled": false,
            "perforation_lengths_mm": {
              "off": 1,
              "on": 1,
            },
            "perforation_off_ms": 60,
            "perforation_on_ms": 60,
            "start_pause_ms": 0,
            "tab_count": 0,
            "tab_width_mm": 3,
          },
          "z_offset_mm": 0,
        },
        "x_axis": {
          "count": 4,
          "max": 90,
          "min": 15,
          "param": "power",
        },
        "x_center_mm": 50,
        "y_axis": {
          "count": 3,
          "max": 2400,
          "min": 600,
          "param": "speed",
        },
        "y_center_mm": 60,
      }
    `);
  });

  it('sends a passes axis, a vector operation and no labels or border exactly', async () => {
    seed(makeProfile());
    route({ quality_test_preview: makePreviewResponse() });
    await mount('material');
    pick(testId('qt-material-y_axis-param'), 'passes');
    pick(testId('qt-material-operation'), 'cut');
    fireEvent.click(screen.getByRole('checkbox', { name: 'Text labels' }));
    fireEvent.click(screen.getByRole('checkbox', { name: 'Border' }));
    expect(screen.queryByRole('spinbutton', { name: 'Text speed (mm/min)' })).toBeNull();
    expect(screen.queryByRole('spinbutton', { name: 'Border power (%)' })).toBeNull();
    expect(await preview('material')).toMatchInlineSnapshot(`
      {
        "absolute_center_enabled": false,
        "border_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000003",
          "operation": "line",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 50,
          "raster_settings": null,
          "speed_mm_min": 1000,
          "vector_settings": {
            "dot_mode_enabled": false,
            "dot_spacing_mm": 0.5,
            "dot_time_ms": 1,
            "end_pause_ms": 0,
            "kerf_offset_mm": 0,
            "lead_in_angle_deg": 45,
            "lead_in_arc": false,
            "lead_in_enabled": false,
            "lead_in_length_mm": 0,
            "lead_out_angle_deg": 45,
            "lead_out_enabled": false,
            "lead_out_length_mm": 0,
            "offset_fill_grouping_mode": "all_shapes_at_once",
            "offset_outward": false,
            "offset_overlap_mm": 0,
            "overcut_mm": 0,
            "passes": 1,
            "perforation_enabled": false,
            "perforation_lengths_mm": {
              "off": 1,
              "on": 1,
            },
            "perforation_off_ms": 60,
            "perforation_on_ms": 60,
            "start_pause_ms": 0,
            "tab_count": 0,
            "tab_width_mm": 3,
          },
          "z_offset_mm": 0,
        },
        "cell_h_mm": 10,
        "cell_spacing_mm": 4,
        "cell_w_mm": 10,
        "enable_border": false,
        "enable_text": false,
        "kind": "material",
        "label_units": undefined,
        "sample_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000001",
          "operation": "cut",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 50,
          "raster_settings": null,
          "speed_mm_min": 1000,
          "vector_settings": {
            "dot_mode_enabled": false,
            "dot_spacing_mm": 0.5,
            "dot_time_ms": 1,
            "end_pause_ms": 0,
            "kerf_offset_mm": 0,
            "lead_in_angle_deg": 45,
            "lead_in_arc": false,
            "lead_in_enabled": false,
            "lead_in_length_mm": 0,
            "lead_out_angle_deg": 45,
            "lead_out_enabled": false,
            "lead_out_length_mm": 0,
            "offset_fill_grouping_mode": "all_shapes_at_once",
            "offset_outward": false,
            "offset_overlap_mm": 0,
            "overcut_mm": 0,
            "passes": 1,
            "perforation_enabled": false,
            "perforation_lengths_mm": {
              "off": 1,
              "on": 1,
            },
            "perforation_off_ms": 60,
            "perforation_on_ms": 60,
            "start_pause_ms": 0,
            "tab_count": 0,
            "tab_width_mm": 3,
          },
          "z_offset_mm": 0,
        },
        "text_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000002",
          "operation": "line",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 25,
          "raster_settings": null,
          "speed_mm_min": 1000,
          "vector_settings": {
            "dot_mode_enabled": false,
            "dot_spacing_mm": 0.5,
            "dot_time_ms": 1,
            "end_pause_ms": 0,
            "kerf_offset_mm": 0,
            "lead_in_angle_deg": 45,
            "lead_in_arc": false,
            "lead_in_enabled": false,
            "lead_in_length_mm": 0,
            "lead_out_angle_deg": 45,
            "lead_out_enabled": false,
            "lead_out_length_mm": 0,
            "offset_fill_grouping_mode": "all_shapes_at_once",
            "offset_outward": false,
            "offset_overlap_mm": 0,
            "overcut_mm": 0,
            "passes": 1,
            "perforation_enabled": false,
            "perforation_lengths_mm": {
              "off": 1,
              "on": 1,
            },
            "perforation_off_ms": 60,
            "perforation_on_ms": 60,
            "start_pause_ms": 0,
            "tab_count": 0,
            "tab_width_mm": 3,
          },
          "z_offset_mm": 0,
        },
        "x_axis": {
          "count": 5,
          "max": 100,
          "min": 10,
          "param": "power",
        },
        "x_center_mm": 0,
        "y_axis": {
          "count": 5,
          "max": 5,
          "min": 1,
          "param": "passes",
        },
        "y_center_mm": 0,
      }
    `);
  });

  it('converts inches and per-second speeds exactly', async () => {
    seed(makeProfile());
    setUnits('inches', 'seconds');
    route({ quality_test_preview: makePreviewResponse() });
    await mount('material');
    expect(spin('Cell W (in)')).toHaveValue(0.3937);
    type('Base speed (in/sec)', '2');
    type('Cell W (in)', '0.5');
    type('Min (in/sec)', '1');
    pick(testId('qt-material-x_axis-param'), 'interval');
    expect(screen.getByText('Min (in)')).toBeInTheDocument();
    type('Min (in)', '0.003');
    type('Base interval (in)', '0.004');
    expect(await preview('material')).toMatchInlineSnapshot(`
      {
        "absolute_center_enabled": false,
        "border_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000003",
          "operation": "line",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 50,
          "raster_settings": null,
          "speed_mm_min": 1000,
          "vector_settings": {
            "dot_mode_enabled": false,
            "dot_spacing_mm": 0.5,
            "dot_time_ms": 1,
            "end_pause_ms": 0,
            "kerf_offset_mm": 0,
            "lead_in_angle_deg": 45,
            "lead_in_arc": false,
            "lead_in_enabled": false,
            "lead_in_length_mm": 0,
            "lead_out_angle_deg": 45,
            "lead_out_enabled": false,
            "lead_out_length_mm": 0,
            "offset_fill_grouping_mode": "all_shapes_at_once",
            "offset_outward": false,
            "offset_overlap_mm": 0,
            "overcut_mm": 0,
            "passes": 1,
            "perforation_enabled": false,
            "perforation_lengths_mm": {
              "off": 1,
              "on": 1,
            },
            "perforation_off_ms": 60,
            "perforation_on_ms": 60,
            "start_pause_ms": 0,
            "tab_count": 0,
            "tab_width_mm": 3,
          },
          "z_offset_mm": 0,
        },
        "cell_h_mm": 10,
        "cell_spacing_mm": 4,
        "cell_w_mm": 12.7,
        "enable_border": true,
        "enable_text": true,
        "kind": "material",
        "label_units": undefined,
        "sample_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000001",
          "operation": "fill",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 50,
          "raster_settings": {
            "angle_increment_deg": 90,
            "angle_passes": 1,
            "bidirectional": true,
            "crosshatch": false,
            "dot_width_correction_mm": 0,
            "dpi": 250,
            "flood_fill": false,
            "halftone_angle_deg": 0,
            "halftone_cells_per_inch": 10,
            "invert": false,
            "line_interval_mm": 0.1016,
            "mode": "floyd_steinberg",
            "newsprint_angle_deg": 45,
            "newsprint_frequency": 10,
            "overscan_mm": 2.5,
            "pass_through": false,
            "passes": 1,
            "ramp_length_mm": 0,
            "scan_angle": 0,
          },
          "speed_mm_min": 3048,
          "vector_settings": null,
          "z_offset_mm": 0,
        },
        "text_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000002",
          "operation": "line",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 25,
          "raster_settings": null,
          "speed_mm_min": 1000,
          "vector_settings": {
            "dot_mode_enabled": false,
            "dot_spacing_mm": 0.5,
            "dot_time_ms": 1,
            "end_pause_ms": 0,
            "kerf_offset_mm": 0,
            "lead_in_angle_deg": 45,
            "lead_in_arc": false,
            "lead_in_enabled": false,
            "lead_in_length_mm": 0,
            "lead_out_angle_deg": 45,
            "lead_out_enabled": false,
            "lead_out_length_mm": 0,
            "offset_fill_grouping_mode": "all_shapes_at_once",
            "offset_outward": false,
            "offset_overlap_mm": 0,
            "overcut_mm": 0,
            "passes": 1,
            "perforation_enabled": false,
            "perforation_lengths_mm": {
              "off": 1,
              "on": 1,
            },
            "perforation_off_ms": 60,
            "perforation_on_ms": 60,
            "start_pause_ms": 0,
            "tab_count": 0,
            "tab_width_mm": 3,
          },
          "z_offset_mm": 0,
        },
        "x_axis": {
          "count": 5,
          "max": 0.3,
          "min": 0.0762,
          "param": "interval",
        },
        "x_center_mm": 0,
        "y_axis": {
          "count": 5,
          "max": 3000,
          "min": 1524,
          "param": "speed",
        },
        "y_center_mm": 0,
      }
    `);
  });

  it('applies a seed preset and centres the axes on it', async () => {
    seed(makeProfile());
    route({
      get_material_presets: [
        { id: 'p1', name: '3mm ply', material: 'Plywood', entries: [] },
        { id: 'p2', name: 'Card', material: 'Paper', entries: [{ galvo: { source_id: 'fiber' } }] },
      ],
      apply_material_preset_to_seed: (args: unknown) => {
        const { presetId, seed: entry } = args as { presetId: string; seed: { operation: string } };
        expect(presetId).toBe('p1');
        expect(entry.operation).toBe('fill');
        return [
          {
            operation: 'fill',
            speed_mm_min: 800,
            power_percent: 80,
            raster_settings: makeRasterSettings({ line_interval_mm: 0.1 }),
            vector_settings: null,
          },
          [{ message: 'Preset interval rounded.' }],
        ];
      },
      quality_test_preview: makePreviewResponse(),
    });
    await mount('material');
    const picker = testId('qt-preset-picker');
    expect(optionsOf(picker)).toEqual([
      { value: '', label: '- Custom (no preset) -', disabled: false },
      { value: 'p1', label: 'Plywood · 3mm ply', disabled: false },
      { value: 'p2', label: 'Paper · Card · fiber', disabled: false },
    ]);
    expect(screen.getByRole('combobox', { name: 'Seed material setting' })).toBe(picker);
    pick(picker, 'p1');
    expect(await screen.findByText('Preset interval rounded.')).toBeInTheDocument();
    expect(valueOf(testId('qt-preset-picker'))).toBe('p1');
    expect(await preview('material')).toMatchInlineSnapshot(`
      {
        "absolute_center_enabled": false,
        "border_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000003",
          "operation": "line",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 50,
          "raster_settings": null,
          "speed_mm_min": 1000,
          "vector_settings": {
            "dot_mode_enabled": false,
            "dot_spacing_mm": 0.5,
            "dot_time_ms": 1,
            "end_pause_ms": 0,
            "kerf_offset_mm": 0,
            "lead_in_angle_deg": 45,
            "lead_in_arc": false,
            "lead_in_enabled": false,
            "lead_in_length_mm": 0,
            "lead_out_angle_deg": 45,
            "lead_out_enabled": false,
            "lead_out_length_mm": 0,
            "offset_fill_grouping_mode": "all_shapes_at_once",
            "offset_outward": false,
            "offset_overlap_mm": 0,
            "overcut_mm": 0,
            "passes": 1,
            "perforation_enabled": false,
            "perforation_lengths_mm": {
              "off": 1,
              "on": 1,
            },
            "perforation_off_ms": 60,
            "perforation_on_ms": 60,
            "start_pause_ms": 0,
            "tab_count": 0,
            "tab_width_mm": 3,
          },
          "z_offset_mm": 0,
        },
        "cell_h_mm": 10,
        "cell_spacing_mm": 4,
        "cell_w_mm": 10,
        "enable_border": true,
        "enable_text": true,
        "kind": "material",
        "label_units": undefined,
        "sample_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000001",
          "operation": "fill",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 80,
          "raster_settings": {
            "angle_increment_deg": 90,
            "angle_passes": 1,
            "bidirectional": true,
            "crosshatch": false,
            "dot_width_correction_mm": 0,
            "dpi": 254,
            "flood_fill": false,
            "halftone_angle_deg": 0,
            "halftone_cells_per_inch": 10,
            "invert": false,
            "line_interval_mm": 0.1,
            "mode": "floyd_steinberg",
            "newsprint_angle_deg": 45,
            "newsprint_frequency": 10,
            "overscan_mm": 2.5,
            "pass_through": false,
            "passes": 1,
            "ramp_length_mm": 0,
            "scan_angle": 0,
          },
          "speed_mm_min": 800,
          "vector_settings": null,
          "z_offset_mm": 0,
        },
        "text_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000002",
          "operation": "line",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 25,
          "raster_settings": null,
          "speed_mm_min": 1000,
          "vector_settings": {
            "dot_mode_enabled": false,
            "dot_spacing_mm": 0.5,
            "dot_time_ms": 1,
            "end_pause_ms": 0,
            "kerf_offset_mm": 0,
            "lead_in_angle_deg": 45,
            "lead_in_arc": false,
            "lead_in_enabled": false,
            "lead_in_length_mm": 0,
            "lead_out_angle_deg": 45,
            "lead_out_enabled": false,
            "lead_out_length_mm": 0,
            "offset_fill_grouping_mode": "all_shapes_at_once",
            "offset_outward": false,
            "offset_overlap_mm": 0,
            "overcut_mm": 0,
            "passes": 1,
            "perforation_enabled": false,
            "perforation_lengths_mm": {
              "off": 1,
              "on": 1,
            },
            "perforation_off_ms": 60,
            "perforation_on_ms": 60,
            "start_pause_ms": 0,
            "tab_count": 0,
            "tab_width_mm": 3,
          },
          "z_offset_mm": 0,
        },
        "x_axis": {
          "count": 5,
          "max": 100,
          "min": 50,
          "param": "power",
        },
        "x_center_mm": 0,
        "y_axis": {
          "count": 5,
          "max": 1200,
          "min": 400,
          "param": "speed",
        },
        "y_center_mm": 0,
      }
    `);
  });

  it('hides the preset picker when there are no presets', async () => {
    seed(makeProfile());
    await mount('material');
    expect(screen.queryByTestId('qt-preset-picker')).toBeNull();
    expect(screen.queryByText('Seed material setting')).toBeNull();
  });
});

describe('Material test on a galvo laser', () => {
  it('adds Frequency and Pulse width and the galvo controls', async () => {
    seed(galvoProfile());
    await mount('material');
    expect(optionsOf(testId('qt-material-x_axis-param')).map((o) => o.value)).toEqual([
      'speed',
      'power',
      'interval',
      'passes',
      'frequency',
      'pulse_width',
    ]);
    expect(testId('qt-material-galvo')).toBeInTheDocument();
    expect(within(testId('qt-material-galvo')).getByRole('combobox', { name: 'Galvo source' })).toBeInTheDocument();
    expect(screen.getByText('Preview the grid to save a cell to the Material Library.')).toBeInTheDocument();
  });

  it('sends the default galvo grid exactly', async () => {
    seed(galvoProfile());
    route({ quality_test_preview: makePreviewResponse() });
    await mount('material');
    expect(await preview('material')).toMatchInlineSnapshot(`
      {
        "absolute_center_enabled": false,
        "border_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000003",
          "operation": "line",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 30,
          "raster_settings": null,
          "speed_mm_min": 60000,
          "vector_settings": {
            "dot_mode_enabled": false,
            "dot_spacing_mm": 0.5,
            "dot_time_ms": 1,
            "end_pause_ms": 0,
            "kerf_offset_mm": 0,
            "lead_in_angle_deg": 45,
            "lead_in_arc": false,
            "lead_in_enabled": false,
            "lead_in_length_mm": 0,
            "lead_out_angle_deg": 45,
            "lead_out_enabled": false,
            "lead_out_length_mm": 0,
            "offset_fill_grouping_mode": "all_shapes_at_once",
            "offset_outward": false,
            "offset_overlap_mm": 0,
            "overcut_mm": 0,
            "passes": 1,
            "perforation_enabled": false,
            "perforation_lengths_mm": {
              "off": 1,
              "on": 1,
            },
            "perforation_off_ms": 60,
            "perforation_on_ms": 60,
            "start_pause_ms": 0,
            "tab_count": 0,
            "tab_width_mm": 3,
          },
          "z_offset_mm": 0,
        },
        "cell_h_mm": 10,
        "cell_spacing_mm": 4,
        "cell_w_mm": 10,
        "enable_border": true,
        "enable_text": true,
        "kind": "material",
        "label_units": [
          "mm",
          "minutes",
        ],
        "sample_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000001",
          "operation": "fill",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 50,
          "raster_settings": {
            "angle_increment_deg": 90,
            "angle_passes": 1,
            "bidirectional": true,
            "crosshatch": false,
            "dot_width_correction_mm": 0,
            "dpi": 254,
            "flood_fill": false,
            "halftone_angle_deg": 0,
            "halftone_cells_per_inch": 10,
            "invert": false,
            "line_interval_mm": 0.1,
            "mode": "floyd_steinberg",
            "newsprint_angle_deg": 45,
            "newsprint_frequency": 10,
            "overscan_mm": 2.5,
            "pass_through": false,
            "passes": 1,
            "ramp_length_mm": 0,
            "scan_angle": 0,
          },
          "speed_mm_min": 60000,
          "vector_settings": null,
          "z_offset_mm": 0,
        },
        "text_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000002",
          "operation": "line",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 30,
          "raster_settings": null,
          "speed_mm_min": 60000,
          "vector_settings": {
            "dot_mode_enabled": false,
            "dot_spacing_mm": 0.5,
            "dot_time_ms": 1,
            "end_pause_ms": 0,
            "kerf_offset_mm": 0,
            "lead_in_angle_deg": 45,
            "lead_in_arc": false,
            "lead_in_enabled": false,
            "lead_in_length_mm": 0,
            "lead_out_angle_deg": 45,
            "lead_out_enabled": false,
            "lead_out_length_mm": 0,
            "offset_fill_grouping_mode": "all_shapes_at_once",
            "offset_outward": false,
            "offset_overlap_mm": 0,
            "overcut_mm": 0,
            "passes": 1,
            "perforation_enabled": false,
            "perforation_lengths_mm": {
              "off": 1,
              "on": 1,
            },
            "perforation_off_ms": 60,
            "perforation_on_ms": 60,
            "start_pause_ms": 0,
            "tab_count": 0,
            "tab_width_mm": 3,
          },
          "z_offset_mm": 0,
        },
        "x_axis": {
          "count": 5,
          "max": 100,
          "min": 10,
          "param": "power",
        },
        "x_center_mm": 0,
        "y_axis": {
          "count": 5,
          "max": 180000,
          "min": 30000,
          "param": "speed",
        },
        "y_center_mm": 0,
      }
    `);
  });

  it('offers the pulse widths as choices and sends a frequency and pulse grid exactly', async () => {
    seed(galvoProfile());
    route({ quality_test_preview: makePreviewResponse() });
    await mount('material');
    pick(testId('qt-material-x_axis-param'), 'frequency');
    expect(spin('Min')).toHaveValue(20);
    expect(spin('Max')).toHaveValue(100);
    type('Min', '30');
    type('Max', '80');
    pick(testId('qt-material-y_axis-param'), 'pulse_width');
    const [min] = choiceSelects('Min');
    const [max] = choiceSelects('Max');
    expect(optionsOf(min)).toEqual([
      { value: '100', label: '100', disabled: false },
      { value: '200', label: '200', disabled: false },
      { value: '350', label: '350', disabled: false },
    ]);
    expect(valueOf(min)).toBe('100');
    expect(valueOf(max)).toBe('350');
    pick(min, '200');
    expect(await preview('material')).toMatchInlineSnapshot(`
      {
        "absolute_center_enabled": false,
        "border_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000003",
          "operation": "line",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 30,
          "raster_settings": null,
          "speed_mm_min": 60000,
          "vector_settings": {
            "dot_mode_enabled": false,
            "dot_spacing_mm": 0.5,
            "dot_time_ms": 1,
            "end_pause_ms": 0,
            "kerf_offset_mm": 0,
            "lead_in_angle_deg": 45,
            "lead_in_arc": false,
            "lead_in_enabled": false,
            "lead_in_length_mm": 0,
            "lead_out_angle_deg": 45,
            "lead_out_enabled": false,
            "lead_out_length_mm": 0,
            "offset_fill_grouping_mode": "all_shapes_at_once",
            "offset_outward": false,
            "offset_overlap_mm": 0,
            "overcut_mm": 0,
            "passes": 1,
            "perforation_enabled": false,
            "perforation_lengths_mm": {
              "off": 1,
              "on": 1,
            },
            "perforation_off_ms": 60,
            "perforation_on_ms": 60,
            "start_pause_ms": 0,
            "tab_count": 0,
            "tab_width_mm": 3,
          },
          "z_offset_mm": 0,
        },
        "cell_h_mm": 10,
        "cell_spacing_mm": 4,
        "cell_w_mm": 10,
        "enable_border": true,
        "enable_text": true,
        "kind": "material",
        "label_units": [
          "mm",
          "minutes",
        ],
        "sample_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000001",
          "operation": "fill",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 50,
          "raster_settings": {
            "angle_increment_deg": 90,
            "angle_passes": 1,
            "bidirectional": true,
            "crosshatch": false,
            "dot_width_correction_mm": 0,
            "dpi": 254,
            "flood_fill": false,
            "halftone_angle_deg": 0,
            "halftone_cells_per_inch": 10,
            "invert": false,
            "line_interval_mm": 0.1,
            "mode": "floyd_steinberg",
            "newsprint_angle_deg": 45,
            "newsprint_frequency": 10,
            "overscan_mm": 2.5,
            "pass_through": false,
            "passes": 1,
            "ramp_length_mm": 0,
            "scan_angle": 0,
          },
          "speed_mm_min": 60000,
          "vector_settings": null,
          "z_offset_mm": 0,
        },
        "text_entry": {
          "air_assist": false,
          "gcode_prefix": "",
          "gcode_suffix": "",
          "id": "00000000-0000-0000-0000-000000000002",
          "operation": "line",
          "output_enabled": true,
          "power_min_percent": 0,
          "power_percent": 30,
          "raster_settings": null,
          "speed_mm_min": 60000,
          "vector_settings": {
            "dot_mode_enabled": false,
            "dot_spacing_mm": 0.5,
            "dot_time_ms": 1,
            "end_pause_ms": 0,
            "kerf_offset_mm": 0,
            "lead_in_angle_deg": 45,
            "lead_in_arc": false,
            "lead_in_enabled": false,
            "lead_in_length_mm": 0,
            "lead_out_angle_deg": 45,
            "lead_out_enabled": false,
            "lead_out_length_mm": 0,
            "offset_fill_grouping_mode": "all_shapes_at_once",
            "offset_outward": false,
            "offset_overlap_mm": 0,
            "overcut_mm": 0,
            "passes": 1,
            "perforation_enabled": false,
            "perforation_lengths_mm": {
              "off": 1,
              "on": 1,
            },
            "perforation_off_ms": 60,
            "perforation_on_ms": 60,
            "start_pause_ms": 0,
            "tab_count": 0,
            "tab_width_mm": 3,
          },
          "z_offset_mm": 0,
        },
        "x_axis": {
          "count": 5,
          "max": 80,
          "min": 30,
          "param": "frequency",
        },
        "x_center_mm": 0,
        "y_axis": {
          "count": 2,
          "max": 350,
          "min": 200,
          "param": "pulse_width",
        },
        "y_center_mm": 0,
      }
    `);
  });

  it('clamps a typed frequency into range on leaving the field', async () => {
    seed(galvoProfile());
    await mount('material');
    pick(testId('qt-material-x_axis-param'), 'frequency');
    const field = spin('Min');
    fireEvent.change(field, { target: { value: '2' } });
    expect(testId('qt-material-preview')).toBeDisabled();
    expect(testId('qt-material-live-gate')).toHaveTextContent(
      'Quality-test actions are disabled: Frequency (kHz) 20–100',
    );
    fireEvent.blur(field);
    expect(spin('Min')).toHaveValue(20);
    expect(testId('qt-material-preview')).toBeEnabled();
  });

  it('lists the cells by row and column and saves the chosen one', async () => {
    seed(galvoProfile());
    const cells = [
      makeLayer({ id: 'c1', operation: 'fill', power_percent: 20, raster_settings: makeRasterSettings() }),
      makeLayer({ id: 'c2', operation: 'fill', power_percent: 40, raster_settings: makeRasterSettings() }),
      makeLayer({ id: 'c3', operation: 'fill', power_percent: 60, raster_settings: makeRasterSettings() }),
      makeLayer({ id: 'c4', operation: 'fill', power_percent: 0, raster_settings: makeRasterSettings() }),
    ];
    route({
      quality_test_preview: makePreviewResponse({ cellColumns: 2, cellLayerIds: ['c1', 'c2', 'c3', 'c4'], layers: cells }),
      save_material_preset: (args: unknown) => (args as { preset: unknown }).preset,
    });
    await mount('material');
    await preview('material');
    expect(screen.getByText('Choose a cell as it appears in the preview.')).toBeInTheDocument();
    const names = ['A1', 'A2', 'B1', 'B2'];
    for (const [i, name] of names.entries()) {
      expect(button(name)).toHaveAttribute('aria-pressed', String(i === 0));
    }
    expect(screen.queryByText('Some cells use the same settings.')).toBeNull();
    fireEvent.click(button('B1'));
    expect(button('B1')).toHaveAttribute('aria-pressed', 'true');
    expect(button('A1')).toHaveAttribute('aria-pressed', 'false');
    const name = screen.getByRole('textbox', { name: 'Name' });
    expect(name).toHaveAttribute('placeholder', 'Test · B1 · Fiber · 60%');
    expect(screen.getByRole('textbox', { name: 'Material' })).toHaveAttribute('placeholder', 'Custom');
    const save = button('Save cell to Material Library');
    expect(save).toBeEnabled();
    fireEvent.change(screen.getByRole('textbox', { name: 'Material' }), { target: { value: 'Slate' } });
    fireEvent.click(save);
    await waitFor(() => expect(mockInvoke.mock.calls.some((c) => c[0] === 'save_material_preset')).toBe(true));
    const preset = (mockInvoke.mock.calls.find((c) => c[0] === 'save_material_preset')?.[1] as {
      preset: Record<string, unknown>;
    }).preset;
    expect(preset).toMatchObject({
      name: 'Test · B1 · Fiber · 60%',
      material: 'Slate',
      device_profile: 'Test',
      thickness_mm: 5,
      operation: 'fill',
      speed_mm_min: 1000,
      power_percent: 60,
    });
    await waitFor(() =>
      expect(useNotificationStore.getState().notifications.map((n) => n.message)).toContain('Cell saved to Material Library'),
    );
    // A cell with no power cannot be saved.
    fireEvent.click(button('B2'));
    expect(screen.getByText('Unsupported on this machine')).toBeInTheDocument();
    expect(button('Save cell to Material Library')).toBeDisabled();
  });

  it('applies MOPA Color Grid and Frequency × Speed quick preset chips on galvo profiles only', async () => {
    seed(makeProfile());
    await mount('material');
    expect(screen.queryByTestId('qt-material-galvo-presets')).toBeNull();
    cleanup();

    seed(galvoProfile());
    route({ quality_test_preview: makePreviewResponse() });
    await mount('material');
    expect(testId('qt-material-galvo-presets')).toBeInTheDocument();
    fireEvent.click(testId('qt-material-preset-mopa-color'));
    expect(valueOf(testId('qt-material-x_axis-param'))).toBe('frequency');
    expect(valueOf(testId('qt-material-y_axis-param'))).toBe('pulse_width');
    const colorReq = await preview('material');
    expect(colorReq).toMatchObject({
      kind: 'material',
      x_axis: { param: 'frequency', count: 5, min: 20, max: 100 },
      y_axis: { param: 'pulse_width', count: 3, min: 100, max: 350 },
      cell_w_mm: 5,
      cell_h_mm: 5,
      cell_spacing_mm: 2,
    });

    fireEvent.click(testId('qt-material-preset-freq-speed'));
    expect(valueOf(testId('qt-material-x_axis-param'))).toBe('frequency');
    expect(valueOf(testId('qt-material-y_axis-param'))).toBe('speed');
    const speedReq = await preview('material');
    expect(speedReq).toMatchObject({
      kind: 'material',
      x_axis: { param: 'frequency', count: 5, min: 20, max: 100 },
      y_axis: { param: 'speed', count: 5, min: 30000, max: 180000 },
    });
  });

  it('warns when cells repeat the same settings', async () => {
    seed(galvoProfile());
    const same = () => makeLayer({ operation: 'fill', power_percent: 30, raster_settings: makeRasterSettings() });
    route({
      quality_test_preview: makePreviewResponse({
        cellColumns: 1,
        cellLayerIds: ['a', 'b'],
        layers: [{ ...same(), id: 'a' }, { ...same(), id: 'b' }],
      }),
    });
    await mount('interval');
    await preview('interval');
    expect(button('A1')).toBeInTheDocument();
    expect(button('B1')).toBeInTheDocument();
    expect(screen.getByText('Some cells use the same settings.')).toBeInTheDocument();
  });
});

// ---------------------------------------------------------------------------
// Focus test
// ---------------------------------------------------------------------------

describe('Focus test', () => {
  it('shows every field with its limits', async () => {
    seed(makeProfile());
    await mount('focus');
    expect(spin('Z min (mm)')).toHaveValue(-2);
    expect(spin('Z max (mm)')).toHaveValue(2);
    expect(spin('Speed (mm/min)')).toHaveValue(1000);
    expect(spin('Power (%)')).toHaveAttribute('max', '100');
    expect(spin('Samples')).toHaveAttribute('max', '50');
    expect(spin('Line length (mm)')).toHaveValue(30);
    expect(spin('Step spacing (mm)')).toHaveValue(5);
    expect(screen.getByRole('combobox', { name: 'Z reference' })).toHaveTextContent('Material');
    expect(screen.getByRole('checkbox', { name: 'Perforated labels' })).not.toBeChecked();
    expect(spin('Material height (mm)')).toHaveValue(5);
    expect(screen.getByText('Used as the absolute-Z reference. Saved on the project.')).toBeInTheDocument();
    expect(screen.queryByTestId('qt-preset-picker')).toBeNull();
    expect(screen.queryByText('Choose a cell as it appears in the preview.')).toBeNull();
  });

  it('saves a typed material height on the project', async () => {
    seed(makeProfile());
    await mount('focus');
    type('Material height (mm)', '6');
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith('set_material_height', { value: 6 }));
    await act(async () => {});
  });

  it('needs a material height in absolute mode', async () => {
    seed(makeProfile(), { height: null });
    await mount('focus');
    expect(testId('qt-focus-preview')).toBeDisabled();
    expect(testId('qt-focus-save')).toBeDisabled();
    expect(testId('qt-focus-live-gate')).toHaveTextContent(
      'Quality-test actions are disabled: absolute Z mode requires a material height',
    );
  });

  it('sends the default and every edited field exactly', async () => {
    seed(makeProfile());
    route({ quality_test_preview: makePreviewResponse() });
    await mount('focus');
    expect(await preview('focus')).toMatchInlineSnapshot(`
      {
        "intervals": 9,
        "kind": "focus",
        "line_length_mm": 30,
        "mode": "AbsoluteWorkCoord",
        "perforated_labels": false,
        "power_percent": 50,
        "speed_mm_min": 1000,
        "step_spacing_mm": 5,
        "z_max_mm": 2,
        "z_min_mm": -2,
      }
    `);
    type('Z min (mm)', '-3');
    type('Z max (mm)', '3');
    type('Speed (mm/min)', '800');
    type('Power (%)', '40');
    type('Samples', '7');
    type('Line length (mm)', '25');
    type('Step spacing (mm)', '4');
    fireEvent.click(screen.getByRole('checkbox', { name: 'Perforated labels' }));
    fireEvent.click(screen.getByRole('combobox', { name: 'Z reference' }));
    fireEvent.click(within(screen.getByRole('listbox')).getByRole('option', { name: 'Current Z' }));
    expect(screen.queryByRole('spinbutton', { name: 'Material height (mm)' })).toBeNull();
    expect(await preview('focus')).toMatchInlineSnapshot(`
      {
        "intervals": 7,
        "kind": "focus",
        "line_length_mm": 25,
        "mode": "RelativeTemporary",
        "perforated_labels": true,
        "power_percent": 40,
        "speed_mm_min": 800,
        "step_spacing_mm": 4,
        "z_max_mm": 3,
        "z_min_mm": -3,
      }
    `);
  });

  it('converts inches and per-second speeds exactly', async () => {
    seed(makeProfile());
    setUnits('inches', 'seconds');
    route({ quality_test_preview: makePreviewResponse() });
    await mount('focus');
    type('Z min (in)', '-0.1');
    type('Speed (in/sec)', '1');
    type('Step spacing (in)', '0.25');
    expect(await preview('focus')).toMatchInlineSnapshot(`
      {
        "intervals": 9,
        "kind": "focus",
        "line_length_mm": 30,
        "mode": "AbsoluteWorkCoord",
        "perforated_labels": false,
        "power_percent": 50,
        "speed_mm_min": 1524,
        "step_spacing_mm": 6.35,
        "z_max_mm": 2,
        "z_min_mm": -2.54,
      }
    `);
  });

  it('sends the default request on a galvo laser exactly', async () => {
    seed(galvoProfile());
    route({ quality_test_preview: makePreviewResponse() });
    await mount('focus');
    expect(await preview('focus')).toMatchInlineSnapshot(`
      {
        "intervals": 9,
        "kind": "focus",
        "line_length_mm": 30,
        "mode": "AbsoluteWorkCoord",
        "perforated_labels": false,
        "power_percent": 50,
        "speed_mm_min": 1000,
        "step_spacing_mm": 5,
        "z_max_mm": 2,
        "z_min_mm": -2,
      }
    `);
  });
});

// ---------------------------------------------------------------------------
// Interval test
// ---------------------------------------------------------------------------

describe('Interval test', () => {
  it('shows every field with its DPI readouts', async () => {
    seed(makeProfile());
    await mount('interval');
    expect(spin('Min interval (mm)')).toHaveValue(0.05);
    expect(spin('Max interval (mm)')).toHaveValue(0.3);
    expect(screen.getByText('508 DPI')).toBeInTheDocument();
    expect(screen.getByText('85 DPI')).toBeInTheDocument();
    expect(spin('Speed (mm/min)')).toHaveValue(1000);
    expect(spin('Power (%)')).toHaveValue(50);
    expect(spin('Samples')).toHaveAttribute('min', '2');
    expect(spin('Samples')).toHaveAttribute('max', '20');
    expect(spin('Cell W (mm)')).toHaveValue(15);
    expect(spin('Cell H (mm)')).toHaveValue(15);
    expect(spin('Cell spacing (mm)')).toHaveValue(4);
    expect(screen.queryByTestId('qt-interval-galvo')).toBeNull();
  });

  it('sends the default and every edited field exactly', async () => {
    seed(makeProfile());
    route({ quality_test_preview: makePreviewResponse() });
    await mount('interval');
    expect(await preview('interval')).toMatchInlineSnapshot(`
      {
        "cell_h_mm": 15,
        "cell_spacing_mm": 4,
        "cell_w_mm": 15,
        "interval_max_mm": 0.3,
        "interval_min_mm": 0.05,
        "kind": "interval",
        "power_percent": 50,
        "speed_mm_min": 1000,
        "steps": 6,
      }
    `);
    type(/^Min interval/, '0.06');
    type(/^Max interval/, '0.25');
    expect(screen.getByText('423 DPI')).toBeInTheDocument();
    expect(screen.getByText('102 DPI')).toBeInTheDocument();
    type('Speed (mm/min)', '1200');
    type('Power (%)', '60');
    type('Samples', '5');
    type('Cell W (mm)', '10');
    type('Cell H (mm)', '12');
    type('Cell spacing (mm)', '2');
    expect(await preview('interval')).toMatchInlineSnapshot(`
      {
        "cell_h_mm": 12,
        "cell_spacing_mm": 2,
        "cell_w_mm": 10,
        "interval_max_mm": 0.25,
        "interval_min_mm": 0.06,
        "kind": "interval",
        "power_percent": 60,
        "speed_mm_min": 1200,
        "steps": 5,
      }
    `);
  });

  it('converts inches and per-second speeds exactly', async () => {
    seed(makeProfile());
    setUnits('inches', 'seconds');
    route({ quality_test_preview: makePreviewResponse() });
    await mount('interval');
    type(/^Min interval \(in\)/, '0.003');
    type('Speed (in/sec)', '2');
    type('Cell W (in)', '0.5');
    expect(await preview('interval')).toMatchInlineSnapshot(`
      {
        "cell_h_mm": 15,
        "cell_spacing_mm": 4,
        "cell_w_mm": 12.7,
        "interval_max_mm": 0.3,
        "interval_min_mm": 0.0762,
        "kind": "interval",
        "power_percent": 50,
        "speed_mm_min": 3048,
        "steps": 6,
      }
    `);
  });

  it('centres the sweep on a seed preset', async () => {
    seed(makeProfile());
    route({
      get_material_presets: [{ id: 'p1', name: 'Fill', material: 'Paper', entries: [] }],
      apply_material_preset_to_seed: [
        {
          operation: 'fill',
          speed_mm_min: 6000,
          power_percent: 25,
          raster_settings: makeRasterSettings({ line_interval_mm: 0.1 }),
          vector_settings: null,
        },
        [],
      ],
      quality_test_preview: makePreviewResponse(),
    });
    await mount('interval');
    pick(testId('qt-preset-picker'), 'p1');
    // The default minimum is 0.05 too: wait for the preset's speed to land.
    await waitFor(() => expect(spin('Speed (mm/min)')).toHaveValue(6000));
    expect(spin('Max interval (mm)')).toHaveValue(0.15);
    expect(await preview('interval')).toMatchInlineSnapshot(`
      {
        "cell_h_mm": 15,
        "cell_spacing_mm": 4,
        "cell_w_mm": 15,
        "interval_max_mm": 0.15,
        "interval_min_mm": 0.05,
        "kind": "interval",
        "power_percent": 25,
        "speed_mm_min": 6000,
        "steps": 6,
      }
    `);
  });

  it('sends the galvo source and settings exactly', async () => {
    seed(galvoProfile());
    route({ quality_test_preview: makePreviewResponse() });
    await mount('interval');
    expect(testId('qt-interval-galvo')).toBeInTheDocument();
    expect(await preview('interval')).toMatchInlineSnapshot(`
      {
        "cell_h_mm": 15,
        "cell_spacing_mm": 4,
        "cell_w_mm": 15,
        "interval_max_mm": 0.3,
        "interval_min_mm": 0.05,
        "kind": "interval",
        "power_percent": 30,
        "speed_mm_min": 60000,
        "steps": 6,
      }
    `);
    const source = screen.getByRole('combobox', { name: 'Galvo source' });
    fireEvent.click(source);
    fireEvent.click(screen.getByRole('listbox').querySelector('[data-value="diode"]') as HTMLElement);
    expect(await preview('interval')).toMatchInlineSnapshot(`
      {
        "cell_h_mm": 15,
        "cell_spacing_mm": 4,
        "cell_w_mm": 15,
        "galvo": {
          "source_id": "diode",
        },
        "interval_max_mm": 0.3,
        "interval_min_mm": 0.05,
        "kind": "interval",
        "power_percent": 30,
        "speed_mm_min": 60000,
        "steps": 6,
      }
    `);
  });
});

describe('G3 focus sweep', () => {
  function g3() {
    const profile = galvoProfile({ firmware_type: 'bsl' });
    Object.assign(profile.galvo!, { g3_lift_half_mm_pulses: -3200, g3_z_axis_index: 1 });
    seed(profile);
  }

  it('keeps the G3 start distinct from GRBL and shows all seven relative heights', async () => {
    g3();
    route({ quality_test_start: { state: 'running' } });
    await mount('focus');
    expect(screen.getAllByRole('listitem')).toHaveLength(7);
    expect(screen.queryByTestId('qt-focus-save')).not.toBeInTheDocument();
    expect(mockInvoke.mock.calls.some(([cmd]) => cmd === 'quality_test_start')).toBe(false);
    fireEvent.click(testId('qt-focus-start'));
    expect(await lastRequest('quality_test_start')).toMatchObject({
      kind: 'g3_focus', step_mm: 0.2, profile_id: 'profile-1', galvo: { source_id: 'fiber' },
    });
    expect(mockInvoke.mock.calls.filter(([cmd]) => cmd === 'bsl_height_action')).toEqual([
      ['bsl_height_action', expect.objectContaining({ action: { kind: 'test_status', source: 'fiber' } })],
    ]);
  });

  it('shows the rounded square power and blocks identical fiber powers', async () => {
    g3();
    await mount('focus');
    expect(screen.getByText(/square.*15%/i)).toBeVisible();
    type('Power (%)', '1');
    expect(testId('qt-focus-preview')).toBeDisabled();
    expect(testId('qt-focus-start')).toBeDisabled();
    type('Power (%)', '25');
    expect(screen.getByText(/square.*13%/i)).toBeVisible();
    expect(testId('qt-focus-start')).toBeEnabled();
  });

  it('offers rows only after returning, confirms the recorded offset and sends a single row choice', async () => {
    g3();
    let test: { id: string; step_mm: number } | null = null;
    const moves: unknown[] = [];
    route({ bsl_height_action: ({ action }: { action: { kind: string } }) => {
      if (action.kind === 'test_status') return { kind: 'test_status', test, height_mm: 91.4 };
      moves.push(action);
      test = null;
      return { kind: 'saved', height_mm: 91.8 };
    } });
    await mount('focus');
    expect(screen.getByText(/91.4 mm/)).toBeVisible();
    expect(screen.queryByRole('button', { name: /2.*\+0.4 mm/ })).toBeNull();
    await act(async () => useMachineStore.setState({ jobProgress: { state: 'running' } as NonNullable<ReturnType<typeof useMachineStore.getState>['jobProgress']> }));
    test = { id: 'receipt', step_mm: 0.2 };
    await act(async () => useMachineStore.setState({ jobProgress: null }));
    expect(button('Use as autofocus target')).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: /^2.*\+0.4 mm/ }));
    fireEvent.click(button('Use as autofocus target'));
    expect(screen.getByText(/Move to row 2 .*\+0.4 mm/)).toBeVisible();
    expect(testId('qt-focus-start')).toBeDisabled();
    fireEvent.click(button('Cancel'));
    expect(moves).toEqual([]);
    fireEvent.click(button('Use as autofocus target'));
    fireEvent.click(button('Save'));
    expect(await screen.findByText(/91.8 mm/)).toBeVisible();
    expect(moves).toEqual([{ kind: 'use_test_row', test_id: 'receipt', source: 'fiber', row: 2 }]);
    expect(screen.queryByRole('button', { name: /Use as autofocus target/ })).toBeNull();
  });

  it('keeps a failed reading visible and drops the row selection when spacing changes', async () => {
    g3();
    route({ bsl_height_action: ({ action }: { action: { kind: string } }) => {
      if (action.kind === 'test_status') return { kind: 'test_status', test: { id: 'latest', step_mm: 0.5 }, height_mm: null };
      throw new Error('Camera unavailable');
    } });
    await mount('focus');
    fireEvent.click(screen.getByRole('button', { name: /^2.*\+1 mm/ }));
    fireEvent.click(button('Use as autofocus target'));
    fireEvent.click(button('Save'));
    expect(await screen.findByText(/Camera unavailable/)).toBeVisible();
    expect(await screen.findByRole('button', { name: 'Use as autofocus target' })).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: /^2.*\+1 mm/ }));
    pick(screen.getByRole('combobox', { name: 'Step Size' }), '0.2');
    expect(screen.queryByRole('button', { name: /Use as autofocus target/ })).toBeNull();
    pick(screen.getByRole('combobox', { name: 'Step Size' }), '0.5');
    expect(button('Use as autofocus target')).toBeDisabled();
  });

  it('requires confirmation before saving a source-specific camera target', async () => {
    g3();
    route({ bsl_height_action: { kind: 'saved', height_mm: 91.26 } });
    await mount('focus');
    fireEvent.click(button('Save focus position'));
    expect(testId('qt-focus-start')).toBeDisabled();
    fireEvent.click(button('Cancel'));
    expect(mockInvoke.mock.calls.filter(([cmd]) => cmd === 'bsl_height_action')).toEqual([
      ['bsl_height_action', expect.objectContaining({ action: { kind: 'test_status', source: 'fiber' } })],
    ]);
    expect(button('Close')).toBeEnabled();
    fireEvent.click(button('Save focus position'));
    fireEvent.click(button('Save'));
    // The lift may be moving, so the window stays until the answer arrives.
    expect(button('Close')).toBeDisabled();
    expect(await screen.findByText(/91.26 mm/)).toBeVisible();
    expect(button('Close')).toBeEnabled();
    // Its own remembered place: the other focus test is a different window.
    expect(testId('qt-g3-focus-dialog')).toBeInTheDocument();
    expect(mockInvoke).toHaveBeenCalledWith('bsl_height_action', expect.objectContaining({
      profileId: 'profile-1', action: { kind: 'save_test', source: 'fiber' },
    }));
  });
});

/**
 * Adjust image and Trace image parity: every control, message and gate of the
 * two image dialogs must survive the stage 4 restyle with its name, test id
 * and handler, and what each dialog sends to the backend must stay identical
 * for identical inputs. Queries use role and accessible name, label, text or
 * test id, never classes. The select helpers below are the only place that
 * knows how a select is operated (a native select before the restyle, the
 * shared Select after it).
 *
 * Dismissal, as recorded before the restyle:
 *   Adjust image  Escape closes unless busy (applying, auto, preset save or
 *                 delete), backdrop does nothing, the header close button and
 *                 Cancel close (both disabled while busy)
 *   Trace image   Escape closes unless tracing, backdrop closes unless
 *                 tracing, the header close button and Cancel close (both
 *                 disabled while tracing)
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { renderDialog } from '../../../test-utils/renderDialog';
import { chooseOptionByValueSync, selectedOptionValue } from '../../../test-utils/selectHelpers';
import {
  makeLayer,
  makeMachineProfile,
  makeProject,
  makeProjectObject,
  makeRasterSettings,
} from '../../../test-utils/projectFixtures';
import { useProjectStore } from '../../../stores/projectStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { useResolvedUiThemeStore } from '../../../theme';
import { importService } from '../../../services/importService';
import { projectService } from '../../../services/projectService';
import { AdjustImageDialog } from '../AdjustImageDialog';
import { TraceImageDialog } from '../TraceImageDialog';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

vi.mock('../../../services/importService', () => ({
  importService: {
    getImagePresets: vi.fn(),
    adjustImagePreview: vi.fn(),
    cancelAdjustImagePreview: vi.fn(),
    autoAdjustImage: vi.fn(),
    saveImagePreset: vi.fn(),
    deleteImagePreset: vi.fn(),
    traceImagePreview: vi.fn(),
    cancelTraceImagePreview: vi.fn(),
    traceImage: vi.fn(),
  },
}));

vi.mock('../../../services/projectService', () => ({
  projectService: { applyAdjustImageDialog: vi.fn() },
}));

const svc = importService as unknown as Record<string, ReturnType<typeof vi.fn>>;
const projectSvc = projectService as unknown as Record<string, ReturnType<typeof vi.fn>>;

const initial = {
  project: useProjectStore.getState(),
  machine: useMachineStore.getState(),
  notification: useNotificationStore.getState(),
};

const PRESET_A = {
  name: 'Preset A',
  adjustments: {
    brightness: -0.4,
    contrast: 0.5,
    gamma: 0.8,
    invert: false,
    threshold: 200,
    saturation: 0.5,
    sharpen: 0.25,
    edge_enhance: false,
    enhance_radius: 3,
    enhance_amount: 0.5,
    enhance_denoise: 2,
  },
};

const FIXTURE_ADJUSTMENTS = {
  brightness: 0.2,
  contrast: 0.3,
  gamma: 1.4,
  invert: true,
  threshold: 64,
  saturation: 2,
  sharpen: 1,
  edge_enhance: true,
  enhance_radius: 2,
  enhance_amount: 1.5,
  enhance_denoise: 0.6,
};

/** The exact preview request the fixture produces before anything is touched. */
const FIXTURE_PREVIEW = {
  objectId: 'img1',
  brightness: 0.2,
  contrast: 0.3,
  gamma: 1.4,
  invert: true,
  threshold: 64,
  saturation: 2,
  sharpen: 1,
  edgeEnhance: true,
  enhanceRadius: 2,
  enhanceAmount: 1.5,
  enhanceDenoise: 0.6,
  mode: 'threshold',
  dpi: 127,
  negative: true,
  passThrough: false,
  halftoneCellsPerInch: 20,
  halftoneAngleDeg: 30,
  newsprintAngleDeg: 60,
  newsprintFrequency: 15,
  pixelSample: false,
  requestId: expect.any(Number),
};

/** The exact layer raster settings Apply sends for the untouched fixture. */
const FIXTURE_RASTER = {
  dpi: 127,
  mode: 'threshold',
  scan_angle: 0,
  bidirectional: true,
  overscan_mm: 0,
  passes: 1,
  line_interval_mm: 0.2,
  crosshatch: true,
  flood_fill: true,
  angle_passes: 1,
  angle_increment_deg: 90,
  pass_through: false,
  halftone_cells_per_inch: 20,
  halftone_angle_deg: 30,
  newsprint_angle_deg: 60,
  newsprint_frequency: 15,
  invert: true,
  dot_width_correction_mm: 0,
  ramp_length_mm: 0,
};

function seedAdjustProject(rasterOverrides: Parameters<typeof makeRasterSettings>[0] = {}) {
  const layer = makeLayer({
    id: 'l1',
    name: 'Image Layer',
    operation: 'image',
    raster_settings: makeRasterSettings({
      dpi: 127,
      mode: 'threshold',
      overscan_mm: 0,
      line_interval_mm: 0.2,
      crosshatch: true,
      flood_fill: true,
      halftone_cells_per_inch: 20,
      halftone_angle_deg: 30,
      newsprint_angle_deg: 60,
      newsprint_frequency: 15,
      invert: true,
      ...rasterOverrides,
    }),
  });
  useProjectStore.setState({
    project: makeProject({
      layers: [layer],
      objects: [
        makeProjectObject({
          id: 'img1',
          name: 'Image',
          layer_id: 'l1',
          data: {
            type: 'raster_image',
            asset_key: 'asset-1',
            original_width_px: 100,
            original_height_px: 80,
            adjustments: { ...FIXTURE_ADJUSTMENTS },
          },
        }),
      ],
    }),
    loadProject: vi.fn().mockResolvedValue(undefined),
    loadAssetData: vi.fn().mockResolvedValue('blob:source'),
  });
}

function seedTraceProject() {
  useProjectStore.setState({
    project: makeProject({
      objects: [
        makeProjectObject({
          id: 'obj-1',
          name: 'Image',
          data: { type: 'raster_image', asset_key: 'asset-1', original_width_px: 100, original_height_px: 100 },
        }),
      ],
    }),
    loadProject: vi.fn().mockResolvedValue(undefined),
    loadAssetData: vi.fn().mockResolvedValue('blob:source'),
  });
}

// ---- Select helpers (the only code that knows how a select is operated) ----

const MODE = /^Image Mode/;
const PRESETS = 'Presets';

function modeSelect(): HTMLElement {
  return screen.getByRole('combobox', { name: MODE });
}

function pickMode(value: string) {
  chooseOptionByValueSync(MODE, value);
}

function pickPreset(value: string) {
  chooseOptionByValueSync(PRESETS, value);
}

/** Open a themed Select, read its options (value, full text, disabled) and close it again. */
function readOptions(name: string | RegExp): Array<{ value: string; label: string; disabled: boolean }> {
  const trigger = screen.getByRole('combobox', { name });
  fireEvent.click(trigger);
  const options = within(screen.getByRole('listbox')).getAllByRole('option').map((option) => ({
    value: option.getAttribute('data-value') ?? '',
    label: option.textContent ?? '',
    disabled: option.getAttribute('aria-disabled') === 'true',
  }));
  fireEvent.keyDown(trigger, { key: 'Escape' });
  return options;
}

function modeOptions(): Array<{ value: string; label: string; disabled: boolean }> {
  return readOptions(MODE);
}

function presetOptions(): Array<{ value: string; label: string }> {
  return readOptions(PRESETS).map(({ value, label }) => ({ value, label }));
}

/**
 * Choose the option that is already selected. The shared Select reports that
 * (a native select did not); the dialog must ignore it.
 */
function repickPreset(value: string) {
  chooseOptionByValueSync(PRESETS, value);
}

function repickMode(value: string) {
  chooseOptionByValueSync(MODE, value);
}

function currentMode(): string {
  return selectedOptionValue(MODE);
}

function currentPreset(): string {
  return selectedOptionValue(PRESETS);
}

// ---------------------------------------------------------------------------

function slider(name: string): HTMLInputElement {
  return screen.getByRole('slider', { name }) as HTMLInputElement;
}

function numberField(name: string): HTMLInputElement {
  return screen.getByRole('spinbutton', { name }) as HTMLInputElement;
}

/** The last element of an array. */
function last<T>(items: T[]): T | undefined {
  return items[items.length - 1];
}

function lastPreview(): Record<string, unknown> {
  const calls = svc.adjustImagePreview.mock.calls;
  return calls[calls.length - 1][0];
}

/** Let the source image and preset loads land inside act. */
async function flushLoads() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

async function settleAdjust() {
  await act(async () => {
    vi.advanceTimersByTime(300);
  });
  await act(async () => {
    await Promise.resolve();
  });
}

beforeEach(() => {
  vi.clearAllMocks();
  svc.getImagePresets.mockResolvedValue([]);
  svc.adjustImagePreview.mockResolvedValue({ png_base64: 'AAAA', width: 50, height: 40 });
  svc.cancelAdjustImagePreview.mockResolvedValue(undefined);
  svc.autoAdjustImage.mockResolvedValue({ brightness: 0.111, contrast: 0.222, gamma: 1.333, sharpen: 0.444 });
  svc.saveImagePreset.mockResolvedValue(undefined);
  svc.deleteImagePreset.mockResolvedValue(undefined);
  svc.traceImagePreview.mockResolvedValue({ paths: ['M10 10 L60 10 L60 60 Z'], source_width: 100, source_height: 100 });
  svc.cancelTraceImagePreview.mockResolvedValue(undefined);
  svc.traceImage.mockResolvedValue([]);
  projectSvc.applyAdjustImageDialog.mockResolvedValue({ object: null, layer: null });
});

afterEach(async () => {
  // Let pending loads (presets, source image) land inside act before unmounting.
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
  cleanup();
  vi.useRealTimers();
  useProjectStore.setState(initial.project, true);
  useMachineStore.setState(initial.machine, true);
  useNotificationStore.setState(initial.notification, true);
  vi.restoreAllMocks();
});

describe('Adjust image parity', () => {
  beforeEach(() => {
    seedAdjustProject();
  });

  it('opens as a named dialog with every heading, control and help text', async () => {
    const { dialog } = renderDialog(<AdjustImageDialog objectId="img1" onClose={vi.fn()} />);
    expect(dialog()).toHaveAccessibleName('Adjust Image');
    for (const text of ['Presets', 'Original', 'Processed']) {
      expect(screen.getAllByText(text).length, text).toBeGreaterThan(0);
    }
    expect(screen.getByText(/^Image settings$/i)).toBeInTheDocument();
    expect(screen.getByText(/^Layer settings$/i)).toBeInTheDocument();
    for (const name of ['Close', 'Cancel', 'OK', 'Reset All', 'Save', 'Delete', 'Zoom Out', 'Zoom In', 'Fit', 'Processed 1:1', 'Auto']) {
      expect(screen.getByRole('button', { name }), name).toBeInTheDocument();
    }
    for (const name of ['Dark material preview', 'Invert', 'Edge Enhance', 'Negative Image']) {
      expect(screen.getByRole('checkbox', { name }), name).toBeInTheDocument();
    }
    for (const name of ['Contrast', 'Brightness', 'Gamma', 'Threshold', 'Saturation', 'Sharpen', 'Enhance Radius', 'Enhance Amount', 'Enhance Denoise']) {
      expect(slider(name), name).toBeInTheDocument();
      expect(numberField(name), name).toBeInTheDocument();
    }
    expect(numberField('Line Interval (mm)')).toBeInTheDocument();
    expect(numberField('DPI')).toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: 'Presets' })).toBeInTheDocument();
    expect(modeSelect()).toBeInTheDocument();
    for (const id of ['adjust-submit', 'adjust-auto', 'adjust-pixel-sample', 'adjust-original-preview', 'adjust-processed-preview', 'invert-display-help', 'double-invert-warning']) {
      expect(screen.getByTestId(id), id).toBeInTheDocument();
    }
    expect(screen.getByTestId('invert-display-help')).toHaveTextContent('Preview only. The saved image and laser output are unchanged.');
    expect(screen.getByText(/Invert is saved with this image/)).toBeInTheDocument();
    expect(screen.getByTestId('double-invert-warning')).toHaveTextContent(/cancel each other for this image/);
    await waitFor(() => expect(screen.getByAltText('Original')).toHaveAttribute('src', 'blob:source'));
    await waitFor(() => expect(screen.getByAltText('Processed')).toHaveAttribute('src', 'data:image/png;base64,AAAA'));
    expect(screen.getByText('50 × 40')).toBeInTheDocument();
    expect(screen.getAllByText('100 × 80').length).toBeGreaterThan(0);
  });

  it('sends the exact preview request for the fixture and applies the exact payload', async () => {
    const onClose = vi.fn();
    renderDialog(<AdjustImageDialog objectId="img1" onClose={onClose} />);
    await waitFor(() => expect(svc.adjustImagePreview).toHaveBeenCalledTimes(1));
    expect(svc.adjustImagePreview).toHaveBeenCalledWith(FIXTURE_PREVIEW);

    fireEvent.click(screen.getByRole('button', { name: 'OK' }));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(projectSvc.applyAdjustImageDialog).toHaveBeenCalledTimes(1);
    expect(projectSvc.applyAdjustImageDialog).toHaveBeenCalledWith('img1', FIXTURE_ADJUSTMENTS, 'l1', FIXTURE_RASTER);
    expect(useProjectStore.getState().loadProject).toHaveBeenCalledWith({ invalidatePreview: true });
  });

  it('sends every slider and its number field in the preview request', async () => {
    vi.useFakeTimers();
    renderDialog(<AdjustImageDialog objectId="img1" onClose={vi.fn()} />);
    await settleAdjust();

    const cases: Array<[string, string, string, number]> = [
      ['Contrast', 'contrast', '0.45', 0.45],
      ['Brightness', 'brightness', '-0.35', -0.35],
      ['Gamma', 'gamma', '2.2', 2.2],
      ['Threshold', 'threshold', '97', 97],
      ['Saturation', 'saturation', '1.25', 1.25],
      ['Sharpen', 'sharpen', '0.7', 0.7],
      ['Enhance Radius', 'enhanceRadius', '4.5', 4.5],
      ['Enhance Amount', 'enhanceAmount', '2.5', 2.5],
      ['Enhance Denoise', 'enhanceDenoise', '1.7', 1.7],
    ];
    for (const [name, key, text, value] of cases) {
      fireEvent.change(slider(name), { target: { value: text } });
      await settleAdjust();
      expect(lastPreview()[key], `${name} slider`).toBe(value);
      expect(numberField(name).value, `${name} field follows slider`).toBe(text);
    }
    for (const [name, key] of cases) {
      fireEvent.change(numberField(name), { target: { value: '1' } });
      await settleAdjust();
      expect(lastPreview()[key], `${name} field`).toBe(1);
      expect(slider(name).value, `${name} slider follows field`).toBe('1');
    }
    // The threshold slider rounds to whole steps.
    fireEvent.change(numberField('Threshold'), { target: { value: '12.6' } });
    await settleAdjust();
    expect(lastPreview().threshold).toBe(13);
  });

  it('fires one preview request for one slider drag (debounced 300 ms)', async () => {
    vi.useFakeTimers();
    renderDialog(<AdjustImageDialog objectId="img1" onClose={vi.fn()} />);
    await settleAdjust();
    expect(svc.adjustImagePreview).toHaveBeenCalledTimes(1);
    svc.adjustImagePreview.mockClear();
    svc.cancelAdjustImagePreview.mockClear();

    for (const value of ['0.1', '0.2', '0.3', '0.4', '0.5']) {
      fireEvent.change(slider('Brightness'), { target: { value } });
      await act(async () => {
        vi.advanceTimersByTime(50);
      });
    }
    fireEvent.pointerUp(slider('Brightness'));
    expect(svc.adjustImagePreview).not.toHaveBeenCalled();
    await act(async () => {
      vi.advanceTimersByTime(249);
    });
    expect(svc.adjustImagePreview).not.toHaveBeenCalled();
    await settleAdjust();
    expect(svc.adjustImagePreview).toHaveBeenCalledTimes(1);
    expect(svc.adjustImagePreview).toHaveBeenCalledWith({ ...FIXTURE_PREVIEW, brightness: 0.5 });
    expect(svc.cancelAdjustImagePreview).toHaveBeenCalledTimes(5);
  });

  it('offers every image mode and sends each one exactly, with its own fields', async () => {
    vi.useFakeTimers();
    renderDialog(<AdjustImageDialog objectId="img1" onClose={vi.fn()} />);
    await settleAdjust();

    expect(modeOptions()).toEqual([
      { value: 'grayscale', label: 'Grayscale', disabled: false },
      { value: 'threshold', label: 'Threshold', disabled: false },
      { value: 'floyd_steinberg', label: 'Floyd-Steinberg', disabled: false },
      { value: 'ordered_dither', label: 'Ordered Dither', disabled: false },
      { value: 'stucki', label: 'Stucki', disabled: false },
      { value: 'jarvis', label: 'Jarvis', disabled: false },
      { value: 'sierra', label: 'Sierra', disabled: false },
      { value: 'atkinson', label: 'Atkinson', disabled: false },
      { value: 'halftone', label: 'Halftone', disabled: false },
      { value: 'newsprint', label: 'Newsprint', disabled: false },
      { value: 'sketch', label: 'Sketch', disabled: false },
    ]);
    expect(currentMode()).toBe('threshold');

    for (const { value } of modeOptions()) {
      pickMode(value);
      await settleAdjust();
      expect(currentMode()).toBe(value);
      expect(svc.adjustImagePreview).toHaveBeenLastCalledWith({ ...FIXTURE_PREVIEW, mode: value });
      expect(screen.queryByRole('slider', { name: 'Threshold' }) !== null, `${value} threshold`).toBe(value === 'threshold');
      expect(screen.queryByRole('spinbutton', { name: 'Cells per inch' }) !== null, `${value} cpi`).toBe(value === 'halftone');
      expect(screen.queryByRole('spinbutton', { name: 'Halftone angle' }) !== null, `${value} angle`).toBe(value === 'halftone');
      expect(screen.queryByRole('spinbutton', { name: 'Newsprint angle' }) !== null, `${value} np angle`).toBe(value === 'newsprint');
      expect(screen.queryByRole('spinbutton', { name: 'Frequency' }) !== null, `${value} freq`).toBe(value === 'newsprint');
    }

    pickMode('halftone');
    await settleAdjust();
    fireEvent.change(numberField('Cells per inch'), { target: { value: '33.4' } });
    fireEvent.change(numberField('Halftone angle'), { target: { value: '12.5' } });
    await settleAdjust();
    expect(svc.adjustImagePreview).toHaveBeenLastCalledWith({
      ...FIXTURE_PREVIEW, mode: 'halftone', halftoneCellsPerInch: 33, halftoneAngleDeg: 12.5,
    });

    pickMode('newsprint');
    await settleAdjust();
    fireEvent.change(numberField('Newsprint angle'), { target: { value: '15' } });
    fireEvent.change(numberField('Frequency'), { target: { value: '22' } });
    await settleAdjust();
    expect(svc.adjustImagePreview).toHaveBeenLastCalledWith({
      ...FIXTURE_PREVIEW, mode: 'newsprint', halftoneCellsPerInch: 33, halftoneAngleDeg: 12.5,
      newsprintAngleDeg: 15, newsprintFrequency: 22,
    });
  });

  it('re-picking the current mode sends no extra preview request', async () => {
    vi.useFakeTimers();
    renderDialog(<AdjustImageDialog objectId="img1" onClose={vi.fn()} />);
    await settleAdjust();
    svc.adjustImagePreview.mockClear();
    repickMode('threshold');
    await settleAdjust();
    expect(svc.adjustImagePreview).not.toHaveBeenCalled();
    expect(currentMode()).toBe('threshold');
  });

  it('shows Grayscale as unsupported and not choosable on a machine without grayscale', async () => {
    useMachineStore.setState({
      profiles: [makeMachineProfile({
        id: 'galvo-1',
        galvo: { field_width_mm: 110, field_height_mm: 110, sources: [{ id: 'fiber', kind: 'fiber' }] },
      } as never)],
      activeProfileId: 'galvo-1',
    });
    seedAdjustProject({ mode: 'grayscale' });
    renderDialog(<AdjustImageDialog objectId="img1" onClose={vi.fn()} />);
    expect(modeOptions()[0]).toEqual({
      value: 'grayscale',
      label: 'Grayscale · Unsupported on this machine',
      disabled: true,
    });
    expect(currentMode()).toBe('grayscale');
    await flushLoads();
  });

  it('line interval and DPI convert into each other and reach the request', async () => {
    vi.useFakeTimers();
    renderDialog(<AdjustImageDialog objectId="img1" onClose={vi.fn()} />);
    await settleAdjust();
    expect(numberField('Line Interval (mm)').value).toBe('0.2');
    expect(numberField('DPI').value).toBe('127');

    fireEvent.change(numberField('DPI'), { target: { value: '254' } });
    await settleAdjust();
    expect(numberField('Line Interval (mm)').value).toBe('0.1');
    expect(svc.adjustImagePreview).toHaveBeenLastCalledWith({ ...FIXTURE_PREVIEW, dpi: 254 });

    fireEvent.change(numberField('Line Interval (mm)'), { target: { value: '0.05' } });
    await settleAdjust();
    expect(numberField('DPI').value).toBe('508');
    expect(svc.adjustImagePreview).toHaveBeenLastCalledWith({ ...FIXTURE_PREVIEW, dpi: 508 });
  });

  it('keeps Invert and Negative Image exclusive and sends both in the request', async () => {
    vi.useFakeTimers();
    renderDialog(<AdjustImageDialog objectId="img1" onClose={vi.fn()} />);
    await settleAdjust();
    const invert = screen.getByRole('checkbox', { name: 'Invert' });
    const negative = screen.getByRole('checkbox', { name: 'Negative Image' });
    const edge = screen.getByRole('checkbox', { name: 'Edge Enhance' });
    expect(invert).toBeChecked();
    expect(negative).toBeChecked();
    expect(edge).toBeChecked();

    fireEvent.click(edge);
    await settleAdjust();
    expect(svc.adjustImagePreview).toHaveBeenLastCalledWith({ ...FIXTURE_PREVIEW, edgeEnhance: false });

    fireEvent.click(invert);
    fireEvent.click(invert);
    await settleAdjust();
    expect(invert).toBeChecked();
    expect(negative).not.toBeChecked();
    expect(screen.queryByTestId('double-invert-warning')).toBeNull();
    expect(svc.adjustImagePreview).toHaveBeenLastCalledWith({ ...FIXTURE_PREVIEW, edgeEnhance: false, negative: false });

    fireEvent.click(negative);
    await settleAdjust();
    expect(negative).toBeChecked();
    expect(invert).not.toBeChecked();
    expect(svc.adjustImagePreview).toHaveBeenLastCalledWith({ ...FIXTURE_PREVIEW, edgeEnhance: false, invert: false });
  });

  it('hides threshold, saturation, sharpen and the image checkboxes by pass-through', async () => {
    seedAdjustProject({ pass_through: true, mode: 'floyd_steinberg' });
    renderDialog(<AdjustImageDialog objectId="img1" onClose={vi.fn()} />);
    expect(slider('Threshold')).toBeInTheDocument();
    expect(screen.queryByRole('slider', { name: 'Saturation' })).toBeNull();
    expect(screen.queryByRole('slider', { name: 'Sharpen' })).toBeNull();
    expect(screen.queryByRole('checkbox', { name: 'Invert' })).toBeNull();
    expect(screen.queryByRole('checkbox', { name: 'Edge Enhance' })).toBeNull();
    await waitFor(() => expect(svc.adjustImagePreview).toHaveBeenCalledWith(
      expect.objectContaining({ passThrough: true, mode: 'floyd_steinberg' }),
    ));
  });

  it('3D Sliced: lists the mode, disables tone controls, keeps layer controls, applies depth settings', async () => {
    seedAdjustProject({
      mode: 'depth_map',
      line_interval_mm: 0.03,
      dpi: 847,
      depth_layers: 300,
      depth_start_layer: 5,
      depth_focus_step_mm: 0.02,
      round_angle_step_deg: 15,
      depth_cleanup: { every_n_passes: 2, whole_image: false, speed_mm_min: 180000, power_percent: 25, line_interval_mm: 0.03 },
    });
    const onClose = vi.fn();
    renderDialog(<AdjustImageDialog objectId="img1" onClose={onClose} />);
    expect(last(modeOptions())).toEqual({ value: 'depth_map', label: '3D Sliced (Experimental)', disabled: false });
    expect(currentMode()).toBe('depth_map');
    expect(screen.getByText(/Image adjustments do not apply to 3D Sliced images/)).toBeInTheDocument();
    for (const name of ['Contrast', 'Brightness', 'Gamma', 'Saturation', 'Sharpen', 'Enhance Radius', 'Enhance Amount', 'Enhance Denoise']) {
      expect(slider(name), name).toBeDisabled();
      expect(numberField(name), name).toBeDisabled();
    }
    expect(screen.getByRole('checkbox', { name: 'Invert' })).toBeDisabled();
    expect(screen.getByRole('checkbox', { name: 'Edge Enhance' })).toBeDisabled();
    expect(screen.getByTestId('adjust-auto')).toBeDisabled();
    expect(screen.getByRole('checkbox', { name: 'Negative Image' })).toBeEnabled();
    expect(modeSelect()).toBeEnabled();
    expect(numberField('DPI')).toBeEnabled();
    await waitFor(() => expect(svc.adjustImagePreview).toHaveBeenCalledWith(
      expect.objectContaining({ mode: 'depth_map', dpi: 847 }),
    ));

    fireEvent.click(screen.getByRole('button', { name: 'OK' }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(projectSvc.applyAdjustImageDialog).toHaveBeenCalledWith('img1', FIXTURE_ADJUSTMENTS, 'l1', {
      ...FIXTURE_RASTER,
      dpi: 847,
      mode: 'depth_map',
      line_interval_mm: 0.03,
      depth_layers: 300,
      depth_start_layer: 5,
      depth_focus_step_mm: 0.02,
      round_angle_step_deg: 15,
      depth_cleanup: { every_n_passes: 2, whole_image: false, speed_mm_min: 180000, power_percent: 25, line_interval_mm: 0.03 },
    });
  });

  it('Reset All restores every default and applies them exactly', async () => {
    const onClose = vi.fn();
    renderDialog(<AdjustImageDialog objectId="img1" onClose={onClose} />);
    fireEvent.click(screen.getByRole('button', { name: 'Reset All' }));
    expect(currentMode()).toBe('grayscale');
    expect(currentPreset()).toBe('');
    fireEvent.click(screen.getByRole('button', { name: 'OK' }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(projectSvc.applyAdjustImageDialog).toHaveBeenCalledWith(
      'img1',
      {
        brightness: 0, contrast: 0, gamma: 1, invert: false, threshold: 128, saturation: 1,
        sharpen: 0, edge_enhance: false, enhance_radius: 0, enhance_amount: 0, enhance_denoise: 0,
      },
      'l1',
      {
        ...FIXTURE_RASTER,
        dpi: 254,
        mode: 'grayscale',
        line_interval_mm: 0.1,
        halftone_cells_per_inch: 10,
        halftone_angle_deg: 0,
        newsprint_angle_deg: 45,
        newsprint_frequency: 10,
        invert: false,
      },
    );
  });

  it('Auto fills the tone sliders from the backend suggestion', async () => {
    renderDialog(<AdjustImageDialog objectId="img1" onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('adjust-auto'));
    await waitFor(() => expect(slider('Brightness').value).toBe('0.11'));
    expect(svc.autoAdjustImage).toHaveBeenCalledWith('img1');
    expect(slider('Contrast').value).toBe('0.22');
    expect(slider('Gamma').value).toBe('1.33');
    expect(slider('Sharpen').value).toBe('0.44');
  });

  it('presets: lists, applies, saves with the exact payload, deletes, and re-picking keeps edits', async () => {
    vi.useFakeTimers();
    svc.getImagePresets.mockResolvedValue([PRESET_A]);
    renderDialog(<AdjustImageDialog objectId="img1" onClose={vi.fn()} />);
    await settleAdjust();
    expect(presetOptions()).toEqual([
      { value: '', label: 'Select...' },
      { value: 'Preset A', label: 'Preset A' },
    ]);
    expect(screen.getByRole('button', { name: 'Delete' })).toBeDisabled();

    pickPreset('Preset A');
    await settleAdjust();
    expect(currentPreset()).toBe('Preset A');
    expect(screen.getByRole('button', { name: 'Delete' })).toBeEnabled();
    expect(svc.adjustImagePreview).toHaveBeenLastCalledWith({
      ...FIXTURE_PREVIEW,
      brightness: -0.4, contrast: 0.5, gamma: 0.8, invert: false, threshold: 200, saturation: 0.5,
      sharpen: 0.25, edgeEnhance: false, enhanceRadius: 3, enhanceAmount: 0.5, enhanceDenoise: 2,
    });

    // An edit after choosing the preset survives picking the same preset again.
    fireEvent.change(slider('Brightness'), { target: { value: '0.9' } });
    await settleAdjust();
    svc.adjustImagePreview.mockClear();
    repickPreset('Preset A');
    await settleAdjust();
    expect(currentPreset()).toBe('Preset A');
    expect(slider('Brightness').value).toBe('0.9');
    expect(svc.adjustImagePreview).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    const name = screen.getByRole('textbox', { name: 'Name' });
    expect(name).toHaveFocus();
    expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
    expect(screen.getByTestId('adjust-save-preset-confirm')).toBeDisabled();
    fireEvent.change(name, { target: { value: '  Mine  ' } });
    fireEvent.click(screen.getByTestId('adjust-save-preset-confirm'));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(svc.saveImagePreset).toHaveBeenCalledWith('Mine', {
      brightness: 0.9, contrast: 0.5, gamma: 0.8, invert: false, threshold: 200, saturation: 0.5,
      sharpen: 0.25, edge_enhance: false, enhance_radius: 3, enhance_amount: 0.5, enhance_denoise: 2,
    });

    pickPreset('Preset A');
    fireEvent.click(screen.getByRole('button', { name: 'Delete' }));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(svc.deleteImagePreset).toHaveBeenCalledWith('Preset A');
    expect(currentPreset()).toBe('');
  });

  it('the preset name field: Enter saves, Escape cancels without closing, Cancel hides it', async () => {
    const onClose = vi.fn();
    renderDialog(<AdjustImageDialog objectId="img1" onClose={onClose} />);
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    fireEvent.keyDown(screen.getByRole('textbox', { name: 'Name' }), { key: 'Escape' });
    expect(screen.queryByRole('textbox', { name: 'Name' })).toBeNull();
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    // The name row's own Cancel comes before the footer Cancel.
    const cancels = screen.getAllByRole('button', { name: 'Cancel' });
    expect(cancels).toHaveLength(2);
    fireEvent.click(cancels[0]);
    expect(screen.queryByRole('textbox', { name: 'Name' })).toBeNull();
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    fireEvent.change(screen.getByRole('textbox', { name: 'Name' }), { target: { value: 'Quick' } });
    fireEvent.keyDown(screen.getByRole('textbox', { name: 'Name' }), { key: 'Enter' });
    await waitFor(() => expect(svc.saveImagePreset).toHaveBeenCalledWith('Quick', FIXTURE_ADJUSTMENTS));
    await waitFor(() => expect(screen.queryByRole('textbox', { name: 'Name' })).toBeNull());
  });

  it('before and after: zoom, fit, 1:1 sample, wheel and drag pan, invert display', async () => {
    renderDialog(<AdjustImageDialog objectId="img1" onClose={vi.fn()} />);
    await waitFor(() => expect(screen.getByAltText('Processed')).toBeInTheDocument());
    const fit = screen.getByRole('button', { name: 'Fit' });
    expect(screen.getByText('100%')).toBeInTheDocument();
    expect(fit).toHaveAttribute('aria-pressed', 'true');

    fireEvent.click(screen.getByRole('button', { name: 'Zoom In' }));
    expect(screen.getByText('120%')).toBeInTheDocument();
    expect(fit).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(screen.getByRole('button', { name: 'Zoom Out' }));
    expect(screen.getByText('100%')).toBeInTheDocument();
    fireEvent.wheel(screen.getByTestId('adjust-processed-preview'), { deltaY: -100 });
    expect(screen.getByText('115%')).toBeInTheDocument();
    fireEvent.click(fit);
    expect(screen.getByText('100%')).toBeInTheDocument();

    // jsdom has no PointerEvent; a MouseEvent with a pointer id stands in.
    class TestPointerEvent extends MouseEvent {
      pointerId: number;
      constructor(type: string, init: MouseEventInit & { pointerId?: number } = {}) {
        super(type, init);
        this.pointerId = init.pointerId ?? 0;
      }
    }
    vi.stubGlobal('PointerEvent', TestPointerEvent);
    const pane = screen.getByTestId('adjust-original-preview');
    pane.setPointerCapture = vi.fn();
    pane.hasPointerCapture = vi.fn().mockReturnValue(true);
    pane.releasePointerCapture = vi.fn();
    fireEvent.pointerDown(pane, { button: 0, pointerId: 1, clientX: 10, clientY: 10 });
    fireEvent.pointerMove(pane, { pointerId: 1, clientX: 20, clientY: 15 });
    fireEvent.pointerUp(pane, { pointerId: 1, clientX: 40, clientY: 30 });
    expect(screen.getByAltText('Original').style.transform).toContain('translate(30px, 20px)');
    expect(screen.getByAltText('Processed').style.transform).toContain('translate(30px, 20px)');
    expect(fit).toHaveAttribute('aria-pressed', 'false');
    vi.unstubAllGlobals();

    const invertDisplay = screen.getByRole('checkbox', { name: 'Dark material preview' });
    expect(invertDisplay).not.toBeChecked();
    fireEvent.click(invertDisplay);
    expect(screen.getByAltText('Processed').style.filter).toBe('invert(1)');
    expect(screen.getByAltText('Original').style.filter).toBe('');

    const sample = screen.getByTestId('adjust-pixel-sample');
    expect(sample).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(sample);
    expect(sample).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByText('100%')).toBeInTheDocument();
    await waitFor(() => expect(svc.adjustImagePreview).toHaveBeenLastCalledWith({ ...FIXTURE_PREVIEW, pixelSample: true }));
  });

  it('shows source and preview failures inline with a Refresh that retries', async () => {
    useProjectStore.setState({ loadAssetData: vi.fn().mockRejectedValueOnce(new Error('asset gone')).mockResolvedValue('blob:source') });
    svc.adjustImagePreview.mockRejectedValueOnce(new Error('preview failed'));
    renderDialog(<AdjustImageDialog objectId="img1" onClose={vi.fn()} />);
    await waitFor(() => expect(screen.getAllByRole('alert')).toHaveLength(2));
    expect(screen.getAllByRole('alert').map((a) => a.textContent).join(' ')).toMatch(/asset gone.*preview failed|preview failed.*asset gone/);
    const refresh = screen.getAllByRole('button', { name: 'Refresh' });
    expect(refresh).toHaveLength(2);
    fireEvent.click(refresh[0]);
    fireEvent.click(refresh[1]);
    await waitFor(() => expect(screen.queryAllByRole('alert')).toHaveLength(0));
  });

  it('dismissal: Escape and both close buttons close, the backdrop does not', async () => {
    const onClose = vi.fn();
    renderDialog(<AdjustImageDialog objectId="img1" onClose={onClose} />);
    fireEvent.click(screen.getByTestId('adjust-image-dialog-backdrop'));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(onClose).toHaveBeenCalledTimes(2);
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(onClose).toHaveBeenCalledTimes(3);
    await act(async () => Promise.resolve());
  });

  it('dismissal while applying: Escape does nothing, both close buttons and OK are disabled', async () => {
    let finish: (() => void) | undefined;
    projectSvc.applyAdjustImageDialog.mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }));
    const onClose = vi.fn();
    renderDialog(<AdjustImageDialog objectId="img1" onClose={onClose} />);
    fireEvent.click(screen.getByTestId('adjust-submit'));
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole('button', { name: 'Close' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Cancel' })).toBeDisabled();
    expect(screen.getByTestId('adjust-submit')).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Reset All' })).toBeDisabled();
    expect(modeSelect()).toBeDisabled();
    expect(screen.getByRole('combobox', { name: 'Presets' })).toBeDisabled();
    await act(async () => {
      finish?.();
      await Promise.resolve();
    });
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });
});

// ---------------------------------------------------------------------------

type CtxEvent = [string, ...unknown[]];

function recordingContext(events: CtxEvent[]) {
  const ctx: Record<string, unknown> = {};
  for (const name of ['clearRect', 'drawImage', 'fillRect', 'save', 'restore', 'setTransform', 'translate', 'scale', 'stroke', 'strokeRect']) {
    ctx[name] = (...args: unknown[]) => events.push([name, ...args]);
  }
  for (const prop of ['fillStyle', 'strokeStyle', 'lineWidth', 'globalAlpha']) {
    Object.defineProperty(ctx, prop, { set: (value: unknown) => events.push([prop, value]), get: () => undefined });
  }
  return ctx;
}

class LoadingImage {
  onload: (() => void) | null = null;
  onerror: (() => void) | null = null;
  set src(_value: string) {
    queueMicrotask(() => this.onload?.());
  }
}

const TRACE_DEFAULT_ARGS = ['obj-1', 128, 0, 2, 1, 0.2, false, false] as const;

function lastTracePreview(): unknown[] {
  const calls = svc.traceImagePreview.mock.calls;
  return calls[calls.length - 1];
}

async function settleTrace() {
  await act(async () => {
    vi.advanceTimersByTime(500);
  });
  await act(async () => {
    await Promise.resolve();
  });
}

/** jsdom does not inherit custom properties: answer one token as the theme would. */
function stubToken(name: string, value: string) {
  const original = window.getComputedStyle.bind(window);
  vi.spyOn(window, 'getComputedStyle').mockImplementation((element, pseudo) => {
    const style = original(element, pseudo);
    const read = style.getPropertyValue.bind(style);
    return new Proxy(style, {
      get(target, key) {
        if (key === 'getPropertyValue') return (prop: string) => (prop === name ? value : read(prop));
        const field = Reflect.get(target, key);
        return typeof field === 'function' ? field.bind(target) : field;
      },
    });
  });
}

function translationsTo(events: CtxEvent[], x: number, y: number): boolean {
  return events.some(([name, ex, ey]) => name === 'translate' && Math.abs((ex as number) - x) < 0.01 && Math.abs((ey as number) - y) < 0.01);
}

describe('Trace image parity', () => {
  let events: CtxEvent[];
  const originalImage = globalThis.Image;

  beforeEach(() => {
    seedTraceProject();
    events = [];
    HTMLCanvasElement.prototype.getContext = vi.fn().mockReturnValue(recordingContext(events)) as never;
    globalThis.Path2D = vi.fn().mockImplementation(function () {
      return { moveTo: vi.fn(), lineTo: vi.fn(), quadraticCurveTo: vi.fn(), bezierCurveTo: vi.fn(), closePath: vi.fn() };
    }) as never;
    globalThis.Image = LoadingImage as never;
  });

  afterEach(() => {
    globalThis.Image = originalImage;
  });

  it('opens as a named dialog with every control', async () => {
    const { dialog } = renderDialog(<TraceImageDialog objectId="obj-1" onClose={vi.fn()} />);
    expect(dialog()).toHaveAccessibleName('Trace Image');
    for (const name of ['Threshold', 'Cutoff', 'Ignore Less Than', 'Smoothness', 'Optimize']) {
      expect(slider(name), name).toBeInTheDocument();
      expect(numberField(name), name).toBeInTheDocument();
    }
    for (const name of ['Trace Transparency', 'Sketch Trace', 'Delete image after trace', 'Fade Image', 'Show Points']) {
      expect(screen.getByRole('checkbox', { name }), name).toBeInTheDocument();
    }
    expect(screen.getByRole('checkbox', { name: 'Delete image after trace' })).toBeChecked();
    expect(screen.getByRole('checkbox', { name: 'Fade Image' })).toBeChecked();
    expect(screen.getByRole('checkbox', { name: 'Show Points' })).not.toBeChecked();
    for (const name of ['Close', 'Cancel', 'OK', 'Reset', 'Zoom Out', 'Zoom In', 'Fit', '100%', 'Clear Boundary']) {
      expect(screen.getByRole('button', { name }), name).toBeInTheDocument();
    }
    expect(screen.getByRole('button', { name: 'Clear Boundary' })).toBeDisabled();
    expect(screen.getByText('Drag to select a trace area. Hold Space and drag to pan.')).toBeInTheDocument();
    for (const id of ['trace-submit', 'trace-zoom-in', 'trace-zoom-out', 'trace-zoom-reset', 'trace-zoom-100', 'trace-zoom-label', 'trace-preview-frame', 'trace-preview-canvas', 'trace-clear-boundary', 'trace-threshold']) {
      expect(screen.getByTestId(id), id).toBeInTheDocument();
    }
    await flushLoads();
  });

  it('sends the exact preview request and the exact trace call for the defaults', async () => {
    vi.useFakeTimers();
    const onClose = vi.fn();
    renderDialog(<TraceImageDialog objectId="obj-1" onClose={onClose} />);
    await settleTrace();
    expect(svc.traceImagePreview).toHaveBeenCalledTimes(1);
    expect(svc.traceImagePreview).toHaveBeenCalledWith(...TRACE_DEFAULT_ARGS, expect.any(Number), null);
    expect(screen.getByText('1 path found')).toBeInTheDocument();

    fireEvent.click(screen.getByTestId('trace-submit'));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(svc.traceImage).toHaveBeenCalledTimes(1);
    expect(svc.traceImage).toHaveBeenCalledWith(...TRACE_DEFAULT_ARGS, true, null);
  });

  it('sends every threshold control, from its slider and its number field, with the same clamps', async () => {
    vi.useFakeTimers();
    renderDialog(<TraceImageDialog objectId="obj-1" onClose={vi.fn()} />);
    await settleTrace();

    fireEvent.change(slider('Threshold'), { target: { value: '150' } });
    await settleTrace();
    expect(lastTracePreview()).toEqual(['obj-1', 150, 0, 2, 1, 0.2, false, false, expect.any(Number), null]);
    expect(numberField('Threshold').value).toBe('150');

    fireEvent.change(numberField('Cutoff'), { target: { value: '40' } });
    await settleTrace();
    expect(lastTracePreview()).toEqual(['obj-1', 150, 40, 2, 1, 0.2, false, false, expect.any(Number), null]);
    expect(slider('Cutoff').value).toBe('40');

    // Threshold never drops below Cutoff, Cutoff never rises above Threshold.
    expect(slider('Threshold')).toHaveAttribute('min', '40');
    expect(slider('Cutoff')).toHaveAttribute('max', '150');
    fireEvent.change(numberField('Threshold'), { target: { value: '10' } });
    await settleTrace();
    expect(lastTracePreview()[1]).toBe(40);
    fireEvent.change(numberField('Cutoff'), { target: { value: '200' } });
    await settleTrace();
    expect(lastTracePreview()[2]).toBe(40);

    fireEvent.change(slider('Ignore Less Than'), { target: { value: '7' } });
    fireEvent.change(numberField('Smoothness'), { target: { value: '0.5' } });
    fireEvent.change(slider('Optimize'), { target: { value: '1.25' } });
    await settleTrace();
    expect(lastTracePreview()).toEqual(['obj-1', 40, 40, 7, 0.5, 1.25, false, false, expect.any(Number), null]);
    fireEvent.change(numberField('Ignore Less Than'), { target: { value: '3.6' } });
    await settleTrace();
    expect(lastTracePreview()[3]).toBe(4);

    fireEvent.click(screen.getByRole('button', { name: 'Reset' }));
    await settleTrace();
    expect(lastTracePreview()).toEqual([...TRACE_DEFAULT_ARGS, expect.any(Number), null]);
  });

  it('fires one preview request for one slider drag (debounced 500 ms)', async () => {
    vi.useFakeTimers();
    renderDialog(<TraceImageDialog objectId="obj-1" onClose={vi.fn()} />);
    await settleTrace();
    svc.traceImagePreview.mockClear();
    svc.cancelTraceImagePreview.mockClear();
    for (const value of ['130', '140', '150', '160']) {
      fireEvent.change(slider('Threshold'), { target: { value } });
      await act(async () => {
        vi.advanceTimersByTime(100);
      });
    }
    fireEvent.pointerUp(slider('Threshold'));
    await act(async () => {
      vi.advanceTimersByTime(399);
    });
    expect(svc.traceImagePreview).not.toHaveBeenCalled();
    await settleTrace();
    expect(svc.traceImagePreview).toHaveBeenCalledTimes(1);
    expect(svc.traceImagePreview).toHaveBeenCalledWith('obj-1', 160, 0, 2, 1, 0.2, false, false, expect.any(Number), null);
    expect(svc.cancelTraceImagePreview).toHaveBeenCalledTimes(4);
  });

  it('sends both trace modes and Delete image in the requests', async () => {
    vi.useFakeTimers();
    renderDialog(<TraceImageDialog objectId="obj-1" onClose={vi.fn()} />);
    await settleTrace();
    fireEvent.click(screen.getByRole('checkbox', { name: 'Trace Transparency' }));
    await settleTrace();
    expect(lastTracePreview()).toEqual(['obj-1', 128, 0, 2, 1, 0.2, true, false, expect.any(Number), null]);
    fireEvent.click(screen.getByRole('checkbox', { name: 'Sketch Trace' }));
    await settleTrace();
    expect(lastTracePreview()).toEqual(['obj-1', 128, 0, 2, 1, 0.2, true, true, expect.any(Number), null]);
    fireEvent.click(screen.getByRole('checkbox', { name: 'Delete image after trace' }));
    fireEvent.click(screen.getByTestId('trace-submit'));
    await act(async () => {
      await Promise.resolve();
    });
    expect(svc.traceImage).toHaveBeenCalledWith('obj-1', 128, 0, 2, 1, 0.2, true, true, false, null);
  });

  it('zoom buttons, wheel zoom, fit and 100% work as before', async () => {
    renderDialog(<TraceImageDialog objectId="obj-1" onClose={vi.fn()} />);
    const label = screen.getByTestId('trace-zoom-label');
    // jsdom measures the preview as 1 x 1 px, so fit is 1% for a 100 px image.
    expect(label).toHaveTextContent('1%');
    const fit = screen.getByRole('button', { name: 'Fit' });
    expect(fit).toHaveAttribute('aria-pressed', 'true');
    fireEvent.click(screen.getByRole('button', { name: 'Zoom In' }));
    expect(fit).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(screen.getByRole('button', { name: 'Zoom Out' }));
    expect(fit).toHaveAttribute('aria-pressed', 'true');
    fireEvent.wheel(screen.getByTestId('trace-preview-frame'), { deltaY: -100, clientX: 0, clientY: 0 });
    expect(fit).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(fit);
    expect(fit).toHaveAttribute('aria-pressed', 'true');
    // 100% asks for 1:1, clamped to the 16x zoom limit.
    fireEvent.click(screen.getByRole('button', { name: '100%' }));
    expect(label).toHaveTextContent('16%');
    expect(screen.getByRole('button', { name: '100%' })).toHaveAttribute('aria-pressed', 'false');
    await act(async () => Promise.resolve());
  });

  it('Space-pan still works when a button inside the dialog has focus', async () => {
    renderDialog(<TraceImageDialog objectId="obj-1" onClose={vi.fn()} />);
    await waitFor(() => expect(svc.traceImagePreview).toHaveBeenCalled(), { timeout: 3000 });
    const fit = screen.getByRole('button', { name: 'Fit' });
    act(() => fit.focus());
    expect(fit).toHaveFocus();
    const frame = screen.getByTestId('trace-preview-frame');
    events.length = 0;
    fireEvent.keyDown(fit, { code: 'Space', key: ' ' });
    fireEvent.mouseDown(frame, { button: 0, clientX: 100, clientY: 100 });
    fireEvent.mouseMove(window, { clientX: 150, clientY: 130 });
    fireEvent.mouseUp(window, { clientX: 150, clientY: 130 });
    fireEvent.keyUp(fit, { code: 'Space', key: ' ' });
    await waitFor(() => expect(translationsTo(events, 50.5, 30.5)).toBe(true));
    // Panning never creates a boundary.
    expect(screen.getByRole('button', { name: 'Clear Boundary' })).toBeDisabled();
  });

  it('dragging selects a boundary sent with preview and trace, and Clear Boundary removes it', async () => {
    vi.useFakeTimers();
    renderDialog(<TraceImageDialog objectId="obj-1" onClose={vi.fn()} />);
    await settleTrace();
    const frame = screen.getByTestId('trace-preview-frame');
    await act(async () => {
      fireEvent.mouseDown(frame, { button: 0, clientX: 0.25, clientY: 0.25 });
      fireEvent.mouseMove(window, { clientX: 0.75, clientY: 0.75 });
      fireEvent.mouseUp(window, { clientX: 0.75, clientY: 0.75 });
    });
    await settleTrace();
    const boundary = { x: 25, y: 25, width: 50, height: 50 };
    expect(lastTracePreview()).toEqual([...TRACE_DEFAULT_ARGS, expect.any(Number), boundary]);
    expect(screen.getByRole('button', { name: 'Clear Boundary' })).toBeEnabled();
    fireEvent.click(screen.getByRole('button', { name: 'Clear Boundary' }));
    await settleTrace();
    expect(lastTracePreview()).toEqual([...TRACE_DEFAULT_ARGS, expect.any(Number), null]);
  });

  it('draws with the same colours in the same roles', async () => {
    vi.useFakeTimers();
    renderDialog(<TraceImageDialog objectId="obj-1" onClose={vi.fn()} />);
    await settleTrace();
    await act(async () => {
      await Promise.resolve();
    });

    const frame = screen.getByTestId('trace-preview-frame');
    // Transparency checkerboard behind the image.
    expect(frame.style.backgroundImage).toContain('#808080');
    expect(frame.style.backgroundColor).toBe('rgb(160, 160, 160)');

    // Faded source image.
    const drawIndex = events.findIndex(([name]) => name === 'drawImage');
    expect(drawIndex).toBeGreaterThan(-1);
    expect(last(events.slice(0, drawIndex).filter(([name]) => name === 'globalAlpha'))).toEqual(['globalAlpha', 0.4]);

    // Traced paths: the accent token, with a fallback when it cannot be read.
    const strokeIndex = events.findIndex(([name]) => name === 'stroke');
    expect(last(events.slice(0, strokeIndex).filter(([name]) => name === 'strokeStyle'))).toEqual(['strokeStyle', '#22d3ee']);

    // Fade off draws the image at full strength.
    events.length = 0;
    fireEvent.click(screen.getByRole('checkbox', { name: 'Fade Image' }));
    await act(async () => Promise.resolve());
    const opaqueIndex = events.findIndex(([name]) => name === 'drawImage');
    expect(last(events.slice(0, opaqueIndex).filter(([name]) => name === 'globalAlpha'))).toEqual(['globalAlpha', 1]);

    // Node markers: white fill, dark outline.
    events.length = 0;
    fireEvent.click(screen.getByRole('checkbox', { name: 'Show Points' }));
    await act(async () => Promise.resolve());
    const markerIndex = events.findIndex(([name]) => name === 'fillRect');
    const before = events.slice(0, markerIndex);
    expect(last(before.filter(([name]) => name === 'fillStyle'))).toEqual(['fillStyle', '#ffffff']);
    expect(last(before.filter(([name]) => name === 'strokeStyle'))).toEqual(['strokeStyle', 'rgba(0, 0, 0, 0.75)']);

    // Boundary: shade outside it, cyan edge.
    fireEvent.click(screen.getByRole('checkbox', { name: 'Show Points' }));
    await act(async () => {
      fireEvent.mouseDown(frame, { button: 0, clientX: 0.25, clientY: 0.25 });
      fireEvent.mouseMove(window, { clientX: 0.75, clientY: 0.75 });
    });
    const edgeIndex = events.map(([name]) => name).lastIndexOf('strokeRect');
    const shadeIndex = events.map(([name]) => name).lastIndexOf('fillRect');
    expect(last(events.slice(0, shadeIndex).filter(([name]) => name === 'fillStyle'))).toEqual(['fillStyle', 'rgba(0, 0, 0, 0.45)']);
    expect(last(events.slice(0, edgeIndex).filter(([name]) => name === 'strokeStyle'))).toEqual(['strokeStyle', '#00e5ff']);
    await act(async () => {
      fireEvent.mouseUp(window, { clientX: 0.75, clientY: 0.75 });
    });
  });

  it('strokes the traced paths in the accent token when it can be read', async () => {
    vi.useFakeTimers();
    stubToken('--bb-accent', '1 2 3');
    renderDialog(<TraceImageDialog objectId="obj-1" onClose={vi.fn()} />);
    await settleTrace();
    const strokeIndex = events.findIndex(([name]) => name === 'stroke');
    expect(strokeIndex).toBeGreaterThan(-1);
    expect(last(events.slice(0, strokeIndex).filter(([name]) => name === 'strokeStyle'))).toEqual(['strokeStyle', 'rgb(1 2 3)']);
  });

  it('follows a theme switch without reopening: the paths take the new accent', async () => {
    vi.useFakeTimers();
    stubToken('--bb-accent', '1 2 3');
    renderDialog(<TraceImageDialog objectId="obj-1" onClose={vi.fn()} />);
    await settleTrace();
    vi.restoreAllMocks();
    stubToken('--bb-accent', '4 5 6');
    events.length = 0;
    const before = useResolvedUiThemeStore.getState().resolved;
    act(() => {
      useResolvedUiThemeStore.setState({ resolved: before === 'light' ? 'dark' : 'light' });
    });
    const strokeIndex = events.findIndex(([name]) => name === 'stroke');
    expect(strokeIndex).toBeGreaterThan(-1);
    expect(last(events.slice(0, strokeIndex).filter(([name]) => name === 'strokeStyle'))).toEqual(['strokeStyle', 'rgb(4 5 6)']);
    act(() => {
      useResolvedUiThemeStore.setState({ resolved: before });
    });
  });

  it('shows preview failures inline with a Refresh that retries', async () => {
    vi.useFakeTimers();
    svc.traceImagePreview.mockRejectedValueOnce(new Error('preview failed'));
    renderDialog(<TraceImageDialog objectId="obj-1" onClose={vi.fn()} />);
    await settleTrace();
    expect(screen.getByRole('alert')).toHaveTextContent('Failed to trace image: preview failed');
    fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
    await settleTrace();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.getByText('1 path found')).toBeInTheDocument();
  });

  it('dismissal: Escape, the backdrop and both close buttons close', async () => {
    const onClose = vi.fn();
    renderDialog(<TraceImageDialog objectId="obj-1" onClose={onClose} />);
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByTestId('trace-dialog-backdrop'));
    expect(onClose).toHaveBeenCalledTimes(2);
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(onClose).toHaveBeenCalledTimes(3);
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(onClose).toHaveBeenCalledTimes(4);
    await act(async () => Promise.resolve());
  });

  it('dismissal while tracing: nothing closes, the buttons and controls are disabled', async () => {
    let finish: ((value: never[]) => void) | undefined;
    svc.traceImage.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const onClose = vi.fn();
    renderDialog(<TraceImageDialog objectId="obj-1" onClose={onClose} />);
    fireEvent.click(screen.getByTestId('trace-submit'));
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
    fireEvent.click(screen.getByTestId('trace-dialog-backdrop'));
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole('button', { name: 'Close' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Cancel' })).toBeDisabled();
    expect(screen.getByTestId('trace-submit')).toBeDisabled();
    expect(screen.getByTestId('trace-submit')).toHaveTextContent('Tracing...');
    expect(screen.getByRole('button', { name: 'Reset' })).toBeDisabled();
    expect(slider('Threshold')).toBeDisabled();
    expect(screen.getByRole('checkbox', { name: 'Delete image after trace' })).toBeDisabled();
    expect(screen.getByRole('checkbox', { name: 'Sketch Trace' })).toBeDisabled();
    await act(async () => {
      finish?.([]);
      await Promise.resolve();
    });
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });
});

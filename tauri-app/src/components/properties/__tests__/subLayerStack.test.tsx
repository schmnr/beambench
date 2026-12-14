import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen, cleanup, fireEvent, act, within } from '@testing-library/react';
import { SubLayerStack } from '../SubLayerStack';
import { LayerList } from '../../layers/LayerList';
import { useProjectStore } from '../../../stores/projectStore';
import {
  makeLayer,
  makeProject,
  makeRasterSettings,
  makeVectorSettings,
} from '../../../test-utils/projectFixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialState = useProjectStore.getState();

afterEach(() => {
  cleanup();
  useProjectStore.setState(initialState, true);
});

describe('SubLayerStack', () => {
  it('keeps output and reset controls available for a single cut entry', () => {
    const layer = makeLayer({ id: 'l1' });
    layer.entries[0].output_enabled = false;
    const updateCutEntry = vi.fn();
    const resetCutEntryToDefaults = vi.fn();
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
      selectedLayerId: 'l1',
      updateCutEntry,
      resetCutEntryToDefaults,
    });

    render(<SubLayerStack layerId="l1" />);

    const output = screen.getByRole('switch', { name: 'Sub-layer output' });
    expect(output.getAttribute('aria-checked')).toBe('false');
    expect(output.hasAttribute('aria-pressed')).toBe(false);
    fireEvent.click(output);
    expect(updateCutEntry).toHaveBeenCalledWith('l1', 'entry-1', { output_enabled: true });

    fireEvent.click(screen.getByRole('button', { name: 'Reset this sub-layer to built-in defaults for its operation' }));
    expect(resetCutEntryToDefaults).toHaveBeenCalledWith('l1', 'entry-1');
  });

  it('uses a pressed wind icon for air assist instead of a switch', () => {
    const layer = makeLayer({ id: 'l1', air_assist: true });
    const updateCutEntry = vi.fn();
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
      selectedLayerId: 'l1',
      updateCutEntry,
    });

    render(<SubLayerStack layerId="l1" />);

    const airAssist = screen.getByRole('button', { name: 'Air Assist' });
    expect(airAssist.getAttribute('aria-pressed')).toBe('true');

    fireEvent.click(airAssist);
    expect(updateCutEntry).toHaveBeenCalledWith('l1', 'entry-1', { air_assist: false });
  });

  it('hosts the shared sub-layer stack and exposes raster mode options when expanded', () => {
    const layer = makeLayer({
      id: 'l1',
      name: 'Image Layer',
      operation: 'image',
      raster_settings: makeRasterSettings({ mode: 'floyd_steinberg', overscan_mm: 0 }),
    });
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
      selectedLayerId: 'l1',
    });

    render(<SubLayerStack layerId="l1" />);

    const rasterBlock = within(screen.getByTestId('raster-settings-entry-1'));
    fireEvent.click(rasterBlock.getByRole('combobox', { name: 'Mode' }));
    const options = within(screen.getByRole('listbox')).getAllByRole('option').map((option) =>
      option.getAttribute('data-value'),
    );
    expect(options).toEqual([
      'grayscale',
      'threshold',
      'floyd_steinberg',
      'ordered_dither',
      'stucki',
      'jarvis',
      'sierra',
      'atkinson',
      'halftone',
      'newsprint',
      'sketch',
    ]);
  });

  it('shows the offset fill density and grouping controls in the shared editor', () => {
    const layer = makeLayer({
      id: 'l1',
      name: 'Offset Fill Layer',
      operation: 'offset_fill',
      raster_settings: makeRasterSettings({ line_interval_mm: 0.1, dpi: 254 }),
      vector_settings: makeVectorSettings({ offset_fill_grouping_mode: 'groups_together' }),
    });
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
      selectedLayerId: 'l1',
    });

    render(<SubLayerStack layerId="l1" />);


    expect(screen.getByTestId('offset-fill-mode-graphic')).toBeDefined();
    expect(screen.getByText('Line Interval (mm)')).toBeDefined();
    expect(screen.getByText('Lines per inch')).toBeDefined();
    expect(screen.getByLabelText('Fill all shapes at once')).toBeDefined();
    expect(screen.getByLabelText('Fill groups together')).toBeDefined();
    expect(screen.getByLabelText('Fill shapes individually')).toBeDefined();
    expect(screen.getByText('Bi-directional fill')).toBeDefined();
    expect(screen.getByText('Cross-Hatch')).toBeDefined();
    expect(screen.getByText('Scan Angle (deg)')).toBeDefined();
  });
});

it('the Layers card discards cut-entry drafts on document replacement with identical IDs and values', () => {
  const makeDocument = () => makeProject({ layers: [makeLayer({ id: 'l1', operation: 'image', raster_settings: makeRasterSettings({ overscan_mm: 0 }) })], objects: [], assets: [] });
  const updateCutEntry = vi.fn();
  useProjectStore.setState({ project: makeDocument(), selectedLayerId: 'l1', updateCutEntry });
  render(<LayerList />);
  const draftInput = () => screen.getByLabelText(/^Overscan/) as HTMLInputElement;
  const initial = draftInput().value;
  fireEvent.change(draftInput(), { target: { value: '7' } });
  expect(updateCutEntry).not.toHaveBeenCalled();
  act(() => {
    useProjectStore.getState().setProject(makeDocument());
    useProjectStore.getState().selectLayer('l1');
  });
  expect(draftInput().value).toBe(initial);
  fireEvent.blur(draftInput());
  expect(updateCutEntry).not.toHaveBeenCalled();
});

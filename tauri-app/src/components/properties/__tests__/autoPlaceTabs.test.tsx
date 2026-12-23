import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { TabPropertiesSection } from '../TabPropertiesSection';
import { useAppStore } from '../../../stores/appStore';
import { useProjectStore } from '../../../stores/projectStore';
import {
  makeAppSettings,
  makeLayer,
  makeProject,
  makeProjectObject,
} from '../../../test-utils/projectFixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockReturnValue(new Promise(() => {})),
}));

const initialProjectState = useProjectStore.getState();
const initialAppState = useAppStore.getState();

afterEach(() => {
  cleanup();
  useProjectStore.setState(initialProjectState, true);
  useAppStore.setState(initialAppState, true);
});

describe('TabPropertiesSection Auto-Place Tabs', () => {
  it('applies FixedCount mode with avoidCorners to selected objects', async () => {
    const autoPlaceTabs = vi.fn().mockResolvedValue(undefined);
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'mm' }) });
    useProjectStore.setState({
      project: makeProject({
        layers: [makeLayer()],
        objects: [makeProjectObject({ id: 'obj-1' })],
      }),
      selectedObjectIds: ['obj-1'],
      autoPlaceTabs,
    });

    render(<TabPropertiesSection />);

    const countInput = screen.getByTestId('auto-tabs-count-input');
    fireEvent.change(countInput, { target: { value: '6' } });
    fireEvent.click(screen.getByTestId('auto-tabs-apply'));

    await waitFor(() => {
      expect(autoPlaceTabs).toHaveBeenCalledWith(
        ['obj-1'],
        { kind: 'fixed_count', count: 6 },
        true,
      );
    });
  });

  it('switches to EvenSpacing mode, converts inches to mm, and toggles avoidCorners', async () => {
    const autoPlaceTabs = vi.fn().mockResolvedValue(undefined);
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches' }) });
    useProjectStore.setState({
      project: makeProject({
        layers: [makeLayer()],
        objects: [makeProjectObject({ id: 'obj-1' }), makeProjectObject({ id: 'obj-2' })],
      }),
      selectedObjectIds: ['obj-1', 'obj-2'],
      autoPlaceTabs,
    });

    render(<TabPropertiesSection />);

    fireEvent.click(screen.getByTestId('auto-tabs-mode-spacing'));
    const spacingInput = screen.getByTestId('auto-tabs-spacing-input');
    fireEvent.change(spacingInput, { target: { value: '2' } });
    fireEvent.blur(spacingInput);

    fireEvent.click(screen.getByRole('checkbox', { name: 'Avoid corners' }));
    fireEvent.click(screen.getByTestId('auto-tabs-apply'));

    await waitFor(() => {
      expect(autoPlaceTabs).toHaveBeenCalledWith(
        ['obj-1', 'obj-2'],
        { kind: 'even_spacing', spacing_mm: expect.closeTo(50.8, 3) },
        false,
      );
    });
  });

  it('counts nested leaves once and clears a single group recursively', async () => {
    const clearObjectTabs = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeProject({
        layers: [makeLayer()],
        objects: [
          makeProjectObject({ id: 'outer', data: { type: 'group', children: ['inner', 'leaf'] } }),
          makeProjectObject({ id: 'inner', data: { type: 'group', children: ['leaf'] } }),
          makeProjectObject({ id: 'leaf', tabs: [{ subpath_index: 0, position: 0.5 }] }),
        ],
      }),
      selectedObjectIds: ['outer'],
      clearObjectTabs,
    });
    render(<TabPropertiesSection />);
    expect(screen.getByText('Tabs: 1')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Clear' }));
    await waitFor(() => expect(clearObjectTabs).toHaveBeenCalledWith(['outer']));
  });

  it('clears tabs across multi-selection via clearObjectTabs and disables Apply when nothing is selected', async () => {
    const clearObjectTabs = vi.fn().mockResolvedValue(undefined);
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'mm' }) });
    useProjectStore.setState({
      project: makeProject({
        layers: [makeLayer()],
        objects: [
          makeProjectObject({ id: 'obj-1', tabs: [{ subpath_index: 0, position: 0.25 }] }),
          makeProjectObject({
            id: 'obj-2',
            tabs: [
              { subpath_index: 0, position: 0.5 },
              { subpath_index: 0, position: 0.75 },
            ],
          }),
        ],
      }),
      selectedObjectIds: ['obj-1', 'obj-2'],
      clearObjectTabs,
    });

    render(<TabPropertiesSection />);
    expect(screen.getByText('Tabs: 3')).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'Clear' }));
    await waitFor(() => {
      expect(clearObjectTabs).toHaveBeenCalledWith(['obj-1', 'obj-2']);
    });

    cleanup();
    useProjectStore.setState({
      project: makeProject({
        layers: [makeLayer()],
        objects: [makeProjectObject({ id: 'obj-1' })],
      }),
      selectedObjectIds: [],
    });
    render(<TabPropertiesSection />);
    expect(screen.getByTestId('auto-tabs-apply')).toBeDisabled();
  });
});

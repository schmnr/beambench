/**
 * Design mode parity, dock chrome (parity sections 0 to 6, 8 and 13.8): the
 * right column, its profile chip, zone cards, tabs, splitters, empty-zone
 * pickers, floating panels, dock resizers and recovery strips, the bottom dock
 * and the panel tab menu. Queries use role, accessible name or test id; where a
 * control has no name today the best stable handle is used with a comment
 * naming the task that gives it one.
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, screen, within } from '@testing-library/react';
import { useUiStore } from '../../../../stores/uiStore';
import { bslProfile, button, lineLayer, renderDesign, resetDesignStores, wideBottomDock } from './fixtures';
import { useMachineStore } from '../../../../stores/machineStore';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null), convertFileSrc: (p: string) => p }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ onDragDropEvent: vi.fn(async () => () => {}) }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ onDragDropEvent: vi.fn(async () => () => {}), listen: vi.fn(async () => () => {}) }) }));
vi.mock('../../../canvas/Canvas', () => ({ Canvas: () => <div data-testid="canvas-stub" /> }));
vi.mock('../../../../services/appService', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../../../../services/appService')>();
  return { appService: { ...actual.appService, persistLayout: vi.fn() } };
});
vi.mock('../../../dialogs/DeviceSettingsDialog', () => ({
  DeviceSettingsDialog: () => <div data-testid="devices-dialog" />,
}));

afterEach(() => resetDesignStores());

const optionTexts = (select: HTMLElement) => within(select).getAllByRole('option').map((o) => o.textContent);

describe('Design parity: right column (section 1)', () => {
  it('1 machine profile chip shows the profile name, opens Devices, and is absent in Run', async () => {
    await renderDesign(lineLayer);
    const chip = screen.getByTestId('machine-profile-chip');
    expect(chip).toHaveTextContent('Diode');
    // Task 2 converts this title to a Tooltip; the accessible name is the visible text today.
    expect(chip).toHaveAttribute('title', 'Manage Machine Profiles...');
    fireEvent.click(chip);
    expect(screen.getByTestId('devices-dialog')).toBeInTheDocument();
    await act(async () => {
      useUiStore.getState().setWorkspaceMode('run');
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(screen.queryByTestId('machine-profile-chip')).toBeNull();
  });

  it('1 the chip reads "No Machine" without a profile', async () => {
    await renderDesign(() => { lineLayer(); useMachineStore.setState({ profiles: [], activeProfileId: null }); });
    expect(screen.getByTestId('machine-profile-chip')).toHaveTextContent('No Machine');
  });

  it('0/1 column wrapper, zone body and the three Design tabs in one strip', async () => {
    await renderDesign(lineLayer);
    expect(screen.getByTestId('panel-column-right')).toBeInTheDocument();
    const zone = screen.getByTestId('panel-zone-top-right');
    const strip = within(zone).getByTestId('tab-bar');
    expect(within(strip).getAllByRole('tab').map((t) => t.textContent)).toEqual(['Layers', 'Properties', 'Outliner']);
    expect(within(strip).getByRole('tab', { name: 'Layers' })).toHaveAttribute('aria-selected', 'true');
  });

  it('1/3 top and bottom reveal handles while fewer than three zones show; separators named "Panels"', async () => {
    await renderDesign(lineLayer);
    for (const id of ['panel-column-right-top-reveal-handle', 'panel-column-right-bottom-reveal-handle']) {
      const handle = screen.getByTestId(id);
      expect(handle).toHaveAttribute('role', 'separator');
      expect(handle).toHaveAttribute('aria-orientation', 'horizontal');
      expect(handle).toHaveAccessibleName('Panels');
    }
  });

  it('1/3/8 a zone splitter between two zones, and the empty-zone picker in the empty one', async () => {
    await renderDesign(() => {
      lineLayer();
      useUiStore.setState((s) => ({
        panelLayout: { ...s.panelLayout, columnRatios: { ...s.panelLayout.columnRatios, right: [0.5, 0.5, 0] } },
      }));
    });
    expect(screen.getByTestId('panel-column-right-splitter-0')).toHaveAttribute('role', 'separator');
    expect(screen.getByTestId('empty-panel-zone-middle-right')).toBeInTheDocument();
    const picker = screen.getByTestId('empty-zone-panel-picker-middle-right');
    // Task 2 converts this native select to the shared Select.
    expect(picker).toHaveAccessibleName('Panels');
    const options = optionTexts(picker);
    expect(options[0]).toBe('+ Panels');
    for (const title of ['Layers', 'Properties', 'Outliner', 'Material Library', 'Art Library', 'Project Notes']) {
      expect(options, title).toContain(title);
    }
    fireEvent.change(picker, { target: { value: 'notes' } });
    expect(screen.getByTestId('panel-zone-middle-right')).toBeInTheDocument();
  });

  it('1 the picker follows the machine: galvo panels list differs from a gantry', async () => {
    await renderDesign(() => {
      lineLayer();
      useMachineStore.setState({ profiles: [bslProfile()], activeProfileId: 'g3' });
      useUiStore.setState((s) => ({
        panelLayout: { ...s.panelLayout, columnRatios: { ...s.panelLayout.columnRatios, right: [0.5, 0.5, 0] } },
      }));
    });
    const options = optionTexts(screen.getByTestId('empty-zone-panel-picker-middle-right'));
    expect(options).not.toContain('Console');
    expect(options).toContain('Layers');
  });
});

describe('Design parity: tab strip and panel tab menu (sections 5, 13.8)', () => {
  it('5 tabs are role=tab inside the tab-bar and clicking one activates it', async () => {
    await renderDesign(lineLayer);
    fireEvent.click(screen.getByRole('tab', { name: 'Outliner' }));
    expect(screen.getByRole('tab', { name: 'Outliner' })).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByRole('tree', { name: 'Outliner' })).toBeInTheDocument();
  });

  it('13.8 right-clicking a tab opens Float, Close, and the Panels submenu with Side Panels and every panel', async () => {
    await renderDesign(lineLayer);
    fireEvent.contextMenu(screen.getByRole('tab', { name: 'Properties' }));
    const menu = screen.getByTestId('context-menu');
    expect(within(menu).getByTestId('context-menu-item-panel-tab-float')).toHaveTextContent('Float');
    expect(within(menu).getByTestId('context-menu-item-panel-tab-close')).toHaveTextContent('Close');
    const panels = within(menu).getByTestId('context-menu-item-panel-tab-panels-submenu');
    expect(panels).toHaveTextContent('Panels');
    fireEvent.mouseEnter(panels.parentElement as HTMLElement);
    await act(async () => { await new Promise((r) => setTimeout(r, 150)); });
    const submenu = screen.getByTestId('context-submenu');
    expect(within(submenu).getByTestId('context-menu-item-panel-tab-side-panels')).toHaveTextContent('Side Panels');
    for (const id of ['cuts_layers', 'properties', 'outliner', 'material', 'art_library', 'notes']) {
      expect(within(submenu).getByTestId(`context-menu-item-panel-tab-add-${id}`), id).toBeInTheDocument();
    }
  });
});

describe('Design parity: floating panels (section 2)', () => {
  async function renderFloatingOutliner() {
    await renderDesign(lineLayer);
    act(() => useUiStore.getState().floatPanel('outliner', 100, 100, 384, 300));
    return screen.getByTestId('floating-panel-outliner');
  }

  it('2 a floating panel with its title bar, Dock and Close, and a resize corner', async () => {
    const panel = await renderFloatingOutliner();
    expect(within(panel).getByText('Outliner')).toBeInTheDocument();
    expect(within(panel).getByRole('button', { name: 'Dock' })).toBeInTheDocument();
    // Task 2 gives Close an accessible name; today it is only the title.
    expect(within(panel).getByTitle('Close panel')).toBeInTheDocument();
    expect(within(panel).getByTitle('Dock panel')).toBeInTheDocument();
    // Task 2 keeps these hooks or adds test ids before restyling.
    expect(panel.querySelector('.cursor-move')).not.toBeNull();
    expect(panel.querySelector('.cursor-nwse-resize')).not.toBeNull();
  });

  it('2 right-clicking the title bar opens the floating tab menu with Dock and Close', async () => {
    const panel = await renderFloatingOutliner();
    fireEvent.contextMenu(panel.querySelector('.cursor-move') as HTMLElement);
    const menu = screen.getByTestId('context-menu');
    expect(within(menu).getByTestId('context-menu-item-panel-tab-dock')).toHaveTextContent('Dock');
    expect(within(menu).getByTestId('context-menu-item-panel-tab-close')).toBeInTheDocument();
    expect(within(menu).queryByTestId('context-menu-item-panel-tab-float')).toBeNull();
  });

  it('2 Dock returns the panel to a zone and Close hides it', async () => {
    const panel = await renderFloatingOutliner();
    fireEvent.click(within(panel).getByRole('button', { name: 'Dock' }));
    expect(screen.queryByTestId('floating-panel-outliner')).toBeNull();
    act(() => useUiStore.getState().floatPanel('outliner', 100, 100, 384, 300));
    fireEvent.click(within(screen.getByTestId('floating-panel-outliner')).getByTitle('Close panel'));
    expect(screen.queryByTestId('floating-panel-outliner')).toBeNull();
  });

  it.todo('Task 2: floating panel Close is a named button "Close panel" and Dock is named "Dock panel"');
});

describe('Design parity: resizers and recovery strips (sections 3, 4)', () => {
  it('3 the right dock resizer sits between canvas and dock', async () => {
    await renderDesign(lineLayer);
    // Task 2 gives the dock resizers role="separator" and a name; today they are found by cursor class.
    expect(document.querySelectorAll('.cursor-col-resize')).toHaveLength(1);
  });

  it.todo('Task 2: the left, right and bottom dock resizers are role="separator" with aria-orientation and a name');

  it('4 the empty left dock shows "Open left dock"; opening it shows the empty-zone picker', async () => {
    await renderDesign(lineLayer);
    const open = screen.getByTestId('open-left-dock');
    expect(open).toHaveAccessibleName('Open left dock');
    fireEvent.click(open);
    expect(screen.getByTestId('panel-column-left')).toBeInTheDocument();
    expect(screen.getByTestId('empty-zone-panel-picker-top-left')).toHaveAccessibleName('Panels');
    expect(document.querySelectorAll('.cursor-col-resize')).toHaveLength(2);
  });

  it('4 hiding the side panels shows "Open right dock"', async () => {
    await renderDesign(() => {
      lineLayer();
      useUiStore.setState((s) => ({ panelLayout: { ...s.panelLayout, rightPanelWidth: 0 } }));
    });
    expect(screen.getByTestId('open-right-dock')).toHaveAccessibleName('Open right dock');
  });

  it('4/6 "Open bottom dock" opens an empty bottom zone with its picker and resizer', async () => {
    await renderDesign(lineLayer);
    fireEvent.click(button('Open bottom dock'));
    expect(screen.getByTestId('bottom-dock')).toBeInTheDocument();
    expect(screen.getByTestId('empty-bottom-panel-zone')).toBeInTheDocument();
    const picker = screen.getByTestId('empty-bottom-panel-picker');
    expect(picker).toHaveAccessibleName('Panels');
    expect(optionTexts(picker)).toContain('Layers');
    expect(document.querySelectorAll('.cursor-row-resize:not([role="separator"])')).toHaveLength(1);
  });

  it('4 the rail card holds the tool rail and the modifiers rail', async () => {
    await renderDesign(lineLayer);
    const select = button('Select');
    const offset = button('Offset');
    // Task 2 restyles the card; it has no test id, so it is found as the rails' common parent.
    expect(select.closest('.overflow-hidden')).toBe(offset.closest('.overflow-hidden'));
  });

  it.todo('Task 2: the dock recovery strips read "Open left dock", "Open right dock", "Open bottom dock" from locale keys');
});

describe('Design parity: bottom dock (section 6, wide layout)', () => {
  it('6 a Design panel docked at the bottom renders in the bottom zone with its tab strip', async () => {
    await renderDesign(wideBottomDock);
    const dock = screen.getByTestId('bottom-dock');
    expect(within(dock).getByRole('tab', { name: 'Layers' })).toBeInTheDocument();
    expect(within(dock).getByTestId('layer-block')).toHaveClass('bb-wide-layer-card');
  });

  it('6 right-clicking the bottom tab opens the docked tab menu', async () => {
    await renderDesign(wideBottomDock);
    fireEvent.contextMenu(within(screen.getByTestId('bottom-dock')).getByRole('tab', { name: 'Layers' }));
    expect(screen.getByTestId('context-menu-item-panel-tab-float')).toBeInTheDocument();
  });
});

import { describe, it, expect, vi, afterEach } from 'vitest';
import { render, screen, cleanup, fireEvent, act, within } from '@testing-library/react';
import { RightPanel } from '../RightPanel';
import { PanelColumn } from '../PanelColumn';
import { useUiStore } from '../../../stores/uiStore';
import { useProjectStore } from '../../../stores/projectStore';
import { appService } from '../../../services/appService';
import { createDefaultLayout } from '../../../panels';
import { INSPECTOR_CARD_CLASS } from '../../shared/panelAppearance';
import { PanelDndProvider } from '../../../panels/DndContext';
import { makeMachineProfile, makeProject, makeProjectObject } from '../../../test-utils/projectFixtures';
import { useMachineStore } from '../../../stores/machineStore';
import { chooseOption, optionLabels, chooseOptionByValue } from '../../../test-utils/selectHelpers';
import { STATE_TONE_DOT_CLASS } from '../../machine/stateColors';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn().mockReturnValue(new Promise(() => {})),
}));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('../../../services/appService', () => ({
  appService: { persistLayout: vi.fn() },
}));

const initialUiState = useUiStore.getState();
const initialProjectState = useProjectStore.getState();
const initialMachineState = useMachineStore.getState();

const useGalvo = () => useMachineStore.setState({
  activeProfileId: 'bsl',
  profiles: [makeMachineProfile({ id: 'bsl', galvo: { field_width_mm: 110, field_height_mm: 110 } as never })],
});

function renderWithDnd(ui: React.ReactElement) {
  return render(<PanelDndProvider>{ui}</PanelDndProvider>);
}

afterEach(() => {
  cleanup();
  useUiStore.setState(initialUiState, true);
  useProjectStore.setState(initialProjectState, true);
  useMachineStore.setState(initialMachineState, true);
  vi.clearAllMocks();
});

describe('RightPanel', () => {
  it('uses only the two Design-default tabs in one card', () => {
    renderWithDnd(<RightPanel />);
    expect(screen.getByText('Layers')).toBeDefined();
    expect(screen.getByText('Properties')).toBeDefined();
    expect(screen.queryByText('Move')).toBeNull();
    expect(screen.queryByText('Console')).toBeNull();
    expect(screen.queryByText('Macros')).toBeNull();
    expect(screen.queryByText('Laser Control')).toBeNull();
    expect(screen.queryByText('Material Library')).toBeNull();
    expect(screen.getAllByTestId('tab-bar')).toHaveLength(1);
  });

  it('collapses the second Design dock behind top and bottom reveal handles', () => {
    renderWithDnd(<RightPanel />);
    expect(screen.getByTestId('panel-column-right-top-reveal-handle')).toBeDefined();
    expect(screen.getByTestId('panel-column-right-bottom-reveal-handle')).toBeDefined();
    expect(screen.queryByTestId('right-panel-splitter')).toBeNull();
  });

  it('pulling the bottom handle opens an empty secondary dock', () => {
    const rectSpy = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
      x: 0,
      y: 0,
      top: 0,
      right: 440,
      bottom: 1000,
      left: 0,
      width: 440,
      height: 1000,
      toJSON: () => ({}),
    });
    renderWithDnd(<RightPanel />);

    fireEvent.mouseDown(screen.getByTestId('panel-column-right-bottom-reveal-handle'));
    fireEvent.mouseMove(document, { clientY: 620 });
    fireEvent.mouseUp(document);

    expect(useUiStore.getState().panelLayout.upperSplitRatio).toBeCloseTo(0.62);
    expect(screen.getByTestId('empty-zone-panel-picker-middle-right')).toBeDefined();
    rectSpy.mockRestore();
  });

  it('supports a third bottom dock but no fourth dock', () => {
    useUiStore.getState().revealColumnEdge('right', 'bottom');
    useUiStore.getState().revealColumnEdge('right', 'bottom');
    renderWithDnd(<RightPanel />);

    expect(screen.getByTestId('empty-zone-panel-picker-middle-right')).toBeDefined();
    expect(screen.getByTestId('empty-zone-panel-picker-bottom-right')).toBeDefined();
    expect(screen.queryByTestId('panel-column-right-top-reveal-handle')).toBeNull();
    expect(screen.queryByTestId('panel-column-right-bottom-reveal-handle')).toBeNull();
  });

  it('collapses one section when a three-way divider is dragged to an edge', () => {
    const rectSpy = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
      x: 0,
      y: 0,
      top: 0,
      right: 440,
      bottom: 1000,
      left: 0,
      width: 440,
      height: 1000,
      toJSON: () => ({}),
    });
    useUiStore.getState().revealColumnEdge('right', 'bottom');
    useUiStore.getState().revealColumnEdge('right', 'bottom');
    renderWithDnd(<RightPanel />);

    fireEvent.mouseDown(screen.getByTestId('panel-column-right-splitter-0'));
    fireEvent.mouseMove(document, { clientY: 0 });
    fireEvent.mouseUp(document);

    expect(useUiStore.getState().panelLayout.columnRatios.right[0]).toBe(0);
    expect(useUiStore.getState().panelLayout.columnRatios.right.filter((ratio) => ratio > 0)).toHaveLength(2);
    rectSpy.mockRestore();
  });

  it('hides the machine profile chip in Run mode and rounds the first card fully', () => {
    useUiStore.setState({ workspaceMode: 'run' });
    renderWithDnd(<PanelColumn side="right" showMachineProfile />);
    expect(screen.queryByTestId('machine-profile-chip')).toBeNull();
    const card = screen.getByTestId('panel-zone-top-right').parentElement as HTMLElement;
    expect(card.className).not.toContain('rounded-tr');
    expect(card.className).toContain('rounded-bb-panel');
    expect(card.className).not.toMatch(/\bborder\b|shadow-lg/);
  });

  it('keeps the machine profile chip in Design mode and opens the Devices dialog', () => {
    useUiStore.setState({ workspaceMode: 'design' });
    renderWithDnd(<PanelColumn side="right" showMachineProfile />);
    const chip = screen.getByTestId('machine-profile-chip');
    expect(chip).toBeDefined();
    // The chip is a quiet chip above the first card now, so the card is rounded on every corner.
    const card = screen.getByTestId('panel-zone-top-right').parentElement as HTMLElement;
    expect(card.className).toContain('rounded-bb-panel');
    expect(card.className).not.toContain('rounded-tr');
    fireEvent.click(chip);
    expect(screen.getByRole('dialog')).toBeDefined();
  });

  it('draws the profile chip as a quiet chip with the machine state dot', () => {
    useUiStore.setState({ workspaceMode: 'design' });
    useMachineStore.setState({
      profiles: [makeMachineProfile({ id: 'p1', name: 'Diode' })],
      activeProfileId: 'p1',
      sessionState: 'ready',
    });
    renderWithDnd(<PanelColumn side="right" showMachineProfile />);
    const chip = screen.getByTestId('machine-profile-chip');
    expect(chip.textContent).toContain('Diode');
    expect(chip.getAttribute('aria-label')).toBe('Diode. Manage Machine Profiles...');
    expect(chip.getAttribute('title')).toBeNull();
    expect(chip.className).not.toMatch(/\bbg-bb-accent\b/);
    expect(chip.className).toContain('bg-bb-surface-2');
    const dot = screen.getByTestId('machine-profile-chip-state');
    for (const cls of STATE_TONE_DOT_CLASS.ready.split(' ')) expect(dot.className).toContain(cls);
    act(() => useMachineStore.setState({ sessionState: 'alarm' }));
    expect(screen.getByTestId('machine-profile-chip-state').className).toContain(STATE_TONE_DOT_CLASS.alarm);
  });

  it('gives each docked tab its panel icon and keeps the tab name', () => {
    renderWithDnd(<RightPanel />);
    for (const name of ['Layers', 'Properties', 'Outliner']) {
      const tab = screen.getByRole('tab', { name });
      expect(tab.querySelector('svg'), name).not.toBeNull();
      expect(tab.textContent).toBe(name);
    }
  });

  it('gives the Run tabs their panel icons too', () => {
    useUiStore.setState({ workspaceMode: 'run' });
    renderWithDnd(<RightPanel />);
    for (const name of ['Camera', 'Macros', 'Console']) {
      const tab = screen.getByRole('tab', { name });
      expect(tab.querySelector('svg'), name).not.toBeNull();
    }
  });

  it('names a single Run panel with a plain title heading instead of a boxed tab', () => {
    useUiStore.setState({ workspaceMode: 'run' });
    renderWithDnd(<PanelColumn side="left" />);
    const zone = screen.getByTestId('panel-zone-top-left');
    expect(zone.querySelector('[data-testid="tab-bar"]')).toBeNull();
    expect(screen.queryByRole('tab', { name: 'Move' })).toBeNull();
    const heading = screen.getByRole('heading', { name: 'Move' });
    expect(heading.className.split(/\s+/)).toEqual(expect.arrayContaining(['text-title', 'text-bb-text']));
    expect(heading.className).not.toMatch(/shadow-|bg-bb-surface/);
    expect(heading.textContent).toBe('Move');
  });

  it('keeps the panel menu on a single Run panel heading, Float included', () => {
    useUiStore.setState({ workspaceMode: 'run' });
    renderWithDnd(<PanelColumn side="left" />);
    fireEvent.contextMenu(screen.getByRole('heading', { name: 'Move' }), { clientX: 20, clientY: 20 });
    fireEvent.click(screen.getByRole('menuitem', { name: /Float/ }));
    expect(useUiStore.getState().panelLayout.runFloatingPanels.map((p) => p.panelId)).toContain('move');
  });

  it('keeps the single Run panel heading reachable by keyboard with the same panel menu as the tab', () => {
    useUiStore.setState({ workspaceMode: 'run' });
    const menuNames = () => screen.getAllByRole('menuitem').map((item) => item.textContent);

    // The lone tab's menu, from a zone where Move is one of two tabs.
    act(() => useUiStore.getState().addPanelInstance('console', 'top-left'));
    const first = renderWithDnd(<PanelColumn side="left" />);
    fireEvent.contextMenu(screen.getByRole('tab', { name: 'Move' }), { clientX: 20, clientY: 20 });
    const tabMenu = menuNames();
    expect(tabMenu.length).toBeGreaterThan(0);
    first.unmount();
    useUiStore.setState(initialUiState, true);
    useUiStore.setState({ workspaceMode: 'run' });

    renderWithDnd(<PanelColumn side="left" />);
    const heading = screen.getByRole('heading', { name: 'Move' });
    const control = within(heading).getByRole('button', { name: 'Move' });
    expect((control as HTMLButtonElement).disabled).toBe(false);
    expect(control.getAttribute('tabindex')).not.toBe('-1');
    act(() => control.focus());
    expect(document.activeElement).toBe(control);
    // Plain title text: no box, no per-control focus ring.
    expect(control.className).not.toMatch(/\bbg-|shadow-|border|focus:ring/);

    fireEvent.contextMenu(control);
    expect(menuNames()).toEqual(tabMenu);
    fireEvent.keyDown(document, { key: 'Escape' });
  });

  it('opens the panel menu from the single Run panel heading with the menu key and Shift+F10', () => {
    useUiStore.setState({ workspaceMode: 'run' });
    renderWithDnd(<PanelColumn side="left" />);
    const control = within(screen.getByRole('heading', { name: 'Move' })).getByRole('button', { name: 'Move' });
    fireEvent.keyDown(control, { key: 'ContextMenu' });
    expect(screen.getByRole('menuitem', { name: /Float/ })).toBeDefined();
    cleanup();
    renderWithDnd(<PanelColumn side="left" />);
    const again = within(screen.getByRole('heading', { name: 'Move' })).getByRole('button', { name: 'Move' });
    fireEvent.keyDown(again, { key: 'F10', shiftKey: true });
    expect(screen.getByRole('menuitem', { name: /Float/ })).toBeDefined();
  });

  it('does nothing new when the single Run panel heading is clicked', () => {
    useUiStore.setState({ workspaceMode: 'run' });
    renderWithDnd(<PanelColumn side="left" />);
    const before = useUiStore.getState().panelLayout;
    fireEvent.click(within(screen.getByRole('heading', { name: 'Move' })).getByRole('button', { name: 'Move' }));
    expect(useUiStore.getState().panelLayout).toBe(before);
    expect(screen.queryByRole('menuitem')).toBeNull();
    expect(appService.persistLayout).not.toHaveBeenCalled();
  });

  it('starts a panel drag from a single Run panel heading with the left button only', () => {
    useUiStore.setState({ workspaceMode: 'run' });
    renderWithDnd(<PanelColumn side="left" />);
    const heading = within(screen.getByRole('heading', { name: 'Move' })).getByRole('button', { name: 'Move' });
    fireEvent.mouseDown(heading, { button: 2, clientX: 10, clientY: 10 });
    fireEvent.mouseMove(document, { clientX: 2000, clientY: 2000 });
    fireEvent.mouseUp(document, { clientX: 2000, clientY: 2000 });
    expect(useUiStore.getState().panelLayout.runFloatingPanels).toHaveLength(0);
    fireEvent.mouseDown(heading, { button: 0, clientX: 10, clientY: 10 });
    fireEvent.mouseMove(document, { clientX: 2000, clientY: 2000 });
    fireEvent.mouseUp(document, { clientX: 2000, clientY: 2000 });
    expect(useUiStore.getState().panelLayout.runFloatingPanels.map((p) => p.panelId)).toContain('move');
  });

  it('goes back to tabs once a second panel joins a Run zone', () => {
    useUiStore.setState({ workspaceMode: 'run' });
    act(() => useUiStore.getState().addPanelInstance('console', 'top-left'));
    renderWithDnd(<PanelColumn side="left" />);
    expect(screen.queryByRole('heading', { name: 'Move' })).toBeNull();
    expect(screen.getByRole('tab', { name: 'Move' })).toBeDefined();
  });

  it('keeps the tabs of a shared Run zone that shows one panel only because the others are unused', () => {
    useGalvo();
    useUiStore.setState({ workspaceMode: 'run' });
    renderWithDnd(<RightPanel />);
    expect(screen.getByRole('tab', { name: 'Camera' })).toBeDefined();
    expect(screen.queryByRole('heading', { name: 'Camera' })).toBeNull();
    expect(screen.getByRole('heading', { name: 'Laser Control' })).toBeDefined();
  });

  it('keeps a single Design panel as a boxed tab', () => {
    useUiStore.setState({ workspaceMode: 'design' });
    act(() => {
      useUiStore.getState().togglePanelVisibility('properties');
      useUiStore.getState().togglePanelVisibility('outliner');
    });
    renderWithDnd(<RightPanel />);
    expect(useUiStore.getState().panelLayout.zones['top-right'].panelIds.filter(
      (id) => !useUiStore.getState().panelLayout.hiddenPanelIds.includes(id),
    )).toEqual(['cuts_layers']);
    expect(screen.getByRole('tab', { name: 'Layers' })).toBeDefined();
    expect(screen.queryByRole('heading', { name: 'Layers' })).toBeNull();
  });

  it('can split the Run Move column and add a panel below it', () => {
    useUiStore.setState({ workspaceMode: 'run' });
    useUiStore.getState().revealColumnEdge('left', 'bottom');
    renderWithDnd(<PanelColumn side="left" />);

    expect(screen.getByRole('heading', { name: 'Move' })).toBeDefined();
    expect(screen.getByTestId('empty-zone-panel-picker-middle-left')).toBeDefined();
    act(() => {
      useUiStore.getState().movePanelBetweenZones('camera', 'middle-right', 'middle-left');
    });
    expect(useUiStore.getState().panelLayout.runZones['middle-left'].panelIds).toContain('camera');
  });

  it('adds a selected panel to the revealed dock', async () => {
    useUiStore.getState().setUpperSplitRatio(0.62);
    renderWithDnd(<RightPanel />);

    expect(screen.getByTestId('empty-zone-panel-picker-middle-right')).toBeDefined();
    await chooseOption('Panels', 'Console');

    const layout = useUiStore.getState().panelLayout;
    expect(layout.zones['middle-right'].panelIds).toContain('console');
    expect(layout.hiddenPanelIds).not.toContain('console');
  });

  it('uses the machine-oriented panel defaults in Run', () => {
    useUiStore.setState({ workspaceMode: 'run' });
    renderWithDnd(<RightPanel />);

    expect(screen.getByText('Laser Control')).toBeDefined();
    expect(screen.queryByText('Material Library')).toBeNull();
    expect(screen.getByText('Camera')).toBeDefined();
    expect(screen.getByText('Macros')).toBeDefined();
    expect(screen.getByText('Console')).toBeDefined();
    expect(screen.queryByText('Layers')).toBeNull();
    // Laser Control alone in its zone has a plain heading; the shared bottom zone keeps its tabs.
    expect(screen.getAllByTestId('tab-bar')).toHaveLength(1);
    expect(screen.getByRole('heading', { name: 'Laser Control' })).toBeDefined();
    expect(screen.getAllByTestId('run-inspector-card')).toHaveLength(2);
    for (const card of screen.getAllByTestId('run-inspector-card')) {
      expect(card.className).toBe(INSPECTOR_CARD_CLASS);
    }
  });

  it('leaves Macros and Console out of the Run tabs for a galvo', () => {
    useGalvo();
    useUiStore.setState({ workspaceMode: 'run' });
    renderWithDnd(<RightPanel />);

    expect(screen.getByText('Laser Control')).toBeDefined();
    expect(screen.getByRole('tab', { name: 'Camera' })).toBeDefined();
    expect(screen.queryByRole('tab', { name: 'Macros' })).toBeNull();
    expect(screen.queryByRole('tab', { name: 'Console' })).toBeNull();
    // The saved layout keeps them for when a gantry machine is chosen again.
    expect(useUiStore.getState().panelLayout.runZones['middle-right'].panelIds).toEqual(['camera', 'macros', 'console']);
  });

  it('does not offer Move, Console or Macros in an empty dock for a galvo', async () => {
    useGalvo();
    useUiStore.getState().setUpperSplitRatio(0.62);
    renderWithDnd(<RightPanel />);

    expect(screen.getByTestId('empty-zone-panel-picker-middle-right')).toBeDefined();
    const options = optionLabels('Panels');
    expect(options).toContain('Camera');
    expect(options).not.toContain('Move');
    expect(options).not.toContain('Console');
    expect(options).not.toContain('Macros');
    // Values are panel ids, as the native options were.
    await chooseOptionByValue('Panels', 'camera');
    expect(useUiStore.getState().panelLayout.zones['middle-right'].panelIds).toContain('camera');
  });

  it('keeps Design and Run active tabs independent', () => {
    const layout = useUiStore.getState().panelLayout;
    expect(layout.zones['top-right'].activeTab).toBe('cuts_layers');
    useUiStore.setState({ workspaceMode: 'run' });
    renderWithDnd(<RightPanel />);
    fireEvent.click(screen.getByText('Console'));
    const updated = useUiStore.getState().panelLayout;
    expect(updated.runZones['middle-right'].activeTab).toBe('console');
    expect(updated.zones['top-right'].activeTab).toBe('cuts_layers');
  });

  it('uses visible scroll containers for tall docked content', () => {
    useUiStore.setState({ workspaceMode: 'run' });
    const { container } = renderWithDnd(<RightPanel />);
    const scrollPanes = Array.from(container.querySelectorAll('.overflow-y-auto'));

    expect(scrollPanes.length).toBeGreaterThanOrEqual(2);
    for (const pane of scrollPanes) {
      expect(pane.className).not.toContain('scrollbar-none');
    }
  });

  it('switches upper tab on click', () => {
    renderWithDnd(<RightPanel />);
    fireEvent.click(screen.getByText('Properties'));
    expect(useUiStore.getState().panelLayout.zones['top-right'].activeTab).toBe('properties');
  });

  it('updates docked Properties content when an object becomes selected', () => {
    const project = makeProject({ objects: [makeProjectObject({ id: 'obj-1' })] });
    useProjectStore.setState({ project, selectedObjectIds: [] });
    useUiStore.getState().setZoneActiveTab('top-right', 'properties');
    renderWithDnd(<RightPanel />);
    expect(screen.getByText('Select an object to edit its properties')).toBeDefined();

    act(() => useProjectStore.getState().selectObjects(['obj-1']));

    expect(screen.getByTestId('transform-section')).toBeDefined();
    expect(screen.queryByText('Select an object to edit its properties')).toBeNull();
  });

  it('marks only the active upper tab as selected', () => {
    renderWithDnd(<RightPanel />);
    expect(screen.getByRole('tab', { name: 'Layers' }).getAttribute('aria-selected')).toBe('true');
    expect(screen.getByRole('tab', { name: 'Properties' }).getAttribute('aria-selected')).toBe('false');
  });

  it('hides a panel when toggled hidden', () => {
    useUiStore.getState().togglePanelVisibility('properties');
    renderWithDnd(<RightPanel />);
    expect(screen.queryByText('Properties')).toBeNull();
  });

  it('shows a panel when toggled visible again', () => {
    useUiStore.getState().togglePanelVisibility('properties');
    useUiStore.getState().togglePanelVisibility('properties');
    renderWithDnd(<RightPanel />);
    expect(screen.getByText('Properties')).toBeDefined();
  });

  it('persists layout when switching tabs', () => {
    renderWithDnd(<RightPanel />);
    fireEvent.click(screen.getByText('Properties'));
    expect(appService.persistLayout).toHaveBeenCalledWith(
      expect.objectContaining({
        zones: expect.objectContaining({
          'top-right': expect.objectContaining({ activeTab: 'properties' }),
        }),
      })
    );
  });

  it('resetLayout restores default state', () => {
    useUiStore.getState().togglePanelVisibility('properties');
    useUiStore.getState().setUpperSplitRatio(0.3);
    useUiStore.getState().resetLayout();
    const layout = useUiStore.getState().panelLayout;
    const def = createDefaultLayout();
    expect(layout.hiddenPanelIds).toEqual(def.hiddenPanelIds);
    expect(layout.upperSplitRatio).toBe(def.upperSplitRatio);
    expect(layout.zones['top-right'].panelIds).toEqual(def.zones['top-right'].panelIds);
  });

  it('togglePanelVisibility switches active tab when hiding current tab', () => {
    useUiStore.getState().setZoneActiveTab('top-right', 'properties');
    useUiStore.getState().togglePanelVisibility('properties');
    const layout = useUiStore.getState().panelLayout;
    expect(layout.zones['top-right'].activeTab).not.toBe('properties');
    expect(layout.hiddenPanelIds).toContain('properties');
  });
});

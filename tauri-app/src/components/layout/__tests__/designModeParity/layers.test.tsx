/**
 * Design mode parity, Layers panel and layer settings (parity Part 10): the
 * layer card, colour picker, sub-layer stack, every mode block, galvo fields,
 * 3D Sliced, fill angles, the Cut Settings dialog and the layer tab strip.
 * Layer menus are in canvas.test.tsx; the image object panel (10.19) is in
 * properties.test.tsx because it renders in Properties.
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, screen, within } from '@testing-library/react';
import { chooseOption, optionLabels, selectedOptionLabel, selectedOptionValue } from '../../../../test-utils/selectHelpers';
import { SubLayerStack } from '../../../properties/SubLayerStack';
import { useMachineStore } from '../../../../stores/machineStore';
import { useProjectStore } from '../../../../stores/projectStore';
import { useUiStore } from '../../../../stores/uiStore';
import { projectService } from '../../../../services/projectService';
import { makeMachineProfile, makeProject, makeRasterSettings, makeVectorSettings } from '../../../../test-utils/projectFixtures';
import type { MachineProfile } from '../../../../types/machine';
import {
  bslProfile,
  depthMapLayer,
  emptyProject,
  fillLayer,
  galvoBsl,
  galvoJcz,
  grblProfile,
  imageLayer,
  lineLayer,
  lineLayerData,
  multiSubLayer,
  noProject,
  offsetFillLayer,
  rect,
  renderDesign,
  renderSurface,
  resetDesignStores,
  rotary,
  toolLayer,
  wideBottomDock,
  type Fixture,
} from './fixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null), convertFileSrc: (p: string) => p }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ onDragDropEvent: vi.fn(async () => () => {}) }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ onDragDropEvent: vi.fn(async () => () => {}), listen: vi.fn(async () => () => {}) }) }));
vi.mock('../../../canvas/Canvas', () => ({ Canvas: () => <div data-testid="canvas-stub" /> }));

afterEach(() => resetDesignStores());

const card = () => screen.getByTestId('layer-block');
const inCard = () => within(card());
/** The options of a themed Select trigger (text, value, disabled), read by opening and closing it. */
function optionsOf(trigger: HTMLElement) {
  fireEvent.click(trigger);
  const found = within(screen.getByRole('listbox')).getAllByRole('option').map((o) => ({
    text: o.textContent,
    value: o.getAttribute('data-value'),
    disabled: o.getAttribute('aria-disabled') === 'true',
  }));
  fireEvent.keyDown(trigger, { key: 'Escape' });
  return found;
}
const optionTexts = (trigger: HTMLElement) => optionsOf(trigger).map((o) => o.text);
/** The raster block of the first entry, and its raster Mode select. */
const rasterBlock = () => inCard().getByTestId('raster-settings-entry-1');
const rasterModeSelect = () => within(rasterBlock()).getByRole('combobox', { name: 'Mode' });
/** The operation Mode select (the shared Select, named "Mode" since Task 6). */
const operationSelect = (scope: HTMLElement = card()) =>
  within(within(scope).getAllByTestId('sub-layer-mode-control')[0]).getByRole('combobox', { name: 'Mode' });

/** A line layer whose single entry has `entry` overrides on the given profile. */
function layerWith(profile: MachineProfile | null, entry: Record<string, unknown>, layer: Parameters<typeof lineLayerData>[0] = {}): Fixture {
  return () => {
    useMachineStore.setState(profile ? { profiles: [profile], activeProfileId: profile.id } : { profiles: [], activeProfileId: null });
    const data = lineLayerData(layer);
    Object.assign(data.entries[0], entry);
    useProjectStore.setState({ project: makeProject({ layers: [data], objects: [rect()] }), selectedLayerId: data.id, selectedObjectIds: [] });
  };
}

describe('Design parity: Layers panel mount and empty states (10.1, 10.2)', () => {
  it('10.1 no project shows "No project" in the Layers panel', async () => {
    await renderDesign(noProject);
    expect(within(screen.getByTestId('panel-zone-top-right')).getByText('No project')).toBeInTheDocument();
  });

  it('10.2 a project without layers shows the empty-layer row', async () => {
    await renderDesign(emptyProject);
    expect(screen.getByTestId('empty-layer-row')).toHaveTextContent('Draw or import to create a layer');
  });
});

describe('Design parity: layer card (10.2)', () => {
  it('10.2 title bar and its header actions with names and gates', async () => {
    await renderDesign(lineLayer);
    expect(within(screen.getByTestId('layer-title-bar')).getByText('Layer')).toBeInTheDocument();
    expect(inCard().getByRole('button', { name: 'Select all objects on this layer' })).toHaveAttribute('data-testid', 'select-all-on-layer');
    expect(inCard().getByRole('button', { name: 'Toggle lock on layer objects' })).toHaveAttribute('data-testid', 'lock-layer');
    expect(inCard().getByRole('button', { name: 'Copy layer settings' })).toHaveAttribute('data-testid', 'copy-layer-settings');
    expect(inCard().getByTestId('paste-layer-settings')).toBeDisabled();
    expect(inCard().getByTestId('paste-layer-settings')).toHaveAccessibleName('No layer settings on clipboard');
    // Run order: named IconButtons with chevron icons (no text glyph).
    expect(inCard().getByRole('button', { name: 'Move up' })).toHaveAttribute('data-testid', 'layer-move-earlier');
    expect(inCard().getByTestId('layer-move-earlier')).toBeDisabled();
    expect(inCard().getByTestId('layer-move-earlier')).toHaveTextContent('');
    expect(inCard().getByTestId('layer-move-earlier').querySelector('svg')).not.toBeNull();
    expect(inCard().getByRole('button', { name: 'Move down' })).toHaveAttribute('data-testid', 'layer-move-later');
    expect(inCard().getByTestId('layer-move-later')).toBeDisabled();
    expect(inCard().getByTestId('layer-move-later').querySelector('svg')).not.toBeNull();
    expect(inCard().getByRole('button', { name: 'Delete layer' })).toHaveAttribute('data-testid', 'delete-layer');
    expect(inCard().getByTestId('select-all-on-layer')).toBeEnabled();
    expect(inCard().getByTestId('lock-layer')).toBeEnabled();
  });

  it('10.2 paste is named "Paste layer settings" once settings are copied', async () => {
    await renderDesign(lineLayer);
    fireEvent.click(inCard().getByTestId('copy-layer-settings'));
    expect(inCard().getByTestId('paste-layer-settings')).toHaveAccessibleName('Paste layer settings');
    expect(inCard().getByTestId('paste-layer-settings')).toBeEnabled();
  });

  it('10.2 name, colour, scope hint, Show, Output, Air Assist and the output help', async () => {
    await renderDesign(lineLayer);
    expect(inCard().getByTestId('layer-quick-name-input')).toHaveValue('Cut Layer');
    expect(inCard().getByLabelText('Name')).toBe(inCard().getByTestId('layer-quick-name-input'));
    expect(inCard().getByRole('button', { name: 'Color' })).toHaveAttribute('data-testid', 'quick-edit-color');
    expect(inCard().getByTestId('layer-settings-scope')).toHaveTextContent('Settings apply to 1 object(s) on this layer.');
    expect(inCard().getByTestId('show-toggle')).toHaveAccessibleName('Show');
    expect(inCard().getByTestId('output-toggle')).toHaveAccessibleName('Output');
    expect(inCard().getByTestId('sub-layer-air-assist-entry-1')).toHaveAccessibleName('Air Assist');
    expect(inCard().getAllByRole('switch', { name: 'Air Assist' })).toHaveLength(1);
    expect(inCard().getByTestId('layer-output-show-help')).toHaveTextContent(/Output includes this layer in the laser job/);
    expect(inCard().queryByTestId('layer-fill-opacity')).toBeNull();
    expect(inCard().queryByText('Sub-layers')).toBeNull();
  });

  it('10.2 two layers: run-order buttons enable at the inner ends', async () => {
    await renderDesign(() => {
      lineLayer();
      const second = lineLayerData({ id: 'layer-2', name: 'Second', color_tag: '#00FF00', order_index: 1 });
      useProjectStore.setState((s) => ({ project: { ...s.project!, layers: [...s.project!.layers, second] }, selectedLayerId: 'layer-2' }));
    });
    expect(inCard().getByTestId('layer-move-earlier')).toBeEnabled();
    expect(inCard().getByTestId('layer-move-later')).toBeDisabled();
  });

  it('10.2 filled modes show the opacity slider and its help', async () => {
    await renderDesign(fillLayer);
    expect(inCard().getByTestId('layer-fill-opacity-control')).toBeInTheDocument();
    expect(inCard().getByRole('slider', { name: 'Opacity (%)' })).toHaveAttribute('data-testid', 'layer-fill-opacity');
    expect(inCard().getByText(/Canvas preview only/)).toBeInTheDocument();
  });

  it('10.2 a tool layer: no Output, no Air Assist, no cut settings, the tool help', async () => {
    await renderDesign(toolLayer);
    expect(inCard().getByTestId('show-toggle')).toBeInTheDocument();
    expect(inCard().queryByTestId('output-toggle')).toBeNull();
    expect(inCard().queryByRole('switch', { name: 'Air Assist' })).toBeNull();
    expect(inCard().queryByRole('button', { name: 'Air Assist' })).toBeNull();
    expect(inCard().getByTestId('copy-layer-settings')).toBeDisabled();
    expect(inCard().getByTestId('paste-layer-settings')).toBeDisabled();
    expect(inCard().getByTestId('delete-layer')).toBeEnabled();
    expect(inCard().getByTestId('select-all-on-layer')).toBeDisabled();
    expect(inCard().getByTestId('lock-layer')).toBeDisabled();
    expect(inCard().getByTestId('layer-output-show-help')).toHaveTextContent(/never produce laser output/);
    expect(inCard().queryByTestId('sub-layer-speed-slider-entry-1')).toBeNull();
  });

  it('10.2 several sub-layers: the "Sub-layers" heading, no quick Air Assist', async () => {
    await renderDesign(multiSubLayer);
    expect(inCard().getByText('Sub-layers')).toBeInTheDocument();
    expect(within(inCard().getByTestId('layer-quick-controls')).queryByRole('switch', { name: 'Air Assist' })).toBeNull();
    expect(within(inCard().getByTestId('layer-quick-controls')).queryByRole('button', { name: 'Air Assist' })).toBeNull();
  });

  it('rotary: the layer card is unchanged (no Design control depends on rotary)', async () => {
    await renderDesign(rotary);
    expect(inCard().getByTestId('show-toggle')).toBeInTheDocument();
    expect(inCard().getByTestId('sub-layer-speed-slider-entry-1')).toBeInTheDocument();
  });

  it('Task 5: Show, Output and Air Assist are switches with the same names and handlers', async () => {
    await renderDesign(lineLayer);
    const setLayerVisible = vi.spyOn(projectService, 'setLayerVisible').mockResolvedValue(undefined as never);
    const updateLayer = vi.fn().mockResolvedValue(true);
    const updateCutEntry = vi.fn().mockResolvedValue(true);
    act(() => useProjectStore.setState({ updateLayer, updateCutEntry }));
    const controls = within(inCard().getByTestId('layer-quick-controls'));
    const show = controls.getByRole('switch', { name: 'Show' });
    const output = controls.getByRole('switch', { name: 'Output' });
    const air = controls.getByRole('switch', { name: 'Air Assist' });
    expect(show).toHaveAttribute('data-testid', 'show-toggle');
    expect(output).toHaveAttribute('data-testid', 'output-toggle');
    expect(air).toHaveAttribute('data-testid', 'sub-layer-air-assist-entry-1');
    for (const sw of [show, output]) {
      expect(sw).toHaveAttribute('aria-checked', 'true');
      expect(sw).not.toHaveAttribute('aria-pressed');
      expect(sw).toHaveAccessibleDescription(/Output includes this layer in the laser job/);
    }
    expect(air).toHaveAttribute('aria-checked', 'false');
    fireEvent.click(output);
    expect(updateLayer).toHaveBeenCalledWith('layer-line', { enabled: false });
    fireEvent.click(air);
    expect(updateCutEntry).toHaveBeenCalledWith('layer-line', 'entry-1', { air_assist: true });
    // The visible caption is the switch's label: clicking it flips the same switch.
    fireEvent.click(controls.getByText('Output'));
    expect(updateLayer).toHaveBeenCalledTimes(2);
    // Each label is only as wide as its switch and caption, so blank space beside it toggles nothing.
    for (const sw of [show, output, air]) {
      expect(sw.closest('label')!.className.split(/\s+/)).not.toContain('flex-1');
    }
    await act(async () => { fireEvent.click(show); });
    expect(setLayerVisible).toHaveBeenCalledWith('layer-line', false);
  });

  it('Task 5: the layers empty states (no project, no layers) render through EmptyState', async () => {
    await renderDesign(noProject);
    const noProjectTitle = within(screen.getByTestId('panel-zone-top-right')).getByText('No project');
    expect(noProjectTitle.tagName).toBe('STRONG');
    expect(noProjectTitle.parentElement).toHaveClass('border-dashed', 'rounded-[9px]');
    expect(noProjectTitle.parentElement?.className).not.toMatch(/\btext-xs\b|\bitalic\b/);
  });

  it('Task 5: the no-layers empty state renders through EmptyState', async () => {
    await renderDesign(emptyProject);
    const title = within(screen.getByTestId('empty-layer-row')).getByText('Draw or import to create a layer');
    expect(title.tagName).toBe('STRONG');
    expect(title.parentElement).toHaveClass('border-dashed', 'rounded-[9px]');
  });
});

describe('Design parity: layer colour picker (10.3)', () => {
  it('10.3 the swatch opens the picker with one named swatch per free palette colour', async () => {
    await renderDesign(lineLayer);
    fireEvent.click(inCard().getByTestId('quick-edit-color'));
    const picker = screen.getByTestId('layer-color-picker');
    expect(within(picker).getAllByRole('button')).toHaveLength(32);
    // Named by the palette colour locale keys (panels.color_palette.colors.*).
    expect(within(picker).getByRole('button', { name: 'Black' })).toBeInTheDocument();
    expect(within(picker).getByRole('button', { name: 'Tool 2' })).toBeInTheDocument();
  });

  it('Task 5: the colour picker is role="dialog" with a name, closes on Escape and returns focus', async () => {
    await renderDesign(lineLayer);
    const swatch = inCard().getByTestId('quick-edit-color');
    expect(swatch).toHaveAttribute('aria-haspopup', 'dialog');
    expect(swatch).toHaveAttribute('aria-expanded', 'false');
    fireEvent.click(swatch);
    const dialog = screen.getByRole('dialog', { name: 'Color' });
    expect(dialog).toHaveAttribute('data-testid', 'layer-color-picker');
    expect(dialog).toHaveClass('bg-bb-surface-elevated', 'shadow-bb-popover', 'rounded-bb-panel');
    expect(swatch).toHaveAttribute('aria-expanded', 'true');
    // Focus moves to the current colour, which is marked pressed.
    const current = within(dialog).getByRole('button', { name: 'Red' });
    expect(current).toHaveAttribute('aria-pressed', 'true');
    expect(document.activeElement).toBe(current);
    expect(within(dialog).getByRole('button', { name: 'Black' })).toHaveAttribute('aria-pressed', 'false');
    // Arrow keys move within the grid.
    fireEvent.keyDown(current, { key: 'ArrowRight' });
    expect(document.activeElement).toBe(within(dialog).getByRole('button', { name: 'Green' }));
    fireEvent.keyDown(document.activeElement as HTMLElement, { key: 'Escape' });
    expect(screen.queryByRole('dialog', { name: 'Color' })).toBeNull();
    expect(document.activeElement).toBe(swatch);
  });

  it('Task 5: an outside click closes the picker and returns focus; a pick sets the layer colour', async () => {
    await renderDesign(lineLayer);
    const updateLayer = vi.fn().mockResolvedValue(true);
    act(() => useProjectStore.setState({ updateLayer }));
    const swatch = inCard().getByTestId('quick-edit-color');
    fireEvent.click(swatch);
    fireEvent.click(screen.getByTestId('layer-color-picker-backdrop'));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(document.activeElement).toBe(swatch);
    expect(updateLayer).not.toHaveBeenCalled();
    fireEvent.click(swatch);
    fireEvent.click(within(screen.getByRole('dialog', { name: 'Color' })).getByRole('button', { name: 'Tool 2' }));
    expect(updateLayer).toHaveBeenCalledWith('layer-line', { color_tag: '#00D4FF' });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(document.activeElement).toBe(swatch);
  });
});

describe('Design parity: sub-layer stack chrome (10.4)', () => {
  it('10.4 one sub-layer: Output switch, reset and "+ Sub-layer"', async () => {
    await renderDesign(lineLayer);
    // The layer Output switch (role="switch", Task 5) and the sub-layer switch have distinct names (final fix I2).
    expect(inCard().getByRole('switch', { name: 'Output' })).toHaveAttribute('data-testid', 'output-toggle');
    const subOutput = inCard().getByRole('switch', { name: 'Sub-layer output' });
    expect(subOutput).toHaveAttribute('aria-checked', 'true');
    expect(subOutput).not.toHaveAttribute('aria-pressed');
    expect(subOutput.closest('label')).toHaveTextContent('Sub-layer output');
    expect(inCard().queryByRole('button', { name: 'Output' })).toBeNull();
    // A named IconButton (Task 6).
    expect(inCard().getByRole('button', { name: 'Reset this sub-layer to built-in defaults for its operation' }))
      .toHaveAttribute('data-testid', 'sub-layer-reset-entry-1');
    const add = inCard().getByTestId('add-sub-layer');
    expect(add).toHaveTextContent('Sub-layer');
    // Task 6: the old title is the accessible name and an app Tooltip, not a native title.
    expect(add).toHaveAccessibleName('Add sub-layer');
    expect(add).not.toHaveAttribute('title');
    expect(add).toBeEnabled();
    expect(inCard().queryByTestId('sub-layer-tabs')).toBeNull();
  });

  it('10.4 several sub-layers: tabs, order hint, card, glyph buttons, summary, reset and delete', async () => {
    await renderDesign(multiSubLayer);
    expect(inCard().getByText('Sub-layers run in order, top to bottom.')).toBeInTheDocument();
    const tabs = inCard().getByTestId('sub-layer-tabs');
    expect(within(tabs).getByTestId('sub-layer-tab-0')).toHaveTextContent('1. Line');
    expect(within(tabs).getByTestId('sub-layer-tab-1')).toHaveTextContent('2. Fill');
    const first = inCard().getByTestId('sub-layer-card-0');
    expect(within(first).getByText(/1 · Line/)).toBeInTheDocument();
    expect(within(first).getByText(/80% · 1 pass/)).toBeInTheDocument();
    const subOutput = within(first).getByRole('switch', { name: 'Sub-layer output' });
    expect(subOutput).toHaveAttribute('aria-checked', 'true');
    expect(subOutput).not.toHaveAttribute('aria-pressed');
    expect(within(first).getByTestId('sub-layer-expand-entry-1')).toBeInTheDocument();
    expect(within(first).getByTestId('sub-layer-up-entry-1')).toBeDisabled();
    expect(within(first).getByTestId('sub-layer-down-entry-1')).toBeEnabled();
    expect(within(first).getByTestId('sub-layer-reset-entry-1')).toHaveAccessibleName('Reset this sub-layer to built-in defaults for its operation');
    // Task 6: Delete is a named trash IconButton (was a text button).
    expect(within(first).getByTestId('sub-layer-delete-entry-1')).toHaveAccessibleName('Delete');
    expect(inCard().queryByTestId('sub-layer-card-1')).toBeNull();
    fireEvent.click(within(tabs).getByTestId('sub-layer-tab-1'));
    expect(inCard().getByTestId('sub-layer-card-1')).toBeInTheDocument();
    expect(within(inCard().getByTestId('sub-layer-card-1')).getByTestId('sub-layer-down-entry-2')).toBeDisabled();
  });

  it('10.4 eleven sub-layers disable "+ Sub-layer" with the maximum title', async () => {
    await renderDesign(() => {
      lineLayer();
      const layer = lineLayerData();
      for (let i = 2; i <= 11; i += 1) layer.entries.push({ ...layer.entries[0], id: `entry-${i}` });
      useProjectStore.setState((s) => ({ project: { ...s.project!, layers: [layer] } }));
    });
    expect(inCard().getByTestId('add-sub-layer')).toBeDisabled();
    expect(inCard().getByTestId('add-sub-layer')).toHaveAttribute('title', 'Maximum of 11 sub-layers reached');
  });

  it('10.4 the tool layer placeholder in SubLayerStack', async () => {
    await renderSurface(toolLayer, <SubLayerStack layerId="layer-tool" />);
    expect(screen.getByTestId('tool-layer-settings-placeholder')).toHaveTextContent('Tool layer');
  });

  it('Task 6: sub-layer expand, move up, move down, reset and delete are named buttons calling the same actions', async () => {
    await renderDesign(multiSubLayer);
    const reorderCutEntry = vi.fn().mockResolvedValue(undefined);
    const removeCutEntry = vi.fn().mockResolvedValue(undefined);
    const resetCutEntryToDefaults = vi.fn().mockResolvedValue(undefined);
    const addCutEntry = vi.fn().mockResolvedValue(undefined);
    act(() => useProjectStore.setState({ reorderCutEntry, removeCutEntry, resetCutEntryToDefaults, addCutEntry }));
    const first = within(inCard().getByTestId('sub-layer-card-0'));
    const collapse = first.getByRole('button', { name: 'Collapse sub-layer' });
    expect(collapse).toHaveAttribute('data-testid', 'sub-layer-expand-entry-1');
    expect(first.getByRole('button', { name: 'Move up' })).toHaveAttribute('data-testid', 'sub-layer-up-entry-1');
    expect(first.getByRole('button', { name: 'Move up' })).toBeDisabled();
    const down = first.getByRole('button', { name: 'Move down' });
    expect(down).toHaveAttribute('data-testid', 'sub-layer-down-entry-1');
    for (const id of ['sub-layer-expand-entry-1', 'sub-layer-up-entry-1', 'sub-layer-down-entry-1', 'sub-layer-reset-entry-1', 'sub-layer-delete-entry-1']) {
      const glyph = first.getByTestId(id);
      expect(glyph.textContent, id).toBe('');
      expect(glyph.querySelector('svg'), id).not.toBeNull();
    }
    fireEvent.click(down);
    expect(reorderCutEntry).toHaveBeenCalledWith('layer-line', 'entry-1', 1);
    fireEvent.click(first.getByRole('button', { name: 'Reset this sub-layer to built-in defaults for its operation' }));
    expect(resetCutEntryToDefaults).toHaveBeenCalledWith('layer-line', 'entry-1');
    fireEvent.click(first.getByRole('button', { name: 'Delete' }));
    expect(removeCutEntry).toHaveBeenCalledWith('layer-line', 'entry-1');
    fireEvent.click(inCard().getByRole('button', { name: 'Add sub-layer' }));
    expect(addCutEntry).toHaveBeenCalledWith('layer-line', 'entry-2');
    // The second card: Move up works, Move down is the end.
    fireEvent.click(within(inCard().getByTestId('sub-layer-tabs')).getByTestId('sub-layer-tab-1'));
    const second = within(inCard().getByTestId('sub-layer-card-1'));
    fireEvent.click(second.getByRole('button', { name: 'Move up' }));
    expect(reorderCutEntry).toHaveBeenLastCalledWith('layer-line', 'entry-2', 0);
    expect(second.getByRole('button', { name: 'Move down' })).toBeDisabled();
    // Collapsing falls back to the first sub-layer, as before.
    fireEvent.click(second.getByRole('button', { name: 'Collapse sub-layer' }));
    expect(inCard().getByTestId('sub-layer-card-0')).toBeInTheDocument();
  });

  it('Task 6: the sub-layer tabs are a tab list with the selected tab marked, and arrow keys move between them', async () => {
    await renderDesign(multiSubLayer);
    const strip = inCard().getByRole('tablist', { name: 'Sub-layers' });
    expect(strip).toHaveAttribute('data-testid', 'sub-layer-tabs');
    const tabs = within(strip).getAllByRole('tab');
    expect(tabs.map((tab) => tab.getAttribute('data-testid'))).toEqual(['sub-layer-tab-0', 'sub-layer-tab-1']);
    expect(tabs[0]).toHaveAttribute('aria-selected', 'true');
    expect(tabs[1]).toHaveAttribute('aria-selected', 'false');
    expect(tabs[0]).toHaveAttribute('tabindex', '0');
    expect(tabs[1]).toHaveAttribute('tabindex', '-1');
    const panel = inCard().getByRole('tabpanel');
    expect(panel).toHaveAttribute('data-testid', 'sub-layer-card-0');
    expect(panel).toHaveAccessibleName('1. Line');
    fireEvent.keyDown(tabs[0], { key: 'ArrowRight' });
    expect(within(strip).getByTestId('sub-layer-tab-1')).toHaveAttribute('aria-selected', 'true');
    expect(document.activeElement).toBe(within(strip).getByTestId('sub-layer-tab-1'));
    expect(inCard().getByTestId('sub-layer-card-1')).toBeInTheDocument();
    fireEvent.keyDown(within(strip).getByTestId('sub-layer-tab-1'), { key: 'Home' });
    expect(inCard().getByTestId('sub-layer-card-0')).toBeInTheDocument();
    fireEvent.keyDown(within(strip).getByTestId('sub-layer-tab-0'), { key: 'ArrowLeft' });
    expect(inCard().getByTestId('sub-layer-card-1')).toBeInTheDocument();
  });

  it('Task 6: the operation Mode select has the accessible name "Mode" and changes the operation', async () => {
    await renderDesign(lineLayer);
    const updateCutEntry = vi.fn().mockResolvedValue(true);
    act(() => useProjectStore.setState({ updateCutEntry }));
    const control = inCard().getByTestId('sub-layer-mode-control');
    expect(within(control).getByRole('combobox', { name: 'Mode' })).toBe(operationSelect());
    expect(selectedOptionLabel('Mode')).toBe('Line');
    // No operation is disabled on any machine today, so no option carries aria-disabled.
    fireEvent.click(operationSelect());
    expect(within(screen.getByRole('listbox')).getAllByRole('option').some((o) => o.hasAttribute('aria-disabled'))).toBe(false);
    fireEvent.keyDown(operationSelect(), { key: 'Escape' });
    await chooseOption('Mode', 'Fill');
    expect(updateCutEntry).toHaveBeenCalledWith('layer-line', 'entry-1', expect.objectContaining({ operation: 'fill', vector_settings: null }));
    expect(updateCutEntry.mock.calls[0][2].raster_settings).not.toBeNull();
  });
});

describe('Design parity: core cut fields and mode picker (10.5, 10.9)', () => {
  it('10.5 Mode, Speed, Power, Passes and Air Assist for a line layer', async () => {
    await renderDesign(lineLayer);
    expect(operationSelect()).toBeInTheDocument();
    expect(selectedOptionValue('Mode')).toBe('line');
    expect(optionLabels('Mode')).toEqual(['Line', 'Fill', 'Offset Fill']);
    expect(inCard().getByRole('slider', { name: 'Speed (mm/min)' })).toHaveAttribute('data-testid', 'sub-layer-speed-slider-entry-1');
    expect(inCard().getByRole('spinbutton', { name: 'Speed (mm/min)' })).toBeInTheDocument();
    expect(inCard().getByRole('slider', { name: 'Power (%)' })).toHaveAttribute('data-testid', 'sub-layer-power-slider-entry-1');
    expect(inCard().getByRole('spinbutton', { name: 'Power (%)' })).toBeInTheDocument();
    expect(inCard().getByRole('slider', { name: 'Passes' })).toHaveAttribute('data-testid', 'sub-layer-passes-slider-entry-1');
    expect(inCard().queryByLabelText('Min Power (%)')).toBeNull();
    expect(inCard().queryByLabelText(/Z Offset/)).toBeNull();
    expect(inCard().queryByRole('status')).toBeNull();
  });

  it('10.9 an image layer adds "Image" to the operation options', async () => {
    await renderDesign(imageLayer);
    expect(optionTexts(operationSelect())).toEqual(['Line', 'Fill', 'Offset Fill', 'Image']);
  });

  it('10.5 the speed-limit status shows when the speed exceeds the profile maximum', async () => {
    await renderDesign(layerWith(grblProfile(), { speed_mm_min: 9000 }));
    expect(inCard().getByRole('status')).toHaveTextContent('Requested speed exceeds the machine limit: 6000 mm/min');
  });

  it('10.5 Min Power shows for a DSP controller', async () => {
    await renderDesign(layerWith(makeMachineProfile({ id: 'ruida', firmware_type: 'ruida' }), {}));
    expect(inCard().getByLabelText('Min Power (%)')).toBeInTheDocument();
  });

  it('10.5 Z Offset shows on a machine with Z moves', async () => {
    await renderDesign(layerWith(makeMachineProfile({ id: 'z', supports_z_moves: true } as Partial<MachineProfile>), {}));
    expect(inCard().getByLabelText('Z Offset (mm)')).toBeInTheDocument();
  });

  it('10.5 "Disable Air Assist" offers to clear a saved flag on a driver without automatic air', async () => {
    await renderDesign(() => {
      layerWith(grblProfile(), { air_assist: true })();
      useMachineStore.setState({ runtimeControllerModel: 'xtool_d1_pro' });
    });
    expect(inCard().queryByRole('button', { name: 'Air Assist' })).toBeNull();
    expect(inCard().getByRole('button', { name: 'Disable Air Assist' })).toBeInTheDocument();
  });

  it('10.5 galvo: the alternate speed unit line, no Air Assist; BSL shows the simulated Z offset', async () => {
    await renderDesign(galvoBsl);
    const speed = inCard().getByTestId('sub-layer-speed-slider-entry-1').closest('[data-cut-control="speed"]') as HTMLElement;
    expect(within(speed).getByText(/^\d[\d.,]* mm\/(min|sec)$/)).toBeInTheDocument();
    expect(inCard().queryByRole('button', { name: 'Air Assist' })).toBeNull();
    expect(inCard().getByLabelText('Z offset for simulation (mm)')).toBeInTheDocument();
  });

  it('10.5 several sub-layers show Air Assist inside the stack', async () => {
    await renderDesign(multiSubLayer);
    expect(within(inCard().getByTestId('sub-layer-card-0')).getByTestId('sub-layer-air-assist-entry-1')).toHaveAccessibleName('Air Assist');
  });
});

describe('Design parity: raster block (10.6) and fill angles (10.13)', () => {
  it('10.6 a fill layer: Raster heading, line interval, scan angle, fill angles, overscan, bidirectional', async () => {
    await renderDesign(fillLayer);
    expect(inCard().getByText('Raster')).toBeInTheDocument();
    expect(inCard().getByLabelText('Line Interval (mm)')).toBeInTheDocument();
    expect(inCard().getByLabelText('Scan Angle (°)')).toBeInTheDocument();
    expect(inCard().getByLabelText('Overscan (mm)')).toBeInTheDocument();
    expect(inCard().getByRole('checkbox', { name: 'Bidirectional' })).toBeChecked();
    const angles = inCard().getByRole('combobox', { name: 'Fill angles' });
    expect(optionsOf(angles).find((o) => o.text === 'Single angle')?.value).toBe('single');
    expect(angles).toHaveTextContent('Single angle');
    expect(optionTexts(angles)).toEqual(['Single angle', 'Cross-Hatch', 'Multiple angles']);
    expect(inCard().queryByLabelText('Angle count')).toBeNull();
    // A fill layer has no raster Mode select (image only).
    expect(inCard().getAllByRole('combobox')).toHaveLength(2);
  });

  it('10.13 cross-hatch shows the angle count, increment and sweep summary', async () => {
    await renderDesign(() => {
      fillLayer();
      const layer = useProjectStore.getState().project!.layers[0];
      layer.entries[0].raster_settings = makeRasterSettings({ angle_passes: 2, angle_increment_deg: 90, crosshatch: true });
    });
    expect(inCard().getByRole('combobox', { name: 'Fill angles' })).toHaveTextContent('Cross-Hatch');
    expect(inCard().getByLabelText('Angle count')).toHaveValue(2);
    expect(inCard().getByLabelText('Angle Increment (°)')).toBeInTheDocument();
    expect(inCard().getByText(/Total sweeps/)).toBeInTheDocument();
  });

  it('10.6 an image layer: raster Mode with every option, overscan, no fill angles', async () => {
    await renderDesign(imageLayer);
    const raster = rasterModeSelect();
    expect(raster).toHaveTextContent('Floyd-Steinberg');
    expect(optionTexts(raster)).toEqual([
      'Grayscale', 'Threshold', 'Floyd-Steinberg', 'Ordered Dither', 'Stucki', 'Jarvis', 'Sierra',
      'Atkinson', 'Halftone', 'Newsprint', 'Sketch', '3D Sliced (Experimental)',
    ]);
    expect(optionsOf(raster).every((o) => !o.disabled)).toBe(true);
    expect(inCard().getByText('Raster')).toBeInTheDocument();
    expect(inCard().getByLabelText('Line Interval (mm)')).toBeInTheDocument();
    expect(inCard().getByLabelText('Overscan (mm)')).toBeInTheDocument();
    expect(inCard().queryByRole('combobox', { name: 'Fill angles' })).toBeNull();
  });

  it('10.6 a JCZ galvo disables Grayscale with the unsupported suffix and hides overscan', async () => {
    await renderDesign(() => {
      imageLayer();
      useProjectStore.getState().project!.layers[0].entries[0].raster_settings = makeRasterSettings({ mode: 'grayscale' });
      useMachineStore.setState({ profiles: [makeMachineProfile({ id: 'jcz', firmware_type: 'jcz', galvo: { field_width_mm: 110, field_height_mm: 110, swap_xy: false, flip_x: false, flip_y: false, sources: [] } } as Partial<MachineProfile>)], activeProfileId: 'jcz' });
    });
    expect(optionsOf(rasterModeSelect())[0]).toEqual({ text: 'Grayscale · Unsupported on this machine', value: 'grayscale', disabled: true });
    expect(inCard().queryByLabelText('Overscan (mm)')).toBeNull();
  });

  it('10.6 a laser without a known driver disables a saved 3D Sliced mode with the suffix', async () => {
    await renderDesign(() => {
      depthMapLayer();
      useMachineStore.setState({ profiles: [makeMachineProfile({ id: 'pecker', firmware_type: 'laser_pecker' })], activeProfileId: 'pecker' });
    });
    const last = optionsOf(rasterModeSelect()).pop();
    expect(last).toEqual({ text: '3D Sliced (Experimental) · Unsupported on this machine', value: 'depth_map', disabled: true });
  });

  it('Task 7: the raster Mode select has the accessible name "Mode" and becomes the shared Select', async () => {
    const updateCutEntry = vi.fn().mockResolvedValue(true);
    await renderDesign(() => {
      imageLayer();
      useProjectStore.setState({ updateCutEntry });
    });
    // Two selects are named "Mode" on an image layer: the operation (in the stack body) and the raster method.
    expect(inCard().getAllByRole('combobox', { name: 'Mode' })).toHaveLength(2);
    expect(within(rasterBlock()).getByRole('heading', { name: 'Raster' })).toBeInTheDocument();
    expect(rasterBlock().querySelector('select')).toBeNull();
    fireEvent.click(rasterModeSelect());
    fireEvent.click(within(screen.getByRole('listbox')).getByRole('option', { name: 'Halftone' }));
    expect(updateCutEntry).toHaveBeenCalledWith('layer-image', 'entry-1', { raster_settings: { ...makeRasterSettings(), mode: 'halftone' } });
  });
});

describe('Design parity: offset fill block (10.7) and vector block (10.8)', () => {
  it('10.7 offset fill settings, its fields and the disabled placeholders', async () => {
    await renderDesign(offsetFillLayer);
    const block = inCard().getByTestId('offset-fill-settings-entry-1');
    expect(within(block).getByText('Offset Fill')).toBeInTheDocument();
    expect(within(block).getByTestId('offset-fill-mode-graphic')).toBeInTheDocument();
    expect(within(block).getByLabelText('Line Interval (mm)')).toBeInTheDocument();
    expect(within(block).getByLabelText('Lines per inch')).toBeInTheDocument();
    expect(within(block).getByText('Grouping')).toBeInTheDocument();
    expect(within(block).getByLabelText('Fill all shapes at once')).toBeChecked();
    expect(within(block).getByLabelText('Fill groups together')).not.toBeChecked();
    expect(within(block).getByLabelText('Fill shapes individually')).not.toBeChecked();
    expect(within(block).getByRole('checkbox', { name: 'Bi-directional fill' })).toBeDisabled();
    expect(within(block).getByRole('checkbox', { name: 'Cross-Hatch' })).toBeDisabled();
    expect(within(block).getByLabelText('Scan Angle (deg)')).toBeDisabled();
    expect(within(block).getAllByTitle('Not supported for Beam Bench Offset Fill yet')).toHaveLength(3);
  });

  it('10.8 offset fill also shows kerf offset, offset overlap and offset outward', async () => {
    await renderDesign(offsetFillLayer);
    expect(inCard().getByLabelText('Kerf Offset (mm)')).toBeInTheDocument();
    expect(inCard().getByLabelText('Offset Overlap (mm)')).toBeInTheDocument();
    expect(inCard().getByRole('checkbox', { name: 'Offset Outward' })).toBeInTheDocument();
    expect(inCard().queryByRole('checkbox', { name: 'Perforation' })).toBeNull();
  });

  it('10.8 a line layer: Perforation and kerf offset; enabled perforation adds On and Off', async () => {
    await renderDesign(layerWith(grblProfile(), { vector_settings: makeVectorSettings({ perforation_enabled: true }) }));
    expect(inCard().getByRole('checkbox', { name: 'Perforation' })).toBeChecked();
    expect(inCard().getByLabelText('On (ms)')).toBeInTheDocument();
    expect(inCard().getByLabelText('Off (ms)')).toBeInTheDocument();
    expect(inCard().getByLabelText('Kerf Offset (mm)')).toBeInTheDocument();
    expect(inCard().queryByLabelText('Offset Overlap (mm)')).toBeNull();
  });

  it('10.8 a galvo with saved perforation offers "Disable Perforation · Unsupported on this machine"', async () => {
    await renderDesign(layerWith(bslProfile(), { vector_settings: makeVectorSettings({ perforation_enabled: true }) }));
    expect(inCard().queryByRole('checkbox', { name: 'Perforation' })).toBeNull();
    expect(inCard().getByRole('button', { name: /Disable Perforation · Unsupported on this machine/ })).toBeInTheDocument();
  });
});

describe('Design parity: galvo fields (10.10, 10.11)', () => {
  it('10.10 BSL: Galvo source, the default hint, frequency and pulse width', async () => {
    await renderDesign(galvoBsl);
    const source = inCard().getByRole('combobox', { name: 'Galvo source' });
    expect(optionTexts(source)).toEqual(['MOPA fiber', 'Blue diode']);
    expect(inCard().getByText('Profile default · MOPA fiber')).toBeInTheDocument();
    expect(inCard().getByRole('spinbutton', { name: 'Frequency (kHz)' })).toHaveValue(30);
    expect(inCard().queryByRole('button', { name: 'Use the profile frequency' })).toBeNull();
    expect(optionTexts(inCard().getByRole('combobox', { name: 'Pulse width (ns)' }))).toEqual(['100', '180']);
  });

  it('10.10 BSL: a saved frequency offers "Use the profile frequency"', async () => {
    await renderDesign(layerWith(bslProfile(), { galvo: { source_id: 'fiber', frequency_khz: 45 } }));
    expect(inCard().getByRole('button', { name: 'Use the profile frequency' })).toBeInTheDocument();
    expect(inCard().queryByText(/^Profile default ·/)).toBeNull();
  });

  it('10.10 offline: a project with galvo settings and no profile offers "Profile default"', async () => {
    await renderDesign(layerWith(null, { galvo: { frequency_khz: 35 } }));
    expect(optionTexts(inCard().getByRole('combobox', { name: 'Galvo source' }))[0]).toBe('Profile default');
  });

  it('10.11 JCZ: the nullable frequency box and the pulse width select', async () => {
    await renderDesign(galvoJcz);
    expect(inCard().getByRole('combobox', { name: 'Galvo source' })).toBeInTheDocument();
    const frequency = inCard().getByRole('spinbutton', { name: 'Frequency (kHz)' });
    expect(frequency).toHaveValue(null);
    expect(frequency).toHaveAttribute('placeholder', '30');
    expect(optionTexts(inCard().getByRole('combobox', { name: 'Pulse width (ns)' }))).toEqual(['100', '200']);
  });
});

describe('Design parity: 3D Sliced settings (10.12)', () => {
  it('10.12 gantry: hint, passes, start pass, angle, negative, cleanup fields; no galvo-only cleanup', async () => {
    await renderDesign(depthMapLayer);
    expect(inCard().getByText(/Lighter areas stay high/)).toBeInTheDocument();
    expect(inCard().getByLabelText('Number of Passes')).toHaveValue(4);
    expect(inCard().getByLabelText('Start at pass')).toBeInTheDocument();
    expect(inCard().getByLabelText('Angle Increment (°)')).toBeInTheDocument();
    expect(inCard().getByRole('checkbox', { name: 'Negative Image' })).toBeInTheDocument();
    expect(inCard().getByRole('checkbox', { name: 'Enable cleanup pass' })).toBeChecked();
    expect(inCard().getByLabelText('Clean after # of passes')).toBeInTheDocument();
    expect(inCard().getByRole('checkbox', { name: 'Clean whole image' })).toBeChecked();
    expect(inCard().getByRole('status')).toHaveTextContent(/white areas and backgrounds/);
    expect(inCard().getByLabelText('Cleanup speed (mm/min)')).toBeInTheDocument();
    expect(inCard().getByLabelText('Cleanup power (%)')).toBeInTheDocument();
    expect(inCard().getByLabelText('Cleanup line interval (mm)')).toBeInTheDocument();
    expect(inCard().queryByLabelText(/Cleanup frequency/)).toBeNull();
    expect(inCard().queryByLabelText(/Cleanup pulse width/)).toBeNull();
    expect(inCard().queryByRole('slider', { name: 'Passes' })).toBeNull();
  });

  it('10.12 galvo: cleanup frequency and cleanup pulse width with "Same as layer"', async () => {
    await renderDesign(() => {
      depthMapLayer();
      useMachineStore.setState({ profiles: [bslProfile()], activeProfileId: 'g3' });
    });
    expect(inCard().getByLabelText('Cleanup frequency (kHz)')).toBeInTheDocument();
    const width = inCard().getByLabelText('Cleanup pulse width (ns)');
    expect(optionTexts(width)).toEqual(['Same as layer', '100', '180']);
  });
});

describe('Design parity: layer tab strip and Cut Settings dialog (10.15, 10.14, 10.18, 10.22)', () => {
  it('10.15 tablist, tab, colour dot, mode icon, label, speed/power, Show and Add layer', async () => {
    await renderDesign(lineLayer);
    const tab = screen.getByTestId('layer-tab');
    expect(tab).toHaveAttribute('role', 'tab');
    expect(tab).toHaveAttribute('aria-selected', 'true');
    expect(tab.closest('[role="tablist"]')).not.toBeNull();
    // Task 7: the tab's native title became an app Tooltip with the same text.
    expect(tab).not.toHaveAttribute('title');
    fireEvent.focus(tab);
    expect(screen.getByRole('tooltip')).toHaveTextContent('Cut Layer');
    fireEvent.blur(tab);
    expect(within(tab).getByRole('img', { name: 'Mode: Line' })).toBeInTheDocument();
    expect(within(tab).getByTestId('tab-mode-icon')).toHaveAttribute('data-operation', 'line');
    expect(within(tab).getByTestId('tab-label')).toHaveTextContent('Cut Layer');
    expect(within(tab).getByTestId('speed-power')).toHaveTextContent('3000/80%');
    // Task 7: the eye is a sibling of the tab button, named for its action and layer.
    expect(screen.getByRole('button', { name: 'Hide Cut Layer' })).toBeInTheDocument();
    expect(tab.getAttribute('draggable')).toBe('true');
    expect(screen.getByRole('button', { name: 'Add layer' })).toHaveAttribute('data-testid', 'add-layer-tab');
  });

  it('final fix D8: hovering the tab\'s mode icon shows the mode name as the hint, as its native title did', async () => {
    await renderDesign(lineLayer);
    const tab = screen.getByTestId('layer-tab');
    fireEvent.focus(tab);
    expect(screen.getByRole('tooltip')).toHaveTextContent('Cut Layer');
    const icon = within(tab).getByRole('img', { name: 'Mode: Line' });
    // The pointer moves from the tab onto the icon and back onto the tab.
    fireEvent.mouseOut(tab, { relatedTarget: icon });
    expect(screen.getByRole('tooltip')).toHaveTextContent(/^Line$/);
    fireEvent.mouseOut(icon, { relatedTarget: tab });
    expect(screen.getByRole('tooltip')).toHaveTextContent('Cut Layer');
    fireEvent.blur(tab);
  });

  it('10.15 a galvo tab shows its source names', async () => {
    await renderDesign(galvoBsl);
    expect(within(screen.getByTestId('layer-tab')).getByText('MOPA fiber')).toBeInTheDocument();
  });

  it('10.15 Rename from the tab menu opens the inline rename input', async () => {
    await renderDesign(lineLayer);
    await act(async () => { fireEvent.contextMenu(screen.getByTestId('layer-tab')); });
    fireEvent.click(screen.getByTestId('context-menu-item-rename'));
    expect(screen.getByTestId('tab-rename-input')).toHaveValue('Cut Layer');
  });

  it('10.14 double-clicking a tab opens Cut Settings with its controls', async () => {
    await renderDesign(lineLayer);
    fireEvent.doubleClick(screen.getByTestId('layer-tab'));
    const overlay = screen.getByTestId('cut-settings-overlay');
    expect(within(overlay).getByText('Cut settings')).toBeInTheDocument();
    expect(within(overlay).getByRole('button', { name: 'Previous layer' })).toBeDisabled();
    expect(within(overlay).getByRole('button', { name: 'Next layer' })).toBeDisabled();
    expect(within(overlay).getByTestId('layer-name-input')).toHaveValue('Cut Layer');
    expect(within(overlay).getByTestId('close-btn')).toHaveTextContent('Close');
    expect(within(overlay).getByTestId('sub-layer-speed-slider-entry-1')).toBeInTheDocument();
    fireEvent.click(within(overlay).getByTestId('close-btn'));
    expect(screen.queryByTestId('cut-settings-overlay')).toBeNull();
  });

  it('10.14 a tool layer tab does not open Cut Settings', async () => {
    await renderDesign(toolLayer);
    fireEvent.doubleClick(screen.getByTestId('layer-tab'));
    expect(screen.queryByTestId('cut-settings-overlay')).toBeNull();
  });

  it('10.15 Run mode keeps the tabs but drops Add layer', async () => {
    await renderDesign(lineLayer);
    await act(async () => {
      useUiStore.getState().setWorkspaceMode('run');
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(screen.getByTestId('layer-tab')).toBeInTheDocument();
    expect(screen.queryByTestId('add-layer-tab')).toBeNull();
  });

  it('Task 7: Cut Settings is role="dialog" on the shared frame with a labelled name field (it writes on each keystroke, as before)', async () => {
    const updateLayer = vi.fn().mockResolvedValue(true);
    await renderDesign(() => {
      lineLayer();
      useProjectStore.setState({ updateLayer });
    });
    fireEvent.doubleClick(screen.getByTestId('layer-tab'));
    const dialog = screen.getByRole('dialog', { name: 'Cut settings' });
    expect(dialog).toHaveAttribute('aria-modal', 'true');
    expect(screen.getByTestId('cut-settings-overlay')).toContainElement(dialog);
    const name = within(dialog).getByRole('textbox', { name: 'Name' });
    expect(name).toHaveAttribute('data-testid', 'layer-name-input');
    fireEvent.change(name, { target: { value: 'Engrave' } });
    expect(updateLayer).toHaveBeenCalledWith('layer-line', { name: 'Engrave' });
    fireEvent.keyDown(name, { key: 'Escape' });
    expect(screen.queryByRole('dialog', { name: 'Cut settings' })).toBeNull();
  });

  it('Task 7: the tab rename input has an accessible name and the tab Show toggle is not nested in the tab button', async () => {
    const setLayerVisible = vi.spyOn(projectService, 'setLayerVisible').mockResolvedValue(undefined as never);
    await renderDesign(() => {
      lineLayer();
      useProjectStore.setState({ loadProject: vi.fn().mockResolvedValue(undefined) });
    });
    const tab = screen.getByTestId('layer-tab');
    expect(within(tab).queryByRole('button')).toBeNull();
    const eye = screen.getByRole('button', { name: 'Hide Cut Layer' });
    expect(tab.contains(eye)).toBe(false);
    expect(eye.parentElement).toBe(tab.parentElement);
    expect(eye).not.toHaveAttribute('aria-pressed');
    await act(async () => { fireEvent.click(eye); });
    expect(setLayerVisible).toHaveBeenCalledWith('layer-line', false);
    // The tab keeps its role, drag and handlers on the same element.
    expect(tab).toHaveAttribute('role', 'tab');
    expect(tab).toHaveAttribute('draggable', 'true');
    await act(async () => { fireEvent.contextMenu(tab); });
    fireEvent.click(screen.getByTestId('context-menu-item-rename'));
    const rename = screen.getByTestId('tab-rename-input');
    expect(rename).toHaveAccessibleName('Name');
    expect(rename).not.toHaveClass('text-xxs');
  });

  it('Task 7: a hidden inactive layer shows its eye as "Show {name}" and turns it back on', async () => {
    const setLayerVisible = vi.spyOn(projectService, 'setLayerVisible').mockResolvedValue(undefined as never);
    await renderDesign(() => {
      lineLayer();
      const hidden = lineLayerData({ id: 'layer-hidden', name: 'Hidden Layer', visible: false, color_tag: '#00FF00' });
      const project = useProjectStore.getState().project!;
      useProjectStore.setState({ project: { ...project, layers: [...project.layers, hidden] }, loadProject: vi.fn().mockResolvedValue(undefined) });
    });
    const eye = screen.getByRole('button', { name: 'Show Hidden Layer' });
    await act(async () => { fireEvent.click(eye); });
    expect(setLayerVisible).toHaveBeenCalledWith('layer-hidden', true);
    // Clicking the eye does not select the layer.
    expect(useProjectStore.getState().selectedLayerId).toBe('layer-line');
  });
});

describe('Design parity: wide bottom dock layout (Part 10 notes)', () => {
  it('wide: the layer card carries the Mode select and the cut controls stay direct children of the grid', async () => {
    await renderDesign(wideBottomDock);
    const block = within(screen.getByTestId('bottom-dock')).getByTestId('layer-block');
    expect(block).toHaveClass('bb-wide-layer-card');
    expect(block.querySelector(':scope > [data-testid="layer-title-bar"]')).not.toBeNull();
    expect(block.querySelector('[data-layer-helper]')).not.toBeNull();
    const grid = block.querySelector('.bb-bottom-cut-settings') as HTMLElement;
    expect(grid).not.toBeNull();
    const direct = [...grid.children].map((c) => c.getAttribute('data-cut-control'));
    for (const control of ['entry-output', 'mode', 'speed', 'power', 'passes', 'vector', 'add-sub-layer']) {
      expect(direct, control).toContain(control);
    }
    expect(within(block).getAllByTestId('sub-layer-mode-control').length).toBeGreaterThanOrEqual(2);
    const add = within(block).getByTestId('add-sub-layer');
    expect(add).toHaveClass('bb-bottom-sub-layer-button');
  });

  it('Task 6: every element carrying data-cut-control is a direct child of the wide grid, for every core control', async () => {
    await renderDesign(() => {
      wideBottomDock();
      const profile = makeMachineProfile({ id: 'ruida-z', firmware_type: 'ruida', supports_z_moves: true } as Partial<MachineProfile>);
      useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    });
    const block = within(screen.getByTestId('bottom-dock')).getByTestId('layer-block');
    const grid = block.querySelector('.bb-bottom-cut-settings') as HTMLElement;
    const tagged = [...grid.querySelectorAll('[data-cut-control]')];
    expect(tagged.length).toBeGreaterThan(0);
    for (const el of tagged) expect(el.parentElement, el.getAttribute('data-cut-control') ?? '').toBe(grid);
    const direct = [...grid.children].map((c) => c.getAttribute('data-cut-control'));
    for (const control of ['entry-output', 'mode', 'speed', 'power', 'passes', 'advanced', 'vector', 'add-sub-layer']) {
      expect(direct, control).toContain(control);
    }
    // Min Power and Z offset each sit in their own "advanced" slot.
    expect(direct.filter((c) => c === 'advanced').length).toBeGreaterThanOrEqual(2);
    // The core fields live inside their slots.
    expect(grid.querySelector(':scope > [data-cut-control="speed"] input[type="range"]')).toHaveAttribute('data-testid', 'sub-layer-speed-slider-entry-1');
    expect(grid.querySelector(':scope > [data-cut-control="power"] input[type="range"]')).toHaveAttribute('data-testid', 'sub-layer-power-slider-entry-1');
    expect(grid.querySelector(':scope > [data-cut-control="passes"] input[type="range"]')).toHaveAttribute('data-testid', 'sub-layer-passes-slider-entry-1');
    expect(grid.querySelector(':scope > [data-cut-control="add-sub-layer"]')).toHaveAttribute('data-testid', 'add-sub-layer');
    expect(grid.querySelector(':scope > [data-cut-control="entry-output"] [data-testid="sub-layer-reset-entry-1"]')).not.toBeNull();
  });
});

describe('Design parity: layer variants render the same card skeleton', () => {
  it.each([
    ['fillLayer', fillLayer],
    ['offsetFillLayer', offsetFillLayer],
    ['imageLayer', imageLayer],
    ['depthMapLayer', depthMapLayer],
    ['galvoJcz', galvoJcz],
  ])('%s keeps the header actions and the name field', async (_name, fixture) => {
    await renderDesign(fixture);
    for (const id of ['select-all-on-layer', 'lock-layer', 'copy-layer-settings', 'paste-layer-settings', 'layer-move-earlier', 'layer-move-later', 'delete-layer', 'layer-quick-name-input', 'quick-edit-color', 'show-toggle', 'output-toggle']) {
      expect(inCard().getByTestId(id), id).toBeInTheDocument();
    }
  });
});
